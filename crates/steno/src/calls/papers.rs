//! The documents that the owner asks for, in a Call or afterwards. A model works on one at a time.
use super::{Answer, Change, Desk, Failure, Paper, Parts, Question, Work, restore};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use steno_notes::{Draft, Request};
use steno_redact::{Kind, Session};
use steno_store::{Artifact, CallId};

/// Questions about papers have this bit, so they never look like those of a Call.
const OURS: u64 = 1 << 63;

pub fn is_ours(ask: u64) -> bool {
    ask & OURS != 0
}

#[derive(Default)]
pub struct Papers {
    waiting: VecDeque<(CallId, String)>,
    running: Option<Running>,
    last: u64,
}

struct Running {
    ask: u64,
    call: CallId,
    name: String,
    request: Request,
    /// To the private details in this question, whatever the owner sets meanwhile.
    way_back: Option<Session>,
}

/// What the store keeps of a document.
#[derive(Serialize, Deserialize)]
pub struct Kept {
    pub draft: Draft,
    pub hidden: Vec<(Kind, String)>,
}

impl Papers {
    /// Starts a document. `asked` is what the owner wants, such as "a mail to Sam".
    pub fn add<P: Parts>(&mut self, call: CallId, asked: &str, desk: &mut Desk<P>) {
        if asked.trim().is_empty() || !desk.open(call) {
            return;
        }
        let page = &desk.pages[&call];
        let first = file_name(asked);
        let names = (1..).map(|n| if n == 1 { format!("{first}.md") } else { format!("{first} {n}.md") });
        let name = names.into_iter().find(|name| page.papers.iter().all(|paper| paper.name != *name));
        let name = name.expect("there is always a next number");
        let draft = Draft::new(asked.trim());
        desk.save_paper(call, Paper { name: name.clone(), draft, hidden: Vec::new(), work: Work::Waits });
        self.waiting.push_back((call, name));
    }

    pub fn edit<P: Parts>(&mut self, call: CallId, name: &str, text: &str, desk: &mut Desk<P>) {
        if let Some(mut paper) = desk.paper(call, name) {
            paper.draft.edit(text);
            desk.save_paper(call, paper);
        }
    }

    pub fn again<P: Parts>(&mut self, call: CallId, name: &str, desk: &mut Desk<P>) {
        if let Some(paper) = desk.paper(call, name) {
            desk.change(call, Change::Paper(Paper { work: Work::Waits, ..paper }));
            self.wait(call, name);
        }
    }

    /// Goes on with those that a crash or a quit cut off.
    pub fn find<P: Parts>(&mut self, call: CallId, desk: &mut Desk<P>) {
        let names: Vec<_> = desk.pages[&call].papers.iter().map(|paper| paper.name.clone()).collect();
        names.iter().for_each(|name| self.wait(call, name));
    }

    /// Lets every document of this Call read the whole transcript once more.
    pub fn read_again<P: Parts>(&mut self, call: CallId, desk: &mut Desk<P>) {
        for mut paper in desk.pages.get(&call).map(|page| page.papers.clone()).unwrap_or_default() {
            paper.draft.read_again();
            self.wait(call, &paper.name);
            desk.save_paper(call, paper);
        }
    }

    pub fn forget<P: Parts>(&mut self, call: CallId, desk: &mut Desk<P>) {
        self.waiting.retain(|(other, _)| *other != call);
        if let Some(running) = self.running.take_if(|running| running.call == call) {
            desk.parts.stop(running.ask);
        }
    }

    /// Whether something still has to be done for this Call.
    pub fn need(&self, call: CallId) -> bool {
        self.waiting.iter().any(|(other, _)| *other == call)
            || self.running.as_ref().is_some_and(|running| running.call == call)
    }

    fn wait(&mut self, call: CallId, name: &str) {
        if !self.waiting.iter().any(|(other, there)| *other == call && there == name) {
            self.waiting.push_back((call, name.to_owned()));
        }
    }

    /// Asks the next question. A model on this Mac needs `has_room` for that.
    pub fn go_on<P: Parts>(&mut self, has_room: bool, desk: &mut Desk<P>) {
        let Some(model) = desk.settings.drafts.clone().filter(|model| has_room || model.is_elsewhere()) else { return };
        while self.running.is_none()
            && let Some((call, name)) = self.waiting.pop_front()
        {
            if !desk.open(call) {
                continue;
            }
            let Some(paper) = desk.paper(call, &name) else { continue };
            let request = desk.with_call(call, |shown, notes| paper.draft.next(shown, notes));
            let Some(request) = request else {
                if paper.work != Work::Done {
                    desk.change(call, Change::Paper(Paper { work: Work::Done, ..paper }));
                }
                continue;
            };
            self.last += 1;
            let ask = OURS | self.last;
            let (text, way_back) = desk.hide(call, &model, &request.text, &paper.hidden);
            let question = Question {
                system: request.system.clone(),
                text,
                schema: request.schema.clone(),
                max_tokens: request.max_tokens,
            };
            desk.change(call, Change::Paper(Paper { work: Work::Runs, ..paper }));
            desk.parts.ask(ask, &model, question);
            self.running = Some(Running { ask, call, name, request, way_back });
        }
    }

    pub fn answered<P: Parts>(&mut self, ask: u64, answer: Result<Answer, Failure>, desk: &mut Desk<P>) {
        let Some(Running { call, name, request, way_back, .. }) = self.running.take_if(|running| running.ask == ask)
        else {
            return;
        };
        let Some(mut paper) = desk.paper(call, &name) else { return };
        let answer = match answer {
            Ok(answer) => {
                let details = way_back.as_ref().map(|session| session.details_in(&answer.text)).unwrap_or_default();
                for detail in details.into_iter().filter(|detail| !paper.hidden.contains(detail)).collect::<Vec<_>>() {
                    paper.hidden.push(detail);
                }
                Answer { text: restore(way_back.as_ref(), &answer.text), ..answer }
            }
            // An empty answer makes the next question shorter.
            Err(Failure::TooLong) => Answer { text: String::new(), is_cut_off: false },
            Err(Failure::Other) => return desk.change(call, Change::Paper(Paper { work: Work::Failed, ..paper })),
        };
        if let Err(error) = paper.draft.take(&request, &answer.text, answer.is_cut_off) {
            desk.log.write(&format!("an answer for a document is of no use: {error}"));
        }
        desk.save_paper(call, paper);
        self.waiting.push_front((call, name));
    }
}

impl<P: Parts> Desk<P> {
    fn paper(&self, call: CallId, name: &str) -> Option<Paper> {
        self.pages.get(&call)?.papers.iter().find(|paper| paper.name == name).cloned()
    }

    fn save_paper(&mut self, call: CallId, paper: Paper) {
        let artifact = Artifact { name: paper.name.clone(), content: paper.draft.text().into_bytes() };
        let kept = Kept { draft: paper.draft.clone(), hidden: paper.hidden.clone() };
        let what = format!("document {}", paper.name);
        self.keep(call, what, move |store| store.save_draft(call, &artifact, &kept));
        self.change(call, Change::Paper(paper));
    }
}

/// The owner's words as a file name.
fn file_name(asked: &str) -> String {
    let asked = asked.replace(|char: char| char.is_control() || r#"/\:*?"<>|#^[]"#.contains(char), " ");
    let words = asked.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = words.chars().take(50).collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() { "draft".into() } else { name.into() }
}
