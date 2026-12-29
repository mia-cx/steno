use std::pin::pin;

use serde_json::{Map, Value};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};
use tracing::{instrument::WithSubscriber, subscriber::NoSubscriber};

use crate::Error;

/// Something that happened while a reply is on its way.
pub enum Event {
    /// A Harness has a conversation, and this is its id. Keep it to continue later, also after a stop.
    Started(String),
    /// The next piece of the answer.
    Text(String),
    /// A Harness wants to know something. It waits until [`Reply::answer`].
    Question(Question),
    /// T3 Code waits for permission, and only T3 Code itself can take that answer.
    NeedsApproval,
    /// The last event.
    End(Result<Answer, Error>),
}

pub struct Question {
    pub id: String,
    pub text: String,
    /// Suggested answers. Any other text is fine too. Empty when it is an open question.
    pub options: Vec<String>,
}

pub struct Answer {
    /// All pieces together.
    pub text: String,
    /// The model reached the longest answer it was allowed to give.
    pub cut_off: bool,
}

/// An answer on its way. Dropping it stops the work too, but only [`Reply::stop`] waits until that is done.
pub struct Reply {
    events: mpsc::UnboundedReceiver<Event>,
    answers: mpsc::UnboundedSender<(String, String)>,
    /// Dropping this is the sign to stop.
    stop: oneshot::Sender<()>,
    /// Ends with whether the work is really over.
    work: JoinHandle<Result<(), Error>>,
}

impl Reply {
    /// What happens next, or `None` after [`Event::End`].
    pub async fn next(&mut self) -> Option<Event> {
        self.events.recv().await
    }

    /// Waits for the whole answer. Nobody is there to answer questions, so a Harness is told to decide for itself.
    pub async fn finish(mut self) -> Result<Answer, Error> {
        while let Some(event) = self.next().await {
            match event {
                Event::Question(question) => self.answer(&question.id, "Nobody is here to answer. Decide yourself."),
                Event::End(result) => return result,
                _ => {}
            }
        }
        Err(Error::BrokenOff)
    }

    /// Answers a [`Question`]. An answer that comes too late does nothing.
    pub fn answer(&self, question: &str, text: &str) {
        let _ = self.answers.send((question.into(), text.into()));
    }

    /// Stops the work. When this returns, nothing of it runs any more. Only T3 Code can fail to confirm that, and then
    /// it is [`Error::MayStillRun`].
    pub async fn stop(self) -> Result<(), Error> {
        drop(self.stop);
        self.work.await.unwrap_or(Err(Error::MayStillRun))
    }

    /// Runs `work`, which says at the end whether the answer was cut off. It gets the sign to stop, and has to clean up
    /// after itself.
    pub(crate) fn start<F>(work: impl FnOnce(Link, Stop) -> F) -> Self
    where
        F: Future<Output = (Link, Result<bool, Error>)> + Send + 'static,
    {
        let (sender, events) = mpsc::unbounded_channel();
        let (answers, receiver) = mpsc::unbounded_channel();
        let (stop, stopped) = oneshot::channel();
        let link = Link { events: sender, answers: receiver, text: String::new() };
        let work = work(link, Stop(stopped));
        // Anthropic's SDK logs whole prompts when the app asks for its most detailed log, so no library here gets one.
        let work = work.with_subscriber(NoSubscriber::new());
        let work = tokio::spawn(async move {
            let (link, result) = work.await;
            let Link { events, text, .. } = link;
            let over = if matches!(result, Err(Error::MayStillRun)) { Err(Error::MayStillRun) } else { Ok(()) };
            let _ = events.send(Event::End(result.map(|cut_off| Answer { text, cut_off })));
            over
        });
        Self { events, answers, stop, work }
    }
}

/// The sign that the caller wants no more.
pub(crate) struct Stop(oneshot::Receiver<()>);

impl Stop {
    /// Runs `work` until it is done or no longer wanted.
    pub async fn or<T>(&mut self, work: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
        tokio::select! {
            biased;
            _ = &mut self.0 => Err(Error::Stopped),
            result = pin!(work) => result,
        }
    }
}

/// The working side of a [`Reply`].
pub(crate) struct Link {
    events: mpsc::UnboundedSender<Event>,
    answers: mpsc::UnboundedReceiver<(String, String)>,
    text: String,
}

impl Link {
    pub fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    pub fn text(&mut self, piece: &str) {
        if !piece.is_empty() {
            self.text.push_str(piece);
            self.send(Event::Text(piece.into()));
        }
    }

    /// A Harness writes several messages in one reply. This keeps them apart.
    pub fn new_message(&mut self) {
        if !self.text.is_empty() {
            self.text("\n\n");
        }
    }

    /// The next answer from the owner: the id of the question, and the text.
    pub async fn answered(&mut self) -> (String, String) {
        match self.answers.recv().await {
            Some(answer) => answer,
            // The reply is gone, so the sign to stop is on its way.
            None => std::future::pending().await,
        }
    }
}

/// Questions that wait for the owner. A tool can ask several at once, and wants all answers together.
#[derive(Default)]
pub(crate) struct Questions {
    asked: Vec<Asked>,
    count: usize,
}

struct Asked {
    number: usize,
    /// The tool's own id for this request.
    request: Value,
    /// The tool's name for each question.
    names: Vec<String>,
    answers: Map<String, Value>,
}

impl Questions {
    pub fn is_empty(&self) -> bool {
        self.asked.is_empty()
    }

    pub fn has(&self, request: &Value) -> bool {
        self.asked.iter().any(|asked| asked.request == *request)
    }

    /// Forgets the requests that the tool no longer wants an answer to.
    pub fn retain(&mut self, wanted: impl Fn(&Value) -> bool) {
        self.asked.retain(|asked| wanted(&asked.request));
    }

    /// Passes on `questions`, which all tools shape alike. `name` is the field that tells them apart in the answer.
    pub fn ask(&mut self, link: &Link, request: Value, questions: &Value, name: &str) {
        let questions = questions.as_array().map_or(&[][..], Vec::as_slice);
        let names: Vec<_> = questions.iter().map(|question| text(&question[name]).to_owned()).collect();
        self.count += 1;
        for (index, question) in questions.iter().enumerate() {
            let options = question["options"].as_array().into_iter().flatten();
            link.send(Event::Question(Question {
                id: format!("{}/{index}", self.count),
                text: text(&question["question"]).into(),
                options: options.map(|option| text(&option["label"]).into()).collect(),
            }));
        }
        self.asked.push(Asked { number: self.count, request, names, answers: Map::new() });
    }

    /// Takes one answer. Once a request has all of them, it returns the tool's id and the answers by name.
    pub fn answer(&mut self, (question, answer): (String, String)) -> Option<(Value, Map<String, Value>)> {
        let (number, index) = question.split_once('/')?;
        let place = self.asked.iter().position(|asked| asked.number.to_string() == number)?;
        let asked = &mut self.asked[place];
        let name = asked.names.get(index.parse::<usize>().ok()?)?;
        asked.answers.insert(name.clone(), answer.into());
        if asked.answers.len() < asked.names.len() {
            return None;
        }
        let asked = self.asked.remove(place);
        Some((asked.request, asked.answers))
    }
}

/// The text in `value`, or nothing.
pub(crate) fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
