//! The real microphone, call app and models for a Call.
use super::{
    Answer, Failure, Input, Now, Parts, Pressure, Question, TextModel, Update,
    live::{TOKENS, read},
};
use crate::{
    engine::{self, Log},
    texts::{Local, Texts},
};
use futures::channel::mpsc::UnboundedSender;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::NSString;
use std::{
    collections::HashMap,
    fs, io,
    ops::Range,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::Sender,
    },
    thread,
    time::{Duration, SystemTime},
};
use steno_core::{clean::INSTRUCTIONS, transcript::SourceId};
use steno_mac::{
    apple_model::{self, Answering},
    call::Recording,
};
use steno_speech::{Client, Company, Delay, Event, JobId, ModelFile, Settings};
use steno_store::{CallId, Store};
use steno_text::{Harness, Message, Prompt, RUNNING, Request, Role, Task};
use tokio::task::AbortHandle;

/// A model that nobody asked anything for this long leaves memory. The Notes ask about once a minute.
const IDLE: Duration = Duration::from_secs(180);

/// The Call whose sound the speech models can hear again from the disk.
pub type Older = Arc<Mutex<Option<(Store, CallId)>>>;

pub struct Mac {
    inbox: Sender<Input>,
    engine: Sender<engine::Input>,
    window: UnboundedSender<engine::Update>,
    models: PathBuf,
    speech: Arc<Client>,
    older: Older,
    recording: Option<Recording>,
    streams: HashMap<u64, JobId>,
    /// What Apple's model answers now.
    cleaning: HashMap<u64, Answering>,
    thinker: Thinker,
    now: Option<Now>,
}

/// What a real Call needs from the rest of the app.
pub struct Links {
    pub inbox: Sender<Input>,
    pub engine: Sender<engine::Input>,
    pub window: UnboundedSender<engine::Update>,
    pub models: PathBuf,
    pub speech: Arc<Client>,
    pub texts: Arc<Texts>,
    pub older: Older,
    pub log: Log,
}

impl Mac {
    /// `servers` are the llama servers to look at before Steno starts its own.
    pub fn new(links: Links, servers: Vec<String>) -> Self {
        let Links { inbox, engine, window, models, speech, texts, older, log } = links;
        let thinker = Thinker::new(texts, servers, log, inbox.clone());
        let (streams, cleaning) = Default::default();
        Self {
            inbox,
            engine,
            window,
            models,
            speech,
            older,
            recording: None,
            streams,
            cleaning,
            thinker,
            now: None,
        }
    }

    fn file(&self, file: &ModelFile) -> PathBuf {
        self.models.join(file.name)
    }
}

/// Reads what the speech client doesn't have any more. Only a Call keeps its sound for that.
pub fn read_older(older: &Older, source: SourceId, range: &Range<u64>) -> io::Result<Vec<f32>> {
    let older = older.lock().expect("no panic inside");
    let (store, call) = older.as_ref().ok_or(io::ErrorKind::NotFound)?;
    read(store, *call, source, range).map_err(io::Error::other)
}

/// Says that a recording is over, once the last sound came out and its callback goes away.
struct Ended(Sender<Input>);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.send(Input::Stopped);
    }
}

impl Parts for Mac {
    fn time(&self) -> SystemTime {
        SystemTime::now()
    }

    fn record(&mut self, app: Option<&str>) -> Result<(), steno_mac::Error> {
        // Ready before the first word.
        self.speech.load(self.file(&ModelFile::WORDS));
        let ended = Ended(self.inbox.clone());
        let hear = move |event| drop(ended.0.send(Input::Sound(event)));
        self.recording = Some(Recording::start(None, app.map(str::to_owned), hear)?);
        Ok(())
    }

    fn stop_recording(&mut self) {
        // It waits for the last sound.
        if let Some(recording) = self.recording.take() {
            thread::spawn(move || recording.stop());
        }
    }

    fn is_open(&self, app: &str) -> bool {
        !NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(app)).is_empty()
    }

    fn listen(&mut self, stream: u64, (call, source): (CallId, SourceId), is_alone: bool, from: u64) {
        if let Some((_, current)) = &mut *self.older.lock().expect("no panic inside") {
            *current = call;
        }
        let speakers = self.file(&ModelFile::SPEAKERS);
        let company = if is_alone || !speakers.exists() {
            Company::Alone { voice: self.file(&ModelFile::VOICE) }
        } else {
            Company::Several { speakers }
        };
        let words = self.file(&ModelFile::WORDS);
        let settings = Settings { words, delay: Delay::Long, language: None, terms: Vec::new(), company };
        self.streams.insert(stream, self.speech.listen(source, settings, from, 0));
    }

    fn hear(&mut self, stream: u64, samples: &[f32]) {
        if let Some(job) = self.streams.get(&stream) {
            self.speech.hear(*job, samples);
        }
    }

    fn finish(&mut self, stream: u64) {
        if let Some(job) = self.streams.get(&stream) {
            self.speech.finish(*job);
        }
    }

    fn forget(&mut self, stream: u64) {
        if let Some(job) = self.streams.remove(&stream) {
            self.speech.cancel(job);
        }
    }

    fn speech(&mut self, event: Event) -> Option<Input> {
        let stream = |job: JobId| self.streams.iter().find(|(_, there)| **there == job).map(|(stream, _)| *stream);
        match event {
            Event::Heard { job, heard } => Some(Input::Heard { stream: stream(job)?, heard }),
            Event::Finished { job, .. } | Event::Failed { job, .. } => {
                let stream = stream(job)?;
                self.streams.remove(&stream);
                Some(Input::Ended { stream, is_whole: matches!(event, Event::Finished { .. }) })
            }
            _ => None,
        }
    }

    fn language(&mut self, text: &str) -> Option<String> {
        engine::mac::language(text)
    }

    fn clean(&mut self, ask: u64, prompt: String) {
        let inbox = self.inbox.clone();
        let answer = apple_model::ask(INSTRUCTIONS, &prompt, move |answer| {
            let _ = inbox.send(Input::Cleaned { ask, answer: answer.ok() });
        });
        // The one before it is done.
        self.cleaning = HashMap::from([(ask, answer)]);
    }

    fn ask(&mut self, ask: u64, model: &TextModel, question: Question) {
        self.thinker.ask(ask, model.clone(), question);
    }

    fn stop(&mut self, ask: u64) {
        if self.cleaning.remove(&ask).is_none() {
            self.thinker.stop(ask);
        }
    }

    fn pressure(&self) -> Pressure {
        let (mut level, mut size) = (0_i32, size_of::<i32>());
        // SAFETY: the name is a text, and `level` has room for the number that this one gives.
        let result = unsafe {
            let level = (&raw mut level).cast();
            libc::sysctlbyname(
                c"kern.memorystatus_vm_pressure_level".as_ptr(),
                level,
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        match level {
            2 if result == 0 => Pressure::Some,
            4 if result == 0 => Pressure::Much,
            _ => Pressure::None,
        }
    }

    fn show(&mut self, update: Update) {
        match update {
            Update::Page(call, change) => drop(self.window.unbounded_send(engine::Update::Call(call, change))),
            // This comes after everything that happens, and mostly says the same.
            Update::Now(now) => {
                if now != self.now {
                    self.now.clone_from(&now);
                    let _ = self.engine.send(engine::Input::Call(now));
                }
            }
            Update::Saved(call) => drop(self.engine.send(engine::Input::CallSaved(call))),
            Update::NotStarted(error) => drop(self.engine.send(engine::Input::CallNotStarted(error))),
            Update::Left => drop(self.engine.send(engine::Input::CallsLeft)),
        }
    }
}

/// Asks text models, on threads of its own.
struct Thinker {
    texts: Arc<Texts>,
    local: Local,
    asked: HashMap<u64, AbortHandle>,
    log: Arc<Log>,
    inbox: Sender<Input>,
}

impl Thinker {
    fn new(texts: Arc<Texts>, servers: Vec<String>, log: Log, inbox: Sender<Input>) -> Self {
        let local = Local::new(texts.clone(), TOKENS as u32, servers, IDLE);
        Self { texts, local, asked: HashMap::new(), log: Arc::new(log), inbox }
    }

    fn ask(&mut self, ask: u64, model: TextModel, question: Question) {
        self.asked.retain(|_, asked| !asked.is_finished());
        let (texts, local) = (self.texts.clone(), self.local.clone());
        let (inbox, log) = (self.inbox.clone(), self.log.clone());
        let work = self.texts.runtime.spawn(async move {
            let answer = match model {
                TextModel::Local(file) => match local.model(&file).await {
                    Ok(model) => model.ask(request(question)).finish().await,
                    Err(error) => Err(error),
                },
                TextModel::ClaudeCode => ask_harness(Harness::claude(texts.tools().await), question).await,
                TextModel::Codex => ask_harness(Harness::codex(texts.tools().await), question).await,
            };
            let answer = answer.map(|answer| Answer { text: answer.text, is_cut_off: answer.cut_off });
            let answer = answer.map_err(|error| {
                log.write(&format!("a text model gives no answer: {error}"));
                if matches!(error, steno_text::Error::TooLong) { Failure::TooLong } else { Failure::Other }
            });
            let _ = inbox.send(Input::Answered { ask, answer });
        });
        self.asked.insert(ask, work.abort_handle());
    }

    /// Also gives the memory of the local model back, because that is why an answer is mostly not wanted any more.
    fn stop(&mut self, ask: u64) {
        let Some(asked) = self.asked.remove(&ask).filter(|asked| !asked.is_finished()) else { return };
        asked.abort();
        self.local.leave();
    }
}

fn request(Question { system, text, schema, max_tokens }: Question) -> Request {
    let messages = vec![Message { role: Role::User, text }];
    Request { prompt: Prompt::Chat { system, messages, schema }, max_tokens }
}

/// Asks the owner's own coding agent. It gets two empty folders, because everything that it needs is in the question.
async fn ask_harness(
    harness: Result<Harness, steno_text::Error>,
    Question { system, text, schema, .. }: Question,
) -> Result<steno_text::Answer, steno_text::Error> {
    let harness = harness?;
    let folder = tempfile::tempdir()?;
    let [project, drafts] = ["project", "drafts"].map(|name| folder.path().join(name));
    fs::create_dir(&project)?;
    fs::create_dir(&drafts)?;
    let how = match &schema {
        Some(schema) => format!("Answer with nothing but JSON that follows this schema:\n{schema}"),
        None => "Answer with nothing but the document itself.".into(),
    };
    let prompt = format!("{system}\n\nUse no tools and write no files. {how}\n\n{text}");
    let task = Task { prompt, project, drafts, model: None, conversation: None };
    let mut answer = harness.ask(task).finish().await?;
    answer.text = without_fence(&answer.text, schema.is_some()).to_owned();
    Ok(answer)
}

/// The answer without the code fence or the words that an agent likes to put around it.
fn without_fence(text: &str, is_json: bool) -> &str {
    if is_json {
        let (start, end) = (text.find('{').unwrap_or(0), text.rfind('}').map_or(text.len(), |end| end + 1));
        return text.get(start..end).unwrap_or(text);
    }
    let text = text.trim();
    let inside = text.strip_prefix("```").and_then(|text| text.split_once('\n')?.1.strip_suffix("```"));
    inside.map_or(text, str::trim)
}

/// The llama servers that the owner lets Steno use.
pub fn servers(server: &crate::state::Server) -> Vec<String> {
    use crate::state::Server::*;
    match server {
        Automatic => RUNNING.map(str::to_owned).into(),
        Own => Vec::new(),
        Other(address) => vec![address.trim_end_matches('/').trim_end_matches("/v1").to_owned()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn an_answer_loses_what_an_agent_puts_around_it() {
        assert_eq!(without_fence("Here it is:\n```json\n{\"a\": {}}\n```", true), "{\"a\": {}}");
        assert_eq!(without_fence("```markdown\n# Mail\n\nHi\n```\n", false), "# Mail\n\nHi");
        assert_eq!(without_fence("Use `x`.\n\n```\ncode\n```", false), "Use `x`.\n\n```\ncode\n```");
    }

    #[test]
    fn a_server_gets_its_bare_address() {
        let other = crate::state::Server::Other("http://192.168.1.20:8080/v1/".into());
        assert_eq!(servers(&other), ["http://192.168.1.20:8080"]);
    }
}
