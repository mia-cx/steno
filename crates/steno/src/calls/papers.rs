//! The documents and whiteboards that the owner asks for, in a Call or afterwards. A model works on one at a time.
use super::{Answer, Change, Desk, Failure, ForT3Code, Paper, Parts, Project, Question, Sheet, Work, Written, restore};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
};
use steno_board::{Refused, Step};
use steno_notes::{Draft, OldWhiteboard, Request, Sketch};
use steno_redact::{Kind, Session};
use steno_store::{Artifact, CallId, Store};

/// Questions about papers have this bit, so they never look like those of a Call.
const OURS: u64 = 1 << 63;
/// An agent that goes round in circles can't fill the list.
const MOST_FROM_AGENTS: usize = 20;
/// Nor can it fill a board without an end.
const MOST_ON_A_BOARD: usize = 5_000;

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
    /// The model may read the folder of the Call for it.
    reads_project: bool,
    /// To the private details in this question, whatever the owner sets meanwhile.
    way_back: Option<Session>,
}

/// What the store keeps of a paper. It has one of the three.
#[derive(Serialize, Deserialize)]
pub struct Kept {
    #[serde(skip_serializing_if = "Option::is_none")]
    draft: Option<Draft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sketch: Option<Sketch>,
    /// From before there was a drawing board.
    #[serde(default, skip_serializing)]
    board: Option<OldWhiteboard>,
    hidden: Vec<(Kind, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    written: Option<Written>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    own: BTreeMap<String, [String; 2]>,
}

impl Kept {
    pub fn new(paper: &Paper) -> Self {
        let (draft, sketch) = match paper.sheet.clone() {
            Sheet::Document(draft) => (Some(draft), None),
            Sheet::Board(board) => (None, Some(*board)),
        };
        Self {
            draft,
            sketch,
            board: None,
            hidden: paper.hidden.clone(),
            written: paper.written.clone(),
            own: paper.own.clone(),
        }
    }

    /// `None` for one that can't be read.
    pub fn paper(self, name: String) -> Option<Paper> {
        let old = || Sketch::from_old(self.board?).ok();
        let board = || self.sketch.or_else(old).map(|board| Sheet::Board(Box::new(board)));
        let sheet = self.draft.map(Sheet::Document).or_else(board)?;
        Some(Paper {
            name,
            sheet,
            hidden: self.hidden,
            work: Work::Done,
            steps: 0,
            written: self.written,
            own: self.own,
            misses_project: false,
        })
    }
}

impl Papers {
    /// Starts a document. `asked` is what the owner wants, such as "a mail to Sam".
    pub fn write<P: Parts>(&mut self, call: CallId, asked: &str, desk: &mut Desk<P>) {
        self.add(call, asked, Sheet::Document(Draft::new(asked.trim())), ".md", desk);
    }

    /// Starts a whiteboard, such as "how the servers are connected".
    pub fn draw<P: Parts>(&mut self, call: CallId, asked: &str, desk: &mut Desk<P>) {
        self.add(call, asked, Sheet::Board(Box::new(Sketch::new(asked.trim()))), ".excalidraw", desk);
    }

    fn add<P: Parts>(&mut self, call: CallId, asked: &str, sheet: Sheet, end: &str, desk: &mut Desk<P>) {
        if asked.trim().is_empty() || !desk.open(call) {
            return;
        }
        let name = free_name(&file_name(asked), end, |name| desk.pages[&call].has(name));
        let paper = Paper {
            name: name.clone(),
            sheet,
            hidden: Vec::new(),
            work: Work::Waits,
            steps: 0,
            written: None,
            own: BTreeMap::new(),
            misses_project: false,
        };
        desk.save_paper(call, paper);
        self.waiting.push_back((call, name));
    }

    /// The owner begins to write in this one, see [`Paper::begin`].
    pub fn begin<P: Parts>(&mut self, call: CallId, name: &str, id: &str, desk: &mut Desk<P>) {
        let Some(mut paper) = desk.paper(call, name) else { return };
        paper.begin(id);
        desk.save_paper(call, paper);
    }

    pub fn end<P: Parts>(&mut self, call: CallId, name: &str, desk: &mut Desk<P>) {
        let Some(mut paper) = desk.paper(call, name).filter(Paper::is_written_in) else { return };
        paper.end();
        // A model goes on with it now.
        self.wait(call, &paper);
        desk.save_paper(call, paper);
    }

    /// The window of a Call closes or Steno quits, so the owner is done with everything in it.
    pub fn end_all<P: Parts>(&mut self, call: CallId, desk: &mut Desk<P>) {
        let names = desk.pages.get(&call).into_iter().flat_map(|page| &page.papers).map(|paper| paper.name.clone());
        for name in names.collect::<Vec<_>>() {
            self.hold(call, &name, &[], desk);
            self.end(call, &name, desk);
        }
    }

    /// What the owner has in the editor of a document now.
    pub fn edit<P: Parts>(&mut self, call: CallId, name: &str, text: &str, desk: &mut Desk<P>) {
        let Some(mut paper) = desk.paper(call, name) else { return };
        let Sheet::Document(draft) = &mut paper.sheet else { return };
        draft.type_in(text);
        desk.save_paper(call, paper);
    }

    /// Takes in what the owner did on a whiteboard.
    pub fn change<P: Parts>(&mut self, call: CallId, name: &str, step: &Step, desk: &mut Desk<P>) {
        let Some(mut paper) = desk.paper(call, name) else { return };
        let Sheet::Board(board) = &mut paper.sheet else { return };
        board.edit(step);
        paper.steps += 1;
        desk.save_paper(call, paper);
    }

    /// What the owner holds with the mouse on a board, until this gets an empty list. No model moves it meanwhile.
    pub fn hold<P: Parts>(&mut self, call: CallId, name: &str, ids: &[String], desk: &mut Desk<P>) {
        let page = desk.pages.get_mut(&call);
        let paper = page.and_then(|page| page.papers.iter_mut().find(|paper| paper.name == name));
        if let Some(Paper { sheet: Sheet::Board(board), .. }) = paper {
            board.hold(ids);
        }
    }

    /// Lets the documents of a Call read this folder from now on, or none. A model that reads the one from before stops at once.
    pub fn use_project<P: Parts>(&mut self, call: CallId, project: Option<PathBuf>, desk: &mut Desk<P>) {
        if !desk.pages.contains_key(&call) {
            return;
        }
        if let Some(running) = self.running.take_if(|running| running.call == call && running.reads_project) {
            desk.parts.stop(running.ask);
            self.waiting.push_front((call, running.name));
        }
        let kept = project.clone();
        desk.keep(call, "project".into(), move |store| store.set_project(call, kept.as_deref()));
        desk.change(call, Change::Project(project.map(Project::at)));
    }

    /// Stops the model that works on one now. It waits for the next one.
    pub fn stop<P: Parts>(&mut self, desk: &mut Desk<P>) {
        if let Some(running) = self.running.take() {
            desk.parts.stop(running.ask);
            self.waiting.push_front((running.call, running.name));
        }
    }

    pub fn again<P: Parts>(&mut self, call: CallId, name: &str, desk: &mut Desk<P>) {
        if let Some(paper) = desk.paper(call, name) {
            self.wait(call, &paper);
            desk.change(call, Change::Paper(Box::new(Paper { work: Work::Waits, ..paper })));
        }
    }

    /// Gives a document to its window, which opens T3 Code with it. The thread there goes to a cloud model.
    pub fn open_in_t3_code<P: Parts>(&self, call: CallId, name: &str, desk: &mut Desk<P>) {
        let Some(paper) = desk.paper(call, name).filter(|paper| paper.sheet.board().is_none()) else { return };
        let mut hide = |text: &str| desk.hide_from_services(call, text, &paper.hidden).0;
        let (title, text) = (hide(name.trim_end_matches(".md")), hide(&paper.sheet.text()));
        desk.change(call, Change::ForT3Code(name.into(), Box::new(ForT3Code { title, text })));
    }

    pub fn delete<P: Parts>(&mut self, call: CallId, name: &str, desk: &mut Desk<P>) {
        let Some(mut paper) = desk.paper(call, name) else { return };
        paper.end();
        let is_it = |other: &CallId, there: &str| *other == call && there == name;
        self.waiting.retain(|(other, there)| !is_it(other, there));
        if let Some(running) = self.running.take_if(|running| is_it(&running.call, &running.name)) {
            desk.parts.stop(running.ask);
        }
        let gone = name.to_owned();
        desk.keep(call, saved_as(name), move |store| store.delete_artifact(call, &gone));
        desk.change(call, Change::NoPaper(Box::new(paper)));
    }

    /// Undoes that. When another one has its name by now, it gets a number.
    pub fn bring_back<P: Parts>(&mut self, call: CallId, mut paper: Paper, desk: &mut Desk<P>) {
        if !desk.open(call) {
            return;
        }
        let (name, end) = paper.name.rsplit_once('.').unwrap_or((&paper.name, ""));
        paper.name = free_name(name, &format!(".{end}"), |name| desk.pages[&call].has(name));
        self.wait(call, &paper);
        desk.save_paper(call, paper);
    }

    /// Goes on with those that a crash or a quit cut off.
    pub fn find<P: Parts>(&mut self, call: CallId, desk: &mut Desk<P>) {
        desk.pages[&call].papers.iter().for_each(|paper| self.wait(call, paper));
    }

    /// Lets every document of this Call read the whole transcript once more.
    pub fn read_again<P: Parts>(&mut self, call: CallId, desk: &mut Desk<P>) {
        for mut paper in desk.pages.get(&call).map(|page| page.papers.clone()).unwrap_or_default() {
            paper.sheet.read_again();
            self.wait(call, &paper);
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

    /// Nobody works on what an agent wrote.
    fn wait(&mut self, call: CallId, paper: &Paper) {
        let is_there = self.waiting.iter().any(|(other, name)| *other == call && *name == paper.name);
        if !is_there && paper.written.is_none() {
            self.waiting.push_back((call, paper.name.clone()));
        }
    }

    /// Asks the next question. A model on this Mac needs `has_room` for that.
    pub fn go_on<P: Parts>(&mut self, has_room: bool, desk: &mut Desk<P>) {
        let Some(model) = desk.settings.drafts.clone() else {
            // Whatever waits keeps its Call in memory. A new model finds it again.
            return self.waiting.clear();
        };
        if !has_room && !model.is_elsewhere() {
            return;
        }
        while self.running.is_none()
            && let Some((call, name)) = self.waiting.pop_front()
        {
            if !desk.open(call) {
                continue;
            }
            let Some(paper) = desk.paper(call, &name) else { continue };
            let Some(request) = desk.with_call(call, |shown, notes| paper.sheet.next(shown, notes)) else {
                if paper.work != Work::Done {
                    desk.change(call, Change::Paper(Box::new(Paper { work: Work::Done, ..paper })));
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
                // A whiteboard only says what was said, and another model can't read files.
                project: desk.pages[&call]
                    .project
                    .as_ref()
                    .map(|project| project.path.clone())
                    .filter(|_| model.is_harness() && paper.sheet.board().is_none()),
            };
            let reads_project = question.project.is_some();
            desk.change(call, Change::Paper(Box::new(Paper { work: Work::Runs, ..paper })));
            desk.parts.ask(ask, &model, question);
            self.running = Some(Running { ask, call, name, request, reads_project, way_back });
        }
    }

    pub fn answered<P: Parts>(&mut self, ask: u64, answer: Result<Answer, Failure>, desk: &mut Desk<P>) {
        let Some(Running { call, name, request, way_back, reads_project, .. }) =
            self.running.take_if(|running| running.ask == ask)
        else {
            return;
        };
        let Some(mut paper) = desk.paper(call, &name) else { return };
        let answer = match answer {
            Ok(answer) => {
                let (text, details) = restore(way_back.as_ref(), &answer.text);
                for detail in details {
                    if !paper.hidden.contains(&detail) {
                        paper.hidden.push(detail);
                    }
                }
                Answer { text, ..answer }
            }
            // An empty answer makes the next question shorter.
            Err(Failure::TooLong) => Answer { text: String::new(), is_cut_off: false, misses_project: false },
            Err(why) => {
                return desk.change(call, Change::Paper(Box::new(Paper { work: Work::Failed(why), ..paper })));
            }
        };
        if let Some(project) = desk.pages[&call].project.clone().filter(|_| reads_project)
            && project.is_missing != answer.misses_project
        {
            let project = Project { is_missing: answer.misses_project, ..project };
            desk.change(call, Change::Project(Some(project)));
        }
        paper.misses_project = reads_project && answer.misses_project;
        if let Err(error) = paper.sheet.take(&request, &answer.text, answer.is_cut_off) {
            desk.log.write(&format!("an answer for a document is of no use: {error}"));
        }
        desk.save_paper(call, paper);
        self.waiting.push_front((call, name));
    }
}

/// Keeps a document that an agent wrote, as a new one. The agent hears nothing about its name for the owner, because a number
/// behind that would tell what is there already.
pub fn add_written<P: Parts>(
    call: CallId,
    name: &str,
    text: &str,
    hidden: Vec<(Kind, String)>,
    written: Written,
    desk: &mut Desk<P>,
) -> Result<(), String> {
    if !desk.open(call) {
        return Err(format!("There is no Call {}.", call.0));
    }
    let papers = &desk.pages[&call].papers;
    if papers.iter().filter(|paper| paper.written.is_some()).count() >= MOST_FROM_AGENTS {
        return Err(format!("This Call has {MOST_FROM_AGENTS} documents from agents. The owner can delete some."));
    }
    let name = free_name(&file_name(name.trim().trim_end_matches(".md")), ".md", |name| desk.pages[&call].has(name));
    let mut draft = Draft::new("");
    draft.edit(text);
    let sheet = Sheet::Document(draft);
    desk.save_paper(
        call,
        Paper {
            name,
            sheet,
            hidden,
            work: Work::Done,
            steps: 0,
            written: Some(written),
            own: BTreeMap::new(),
            misses_project: false,
        },
    );
    Ok(())
}

/// What an agent changed on a board. It worked that out on a copy with stand-ins.
pub struct Drawn {
    pub step: Box<Step>,
    /// The number of the board that it copied, see [`Board::revision`](steno_board::Board::revision).
    pub revision: u64,
    /// The things that got a text, each with the agent's own words and the same with the real details.
    pub own: Vec<(String, [String; 2])>,
    /// The private details in those.
    pub hidden: Vec<(Kind, String)>,
}

/// Why a board didn't take what an agent did.
#[derive(Debug, PartialEq, Eq)]
pub enum NotDrawn {
    /// Somebody changed the board since, so the agent's change has to be worked out again.
    IsOlder,
    /// In words for the agent.
    Because(String),
}

/// Does that on the real board, as one step that the owner can take back.
pub fn draw_as_asked<P: Parts>(call: CallId, name: &str, drawn: Drawn, desk: &mut Desk<P>) -> Result<(), NotDrawn> {
    let gone = || NotDrawn::Because("It was deleted just now.".into());
    if !desk.open(call) {
        return Err(gone());
    }
    let mut paper = desk.paper(call, name).ok_or_else(gone)?;
    let Sheet::Board(board) = &mut paper.sheet else { return Err(gone()) };
    let before = board.board().drawing().clone();
    let mut after = before.clone();
    drawn.step.apply(&mut after);
    drawn.own.iter().for_each(|(id, [_, real])| after.write(id, real));
    let step = Step::between(&before, &after);
    board.do_asked(&step, drawn.revision).map_err(|refused| match refused {
        Refused::IsOlder => NotDrawn::IsOlder,
        Refused::IsBusy => NotDrawn::Because(
            "The owner is busy with something of that right now, so nothing changed. Try again in a moment.".into(),
        ),
    })?;
    if after.things().count() > MOST_ON_A_BOARD.max(before.things().count()) {
        return Err(NotDrawn::Because(format!("A board has at most {MOST_ON_A_BOARD} things.")));
    }
    paper.own.extend(drawn.own);
    for detail in drawn.hidden {
        if !paper.hidden.contains(&detail) {
            paper.hidden.push(detail);
        }
    }
    desk.change(call, Change::Drawn(name.into(), step.into()));
    desk.save_paper(call, paper);
    Ok(())
}

/// The first of "name.md", "name 2.md" and so on that isn't taken.
pub fn free_name(name: &str, end: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let mut names = (1..).map(|n| if n == 1 { format!("{name}{end}") } else { format!("{name} {n}{end}") });
    names.find(|name| !is_taken(name)).expect("there is always a next number")
}

impl<P: Parts> Desk<P> {
    fn paper(&self, call: CallId, name: &str) -> Option<Paper> {
        self.pages.get(&call)?.papers.iter().find(|paper| paper.name == name).cloned()
    }

    pub(super) fn save_paper(&mut self, call: CallId, mut paper: Paper) {
        // The images go into the store once and by themselves. With them, every letter would write megabytes, and this thread
        // has the sound of a Call to look after.
        if let Sheet::Board(board) = &mut paper.sheet {
            for (id, image) in board.take_files() {
                let what = format!("image {id}");
                // One that waits for the disk keeps its place, or a board would be there before its image.
                if !self.late.iter().any(|late| (late.call, &late.what) == (call, &what)) {
                    self.keep(call, what, move |store| store.save_image(call, &id, &image.to_string()));
                }
            }
        }
        let artifact = Artifact { name: paper.name.clone(), content: paper.sheet.settled().into_bytes() };
        let (kept, is_written_in) = (Kept::new(&paper), paper.is_written_in());
        let write = move |store: &mut Store| store.save_draft(call, &artifact, &kept, is_written_in);
        self.keep(call, saved_as(&paper.name), write);
        // Its file has nothing that isn't done.
        if paper.sheet.board().is_some() && !is_written_in {
            self.write_file_after(call);
        }
        self.change(call, Change::Paper(paper.into()));
    }
}

/// Stands for a paper among the changes that wait for the disk.
fn saved_as(name: &str) -> String {
    format!("document {name}")
}

/// The owner's words as a file name.
fn file_name(asked: &str) -> String {
    let asked = asked.replace(|char: char| char.is_control() || r#"/\:*?"<>|#^[]"#.contains(char), " ");
    let words = asked.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = words.chars().take(50).collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() { "draft".into() } else { name.into() }
}
