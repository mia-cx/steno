//! The Engine of a Call: joins the rules in `steno-core` with both sides of the sound, the models and the store.
//!
//! It has a thread and a connection to the store of its own, so that Talk never waits for it. One Call is live at a time:
//! the one that records, or else the last one that still has something left to do. Everything about it is in the store at
//! every moment, so a crash, a quit and a newer Call that needs its place are all the same: it goes on later from there.
#[cfg(test)]
mod borders;
mod copies;
mod gate;
mod images;
mod live;
pub mod mac;
#[cfg(test)]
mod made_up;
mod page;
mod papers;
mod parts;
#[cfg(test)]
mod real;
mod sound;
#[cfg(test)]
mod tests;

pub use gate::Gate;
pub use images::Images;
pub use page::{Change, ForT3Code, Page, Paper, Project, Sheet, Work, Written};
pub use papers::{Drawn, NotDrawn, free_name};
pub use parts::{Answer, Failure, Now, Parts, Pressure, Question, Settings, TextModel, Update, Wish};

use crate::{
    engine::Log,
    state::{Entry, Kind},
};
use copies::Copies;
use jiff::tz::TimeZone;
use live::Live;
use papers::Papers;
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant, SystemTime},
};
use steno_core::{
    SAMPLE_RATE,
    call::{self, Phase, Status, Trouble},
    transcript::{SpeakerId, Turn, TurnId},
};
use steno_notes::Notes;
use steno_redact::{Country, Kind as Detail, Redactor, Session};
use steno_store::{Artifact, Call, CallId, CallState, Error, Gap, NoteLine, NotesText, Speakers, Store, Sure};

/// When Steno was gone for longer than this, the Call that a crash cut off is over.
const OVER: Duration = Duration::from_secs(15 * 60);
/// How long Steno waits for the last sound when it quits.
const LEAVING: Duration = Duration::from_secs(2);
/// How long the file of a Call that changed just now gets when Steno quits. The Call itself is stored already.
const LAST_FILE: Duration = Duration::from_secs(1);
/// What the disk refused is tried again after this long.
const RETRY: Duration = Duration::from_secs(1);
/// A Call that can't go on now gets another try after this long.
const AGAIN: Duration = Duration::from_secs(60);

/// What an agent hears when the owner changed something about agents while it asked.
const OTHER_SETTINGS: &str = "Steno has other settings now. Ask once more.";

/// Everything that the Engine of a Call hears about.
pub enum Input {
    Wish(Wish),
    Settings(Box<Settings>),
    /// Both name the recording that they come from, because the end of one can come after the next was asked for.
    Sound {
        call: u64,
        event: steno_mac::call::Event,
    },
    Stopped(u64),
    Speech(steno_speech::Event),
    Heard {
        stream: u64,
        heard: steno_speech::Heard,
    },
    /// A stream gave its last words. `is_whole` is false when it broke before that.
    Ended {
        stream: u64,
        is_whole: bool,
    },
    Cleaned {
        ask: u64,
        answer: Option<String>,
    },
    Answered {
        ask: u64,
        answer: Result<Answer, Failure>,
    },
    /// This sound can't be read any more.
    Damaged(CallId, Gap),
    /// These Calls were deleted.
    Deleted(Vec<CallId>),
    /// An agent wrote a document. It hears why it isn't there when it isn't.
    Document {
        call: CallId,
        name: String,
        text: String,
        /// The private details in it, which the agent only knows as stand-ins.
        hidden: Vec<(Detail, String)>,
        /// The same as the agent wrote it.
        written: Written,
        /// Whether the owner still lets agents in, and with the same settings.
        is_still: Box<dyn Fn() -> bool + Send>,
        answer: Sender<Result<(), String>>,
    },
    /// An agent changed a whiteboard, as with a document.
    Drawn {
        call: CallId,
        name: String,
        drawn: Drawn,
        is_still: Box<dyn Fn() -> bool + Send>,
        answer: Sender<Result<(), NotDrawn>>,
    },
    Tick,
    /// `loses` when what isn't on the disk by now may go.
    Quit {
        loses: bool,
    },
}

pub struct Calls<P> {
    desk: Desk<P>,
    live: Option<Live>,
    /// Calls that still have something left to do, the next one first.
    unfinished: VecDeque<CallId>,
    /// Complete Calls that only miss their Notes. Each gets one try after a start, and one when there is another model.
    without_notes: VecDeque<CallId>,
    /// When the first unfinished one gets another try.
    goes_on_at: Duration,
    /// The owner started this one, and the last sound of the one before is still on its way.
    next: Option<Option<(String, String)>>,
    papers: Papers,
    /// The owner quit.
    leaves: Option<Leaves>,
    saves_at: Duration,
}

struct Leaves {
    /// Nobody waits for the end of the recording after this. When the disk doesn't take it by then, the owner hears that.
    by: Duration,
    /// What isn't on the disk may go.
    loses: bool,
    has_asked: bool,
}

/// What all Calls share.
struct Desk<P> {
    parts: P,
    store: Store,
    settings: Settings,
    log: Log,
    copies: Arc<Copies>,
    gate: Arc<Gate>,
    sure: Sure,
    /// Those that somebody still needs. [`Calls::tidy`] decides that, and nobody else.
    pages: HashMap<CallId, Page>,
    shown: HashSet<CallId>,
    redactor: Redactor,
    /// The stand-ins for private details, for each Call.
    sessions: HashMap<CallId, Session>,
    /// What the store doesn't have yet, in order.
    late: VecDeque<Late>,
    /// How many Calls were live. It keeps late answers for one of them away from the next.
    epoch: u64,
}

/// A change that isn't stored yet. The window shows it already.
struct Late {
    call: CallId,
    /// Only the newest change of the same thing counts. Empty for one that the next ones build on.
    what: String,
    write: Write,
}

/// Stands for the Markdown file of a Call in `what`.
const FILE: &str = "file";

type Write = Box<dyn FnMut(&mut Store) -> steno_store::Result<()> + Send>;

impl<P: Parts> Calls<P> {
    pub fn new(parts: P, store: Store, settings: Settings, log: Log, gate: Arc<Gate>) -> Self {
        let (redactor, sure) = (settings.redactor(), store.sure());
        gate.doubts(sure.clone());
        let copies = Arc::new(Copies::new(log.clone()));
        copies.start(&store, settings.folder.clone());
        let desk = Desk {
            parts,
            store,
            settings,
            log,
            copies,
            gate,
            sure,
            pages: HashMap::new(),
            shown: HashSet::new(),
            redactor,
            sessions: HashMap::new(),
            late: VecDeque::new(),
            epoch: 0,
        };
        Self {
            desk,
            live: None,
            unfinished: VecDeque::new(),
            without_notes: VecDeque::new(),
            goes_on_at: Duration::ZERO,
            next: None,
            papers: Papers::default(),
            leaves: None,
            saves_at: Duration::ZERO,
        }
    }

    /// Goes on with what a crash or a quit cut off.
    pub fn start(&mut self, now: Duration) {
        let calls = match self.desk.store.resume_calls() {
            Ok(calls) => calls,
            Err(error) => return self.desk.log.write(&format!("no Call goes on: {error}")),
        };
        for call in calls {
            if call.state != CallState::Running {
                self.unfinished.push_back(call.id);
                continue;
            }
            let end = self.desk.heard_until(&call);
            if self.desk.is_over(end) {
                self.desk.write("a Call that is over isn't stopped", |store| store.stop_call(call.id, end));
            }
            self.unfinished.push_back(call.id);
        }
        // Opening one ends what the owner was writing when everything stopped, and stores that before anybody reads it.
        let written_in = self.desk.write("nobody knows what the owner was writing", |store| store.written_in());
        written_in.unwrap_or_default().into_iter().for_each(|call| {
            self.desk.open(call);
        });
        self.find_calls_without_notes();
        self.settle(now);
    }

    fn find_calls_without_notes(&mut self) {
        if self.desk.settings.notes.is_some() {
            let calls = self.desk.write("nobody knows which Notes are missing", |store| store.calls_without_notes());
            self.without_notes = calls.unwrap_or_default().into();
        }
    }

    /// Runs until [`Input::Quit`].
    pub fn run(mut self, inbox: &Receiver<Input>) {
        let began = Instant::now();
        self.start(began.elapsed());
        loop {
            let input = match self.wake_at() {
                Some(wake_at) => inbox.recv_timeout(wake_at.saturating_sub(began.elapsed())),
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match input {
                Err(RecvTimeoutError::Disconnected) => break,
                Ok(input) => self.hear(input, began.elapsed()),
                Err(RecvTimeoutError::Timeout) => self.hear(Input::Tick, began.elapsed()),
            }
            if self.has_left(began.elapsed()) {
                break;
            }
        }
        self.quit();
    }

    pub fn wake_at(&self) -> Option<Duration> {
        let saves_at = (!self.desk.late.is_empty()).then_some(self.saves_at);
        let goes_on_at = (self.live.is_none() && !self.unfinished.is_empty()).then_some(self.goes_on_at);
        let asks_at = self.leaves.as_ref().filter(|leaves| !leaves.has_asked).map(|leaves| leaves.by);
        [self.live.as_ref().map(Live::wake_at), asks_at, saves_at, goes_on_at].into_iter().flatten().min()
    }

    /// Whether everything is on the disk after the owner quit. A recording that doesn't end can't hold Steno up. What the
    /// disk doesn't take does, until it is there or the owner says that it may go.
    fn has_left(&mut self, now: Duration) -> bool {
        let Self { desk, live, leaves: Some(leaves), .. } = self else { return false };
        if let Some(live) = live.as_mut().filter(|live| live.is_recording()) {
            if now < leaves.by {
                return false;
            }
            live.let_go(desk);
        }
        let unsaved = live.as_ref().filter(|live| live.has_unsaved_sound()).map(|live| live.id);
        let late = desk.late.front().map(|late| late.call);
        let Some(call) = unsaved.or(late).filter(|_| !leaves.loses) else {
            return true;
        };
        if leaves.by <= now && !std::mem::replace(&mut leaves.has_asked, true) {
            desk.parts.show(Update::Unsaved(call));
        }
        false
    }

    /// Everything else is in the store already.
    pub fn quit(mut self) {
        if let Some(live) = &mut self.live {
            live.let_go(&mut self.desk);
        }
        let calls: Vec<_> = self.desk.pages.keys().copied().collect();
        calls.into_iter().for_each(|call| self.papers.end_all(call, &mut self.desk));
        self.desk.save_late();
        self.desk.copies.finish(LAST_FILE);
        self.desk.parts.show(Update::Left);
    }

    pub fn hear(&mut self, input: Input, now: Duration) {
        match input {
            Input::Wish(wish) => self.wish(wish, now),
            Input::Settings(settings) => {
                let old = std::mem::replace(&mut self.desk.settings, *settings);
                let new = &self.desk.settings;
                if (&old.hides, &old.countries) != (&new.hides, &new.countries) {
                    self.desk.redactor = new.redactor();
                    self.desk.sessions.clear();
                }
                if old.servers != new.servers {
                    self.desk.parts.use_servers(new.servers.clone());
                }
                if old.speech != new.speech {
                    self.desk.parts.use_speech(new.speech.clone());
                }
                if old.folder != new.folder {
                    self.desk.copies.use_folder(&self.desk.store, new.folder.clone());
                    self.desk.late.retain(|late| late.what != FILE);
                }
                if old.drafts != new.drafts {
                    // Nothing more goes to a service whose key the owner took away. An agent may finish.
                    if matches!(old.drafts, Some(TextModel::Cloud(..))) {
                        self.papers.stop(&mut self.desk);
                    }
                    let calls: Vec<_> = self.desk.pages.keys().copied().collect();
                    calls.into_iter().for_each(|call| self.papers.find(call, &mut self.desk));
                }
                if old.notes != self.desk.settings.notes {
                    if let Some(live) = &mut self.live {
                        live.stop_noting(&mut self.desk, now);
                    }
                    self.find_calls_without_notes();
                }
            }
            Input::Speech(event) => {
                if let Some(input) = self.desk.parts.speech(event) {
                    self.tell(input, now);
                }
            }
            Input::Damaged(call, gap) => {
                if self.desk.open(call) {
                    self.desk.miss(call, gap);
                }
            }
            Input::Deleted(calls) => calls.into_iter().for_each(|call| self.deleted(call)),
            Input::Document { call, name, text, hidden, written, is_still, answer } => {
                let _ = answer.send(match is_still() {
                    true => papers::add_written(call, &name, &text, hidden, written, &mut self.desk),
                    false => Err(OTHER_SETTINGS.into()),
                });
            }
            Input::Drawn { call, name, drawn, is_still, answer } => {
                let _ = answer.send(match is_still() {
                    true => papers::draw_as_asked(call, &name, drawn, &mut self.desk),
                    false => Err(NotDrawn::Because(OTHER_SETTINGS.into())),
                });
            }
            Input::Quit { loses } => {
                self.leaves = Some(Leaves { by: now + LEAVING, loses, has_asked: false });
                self.next = None;
                // The next start makes the rest of it.
                self.desk.gate.end();
                self.tell(Input::Wish(Wish::Stop), now);
            }
            Input::Answered { ask, answer } if papers::is_ours(ask) => {
                self.papers.answered(ask, answer, &mut self.desk)
            }
            input => self.tell(input, now),
        }
        self.settle(now);
    }

    fn tell(&mut self, input: Input, now: Duration) {
        if let Some(live) = &mut self.live {
            live.hear(input, &mut self.desk, now);
        }
    }

    /// Goes on with whatever is next.
    fn settle(&mut self, now: Duration) {
        if let Some(live) = self.live.take_if(|live| live.is_over()) {
            self.desk.completed(live.id, live.wants_notes());
            if !live.is_only_notes {
                // Every document is read once more against the whole transcript.
                self.papers.read_again(live.id, &mut self.desk);
            }
        }
        if self.live.as_ref().is_none_or(|live| !live.is_recording())
            && let Some(app) = self.next.take()
        {
            self.start_call(app, now);
        }
        while self.live.is_none() && self.leaves.is_none() && self.goes_on_at <= now {
            // Notes of an older Call never hold up what is new.
            let Some(next) = self.unfinished.pop_front().or_else(|| self.without_notes.pop_front()) else { break };
            self.live = Live::go_on(next, &mut self.desk, now);
            if self.live.is_none() && !matches!(self.desk.store.call(next), Err(Error::NotFound)) {
                self.unfinished.push_back(next);
                self.goes_on_at = now + AGAIN;
            }
        }
        // The documents follow the Notes, which decide when enough new was said.
        if let Some(live) = self.live.as_mut().and_then(Live::take_news) {
            self.papers.find(live, &mut self.desk);
        }
        let has_room = self.live.as_ref().is_none_or(Live::has_room_for_papers);
        self.papers.go_on(has_room, &mut self.desk);
        let current = self.live.as_ref().filter(|live| live.phase() == Phase::Recording);
        let current = current.and_then(|live| live.now(&self.desk));
        self.desk.parts.show(Update::Now(current));
        let needs_memory = self.live.as_ref().is_some_and(|live| live.needs_memory(&self.desk));
        self.desk.parts.show(Update::NeedsMemory(needs_memory));
        if self.saves_at <= now && !self.desk.save_late() {
            self.saves_at = now + RETRY;
        }
        self.tidy();
    }

    /// Lets go of every page that nobody needs any more. A window can close at any moment, so that alone says nothing.
    fn tidy(&mut self) {
        let Self { desk, live, papers, .. } = self;
        let is_needed = |call: &CallId| {
            desk.shown.contains(call)
                || live.as_ref().is_some_and(|live| live.id == *call)
                || papers.need(*call)
                || desk.late.iter().any(|late| late.call == *call)
        };
        let gone: Vec<_> = desk.pages.keys().filter(|call| !is_needed(call)).copied().collect();
        for call in gone {
            desk.sessions.remove(&call);
            let Some(page) = desk.pages.remove(&call) else { continue };
            // Nobody can take back any more that an image went away. What can't be read may need any of them.
            if page.unread.is_empty() {
                let boards = page.papers.iter().filter_map(|paper| paper.sheet.board());
                let used = boards.flat_map(|board| board.board().drawing().file_ids().map(str::to_owned));
                let used: Vec<_> = used.collect();
                desk.write("the images of a Call stay longer", |store| store.keep_images(call, &used));
            }
        }
    }

    /// Shows a Call, at this moment when there is one.
    fn open(&mut self, call: CallId, opens_at: Option<TurnId>) {
        if self.desk.open(call) {
            self.desk.shown.insert(call);
            let page = Page { opens_at, ..self.desk.pages[&call].clone() };
            self.desk.parts.show(Update::Page(call, Change::Opened(page.into())));
            self.papers.find(call, &mut self.desk);
        }
    }

    fn wish(&mut self, wish: Wish, now: Duration) {
        match wish {
            Wish::Start(_) if self.leaves.is_some() => self.desk.gate.end(),
            Wish::Start(app) => self.start_call(app, now),
            Wish::Stop => {
                self.next.take_if(|_| !self.desk.gate.now().is_on);
                self.tell(Input::Wish(wish), now);
            }
            Wish::Mute(_) | Wish::Reminded => self.tell(Input::Wish(wish), now),
            Wish::Open(call) => self.open(call, None),
            Wish::OpenAt(call, turn) => self.open(call, Some(turn)),
            Wish::Close(call) => {
                self.papers.end_all(call, &mut self.desk);
                self.desk.shown.remove(&call);
            }
            Wish::Draft(call, asked) => self.papers.write(call, &asked, &mut self.desk),
            Wish::Board(call, asked) => self.papers.draw(call, &asked, &mut self.desk),
            Wish::EditBoard(call, name, step) => self.papers.change(call, &name, &step, &mut self.desk),
            Wish::Begin(call, name, id) => self.papers.begin(call, &name, &id, &mut self.desk),
            Wish::End(call, name) => self.papers.end(call, &name, &mut self.desk),
            Wish::HoldBoard(call, name, ids) => self.papers.hold(call, &name, &ids, &mut self.desk),
            Wish::EditDraft(call, name, text) => self.papers.edit(call, &name, &text, &mut self.desk),
            Wish::DraftAgain(call, name) => self.papers.again(call, &name, &mut self.desk),
            Wish::OpenInT3Code(call, name) => self.papers.open_in_t3_code(call, &name, &mut self.desk),
            Wish::DeleteDraft(call, name) => self.papers.delete(call, &name, &mut self.desk),
            Wish::KeepDraft(call, paper) => self.papers.bring_back(call, *paper, &mut self.desk),
            Wish::SetProject(call, project) => self.papers.use_project(call, project, &mut self.desk),
            wish => {
                let is_live = |call| self.live.as_ref().is_some_and(|live| live.id == call);
                if let Some(call) = self.desk.edit(wish) {
                    self.desk.save_late();
                    self.desk.parts.show(Update::Saved(call));
                    if !is_live(call) {
                        self.desk.write_file(call);
                    }
                }
            }
        }
    }

    fn start_call(&mut self, app: Option<(String, String)>, now: Duration) {
        // The owner ended it again before it began.
        if !self.desk.gate.now().is_on || self.live.as_ref().is_some_and(|live| live.phase() == Phase::Recording) {
            return;
        }
        if self.live.as_ref().is_some_and(Live::is_recording) {
            self.next = Some(app);
            return;
        }
        // An older one that still has something left to do waits for this one.
        if let Some(live) = self.live.take_if(|live| live.can_wait()).as_mut() {
            live.let_go(&mut self.desk);
            self.unfinished.push_front(live.id);
        }
        if self.live.is_some() {
            // Its last sound is only in memory, because the disk is full.
            self.desk.parts.show(Update::NotStarted(Error::DiskFull));
        } else {
            self.live = Live::start(app, &mut self.desk, now);
        }
        // Its window comes with it.
        match self.live.as_ref().filter(|live| live.phase() == Phase::Recording).map(|live| live.id) {
            Some(call) => self.wish(Wish::Open(call), now),
            None => self.desk.gate.end(),
        }
    }

    fn deleted(&mut self, call: CallId) {
        if let Some(mut live) = self.live.take_if(|live| live.id == call) {
            live.let_go(&mut self.desk);
        }
        self.unfinished.retain(|other| *other != call);
        self.without_notes.retain(|other| *other != call);
        self.papers.forget(call, &mut self.desk);
        self.desk.shown.remove(&call);
        self.desk.late.retain(|late| late.call != call);
        self.desk.copies.forget(&self.desk.store, call);
        self.desk.pages.remove(&call);
    }
}

impl<P: Parts> Desk<P> {
    /// Writes to the store, and to the log when that fails. Gives what came out.
    fn write<T>(&mut self, what: &str, write: impl FnOnce(&mut Store) -> steno_store::Result<T>) -> Option<T> {
        let result = write(&mut self.store);
        result.inspect_err(|error| self.log.write(&format!("{what}: {error}"))).ok()
    }

    /// Stores a change, now or as soon as the disk takes it. Until then only this knows it.
    fn keep(
        &mut self,
        call: CallId,
        what: String,
        write: impl FnMut(&mut Store) -> steno_store::Result<()> + Send + 'static,
    ) {
        let late = Late { call, what, write: Box::new(write) };
        // The new one goes to the end, because the file has to come after everything that is in it.
        self.late.retain(|there| late.what.is_empty() || (there.call, &there.what) != (call, &late.what));
        self.late.push_back(late);
        // With more than this one, the disk refused something a moment ago.
        if self.late.len() == 1 {
            self.save_late();
        }
    }

    /// Tries everything that isn't stored yet, in order. Says whether nothing is left.
    fn save_late(&mut self) -> bool {
        while let Some(late) = self.late.front_mut() {
            let result = (late.write)(&mut self.store);
            let (call, was_late) = (late.call, self.pages.get(&late.call).is_some_and(|page| page.is_late));
            let error = match result {
                Err(error @ (Error::DiskFull | Error::Database(_))) => error,
                result => {
                    self.late.pop_front();
                    if let Err(error) = result {
                        self.log.write(&format!("a change in a Call isn't saved: {error}"));
                    }
                    if was_late && !self.is_late(call) {
                        self.change(call, Change::Late(false));
                    }
                    continue;
                }
            };
            if !was_late {
                self.log.write(&format!("a change in a Call is saved later: {error}"));
                self.change(call, Change::Late(true));
            }
            return false;
        }
        true
    }

    fn is_late(&self, call: CallId) -> bool {
        self.late.iter().any(|late| late.call == call)
    }

    /// Keeps and shows that something wasn't recorded, or can't be read any more. It can come up once more.
    fn miss(&mut self, call: CallId, gap: Gap) {
        let is_in = |there: &Gap| {
            there.source == gap.source && there.gap.start <= gap.gap.start && gap.gap.end <= there.gap.end
        };
        if self.pages.get(&call).is_some_and(|page| page.gaps.iter().any(is_in)) {
            return;
        }
        let kept = gap.clone();
        self.keep(call, format!("{gap:?}"), move |store| store.add_gap(call, &kept));
        self.change(call, Change::Gap(gap));
    }

    /// Changes the page, here and in the window.
    fn change(&mut self, call: CallId, change: Change) {
        if self.shown.contains(&call) {
            self.parts.show(Update::Page(call, change.clone()));
        }
        if let Some(page) = self.pages.get_mut(&call) {
            page.apply(change);
        }
    }

    /// Gets a Call from the store, unless it is here. Says whether it is there.
    fn open(&mut self, call: CallId) -> bool {
        if !self.pages.contains_key(&call) {
            let page = self.write("a Call can't be opened", |store| load(store, call));
            let Some(page) = page else { return false };
            if !page.unread.is_empty() {
                self.log.write(&format!("{} documents of Call {} can't be read", page.unread.len(), call.0));
            }
            let written_in = page.papers.iter().filter(|paper| paper.is_written_in()).cloned().collect::<Vec<_>>();
            self.pages.insert(call, page);
            // A crash came in the middle of that. What is there of it stays.
            for mut paper in written_in {
                paper.end();
                self.save_paper(call, paper);
            }
        }
        self.pages.contains_key(&call)
    }

    /// Steno was gone for so long that nobody expects a Call to go on that was heard until then.
    fn is_over(&self, end: SystemTime) -> bool {
        self.parts.time().duration_since(end).is_ok_and(|gone| gone > OVER)
    }

    /// When the last sound of this Call was recorded.
    fn heard_until(&mut self, call: &Call) -> SystemTime {
        let recorded = self.write("the sound of a Call can't be found", |store| store.recorded(call.id));
        let sources = recorded.iter().flat_map(|(sources, _)| sources);
        let ends = sources.filter_map(|source| Some(source.sound.last()?.end));
        call.started_at + time(ends.max().unwrap_or(0))
    }

    /// Does what the owner changed in a Call. Gives the Call when something did.
    fn edit(&mut self, wish: Wish) -> Option<CallId> {
        let (call, notes) = match wish {
            Wish::Title(call, title) => {
                self.rename(call, title);
                return Some(call);
            }
            Wish::Name(call, speaker, name) => {
                let speakers = self.pages.get(&call)?.speakers.clone().with_name(speaker, &name);
                return self.edit_speakers(call, speakers, move |s| s.name_speaker(call, speaker, &name));
            }
            Wish::Join(call, one, other) => {
                let speakers = self.pages.get(&call)?.speakers.clone().with_person(one, Some(other));
                return self.edit_speakers(call, speakers, move |s| s.join_speakers(call, one, other));
            }
            Wish::Split(call, speaker) => {
                let speakers = self.pages.get(&call)?.speakers.clone().with_person(speaker, None);
                return self.edit_speakers(call, speakers, move |s| s.split_speaker(call, speaker));
            }
            Wish::AddNote(call, kind, text) => (
                call,
                self.notes(call, |notes| {
                    notes.add(kind, &text);
                })?,
            ),
            Wish::EditNote(call, line) => (call, self.notes(call, |notes| notes.edit(*line))?),
            Wish::RemoveNote(call, line) => (call, self.notes(call, |notes| notes.remove(line))?),
            _ => return None,
        };
        self.save_notes(call, notes);
        Some(call)
    }

    fn edit_speakers(
        &mut self,
        call: CallId,
        speakers: Speakers,
        edit: impl FnMut(&mut Store) -> steno_store::Result<()> + Send + 'static,
    ) -> Option<CallId> {
        self.keep(call, String::new(), edit);
        self.change(call, Change::Speakers(speakers));
        Some(call)
    }

    fn rename(&mut self, call: CallId, title: String) {
        let kept = title.clone();
        self.keep(call, "title".into(), move |store| store.rename_call(call, &kept));
        self.change(call, Change::Title(title));
    }

    fn notes(&mut self, call: CallId, edit: impl FnOnce(&mut Notes)) -> Option<Notes> {
        let mut notes = self.pages.get(&call)?.notes.clone();
        edit(&mut notes);
        Some(notes)
    }

    fn save_notes(&mut self, call: CallId, notes: Notes) {
        let (text, kept) = (notes_text(&notes), notes.clone());
        // Late words can give the Notes another title. The Call follows, unless the owner wrote its title.
        let is_from_notes = |page: &Page| page.title == page.notes.title && page.title != notes.title;
        let title = Some(notes.title.clone()).filter(|title| !title.is_empty());
        let title = title.filter(|_| self.pages.get(&call).is_some_and(is_from_notes));
        self.keep(call, "Notes".into(), move |store| store.save_notes(call, &kept, &text));
        self.change(call, Change::Notes(Box::new(notes)));
        title.into_iter().for_each(|title| self.rename(call, title));
    }

    /// Nothing is left to do for the Call itself. Its title comes from the Notes, unless the owner gave one.
    fn completed(&mut self, call: CallId, wants_notes: bool) {
        self.change(call, Change::WantsNotes(wants_notes));
        // What went wrong for good stays in sight.
        let status = self.pages.get(&call).and_then(|page| page.status.clone());
        let is_lasting = |trouble: &Trouble| matches!(trouble, Trouble::WordsMissing | Trouble::NotesUnfinished);
        let status = status.map(|mut status| {
            status.trouble.retain(is_lasting);
            Status { phase: Phase::Complete, ..status }
        });
        self.change(call, Change::Status(status.filter(|status| !status.trouble.is_empty())));
        let page = self.pages.get(&call);
        let title = page.filter(|page| page.title == first_title(page) && !page.notes.title.is_empty());
        if let Some(title) = title.map(|page| page.notes.title.clone()) {
            self.rename(call, title);
        }
        self.write_file(call);
        self.parts.show(Update::Saved(call));
    }

    /// The files come after everything that is in them, so they wait in the same queue for their turn.
    fn write_file(&mut self, call: CallId) {
        let copies = self.copies.clone();
        self.keep(call, FILE.into(), move |store| {
            copies.add(store, call);
            Ok(())
        });
    }

    /// The same for a change that can come while the Call still runs. Its files come once it is over.
    fn write_file_after(&mut self, call: CallId) {
        let copies = self.copies.clone();
        self.keep(call, FILE.into(), move |store| {
            if matches!(store.call(call)?.state, CallState::Complete(_)) {
                copies.add(store, call);
            }
            Ok(())
        });
    }

    /// Hides private details from a model that isn't on this Mac, and gives the way back. `hidden` is what the same text hid
    /// before.
    fn hide(
        &mut self,
        call: CallId,
        model: &TextModel,
        text: &str,
        hidden: &[(Detail, String)],
    ) -> (String, Option<Session>) {
        if !model.is_elsewhere() {
            return (text.into(), None);
        }
        let (text, way_back) = self.hide_from_services(call, text, hidden);
        (text, Some(way_back))
    }

    fn hide_from_services(&mut self, call: CallId, text: &str, hidden: &[(Detail, String)]) -> (String, Session) {
        let session = self.sessions.entry(call).or_insert_with(|| self.redactor.session());
        self.pages.get(&call).into_iter().for_each(|page| insist_on_names(session, page));
        (hide_all(session, text, hidden), session.clone())
    }
}

/// Somebody whom the owner named is private because of who they are.
pub fn insist_on_names(session: &mut Session, page: &Page) {
    let names = page.people.iter().filter_map(|who| page.speakers.name(*who));
    names.for_each(|name| session.insist(name, Detail::Name));
}

/// Hides what a text has for private details, and these in any case.
pub fn hide_all(session: &mut Session, text: &str, details: &[(Detail, String)]) -> String {
    /// It is in no text, and no part of a word.
    const EDGE: char = '\u{e000}';
    let mut apart = text.to_owned();
    for (kind, detail) in details.iter().filter(|(_, detail)| !detail.is_empty()) {
        session.insist(detail, *kind);
        // Somebody can write a stand-in right against another letter. What it stands for is only recognised by itself.
        let glued = |at: usize, text: &str| {
            let (before, after) = (text[..at].chars().next_back(), text[at + detail.len()..].chars().next());
            [before, after].into_iter().flatten().any(char::is_alphanumeric)
        };
        let places: Vec<_> = apart.match_indices(detail).map(|(at, _)| at).filter(|at| glued(*at, &apart)).collect();
        for at in places.into_iter().rev() {
            apart.insert(at + detail.len(), EDGE);
            apart.insert(at, EDGE);
        }
    }
    session.hide(&apart).replace(EDGE, "")
}

/// Puts the private details back that this question hid, and gives those that it put back.
fn restore(way_back: Option<&Session>, answer: &str) -> (String, Vec<(Detail, String)>) {
    let Some(session) = way_back else { return (answer.into(), Vec::new()) };
    let mut details = Vec::new();
    // Both read the same text, so nothing comes back that isn't told.
    let mut put_back = |text: &str| {
        details.extend(session.details_in(text));
        session.restore(text)
    };
    // A quote in a detail would break the JSON around it.
    let text = match serde_json::from_str::<serde_json::Value>(answer) {
        Ok(mut value) => {
            restore_in(&mut value, &mut put_back);
            value.to_string()
        }
        Err(_) => put_back(answer),
    };
    (text, details)
}

fn restore_in(value: &mut serde_json::Value, put_back: &mut impl FnMut(&str) -> String) {
    use serde_json::Value::*;
    match value {
        String(text) => *text = put_back(text),
        Array(values) => values.iter_mut().for_each(|value| restore_in(value, put_back)),
        Object(fields) => fields.values_mut().for_each(|value| restore_in(value, put_back)),
        Null | Bool(_) | Number(_) => {}
    }
}

/// A Call as the store has it.
pub fn load(store: &Store, call: CallId) -> steno_store::Result<Page> {
    let Call { id, title, started_at, sources, misses_words, wants_notes, state, project, .. } = store.call(call)?;
    let transcripts = sources.iter().map(|source| Ok((source.id, store.transcript(call, source.id)?)));
    let transcripts: BTreeMap<_, _> = transcripts.collect::<steno_store::Result<_>>()?;
    let (mut papers, mut unread) = (Vec::new(), Vec::new());
    for Artifact { name, .. } in store.artifacts(call)? {
        // One that is damaged doesn't take the Call along.
        match store.draft::<papers::Kept>(call, &name) {
            Ok(None) => {}
            Ok(Some(kept)) => match kept.paper(name.clone()) {
                Some(paper) => papers.push(paper),
                None => unread.push(name),
            },
            Err(Error::Damaged) => unread.push(name),
            Err(error) => return Err(error),
        }
    }
    let mut page = Page {
        id,
        title,
        started_at,
        transcripts,
        cleaned: store.cleaned(call)?,
        speakers: store.speakers(call)?,
        gaps: store.gaps(call)?,
        notes: store.notes(call)?.unwrap_or_default(),
        papers,
        unread,
        status: misses_words.then(words_missing),
        is_late: false,
        wants_notes: wants_notes && matches!(state, CallState::Complete(_)),
        people: Vec::new(),
        opens_at: None,
        notes_failed: None,
        project: project.map(Project::at),
        sources,
    };
    let people: Vec<SpeakerId> = page.turns().iter().map(|turn| turn.speaker).collect();
    people.into_iter().for_each(|speaker| page.meet(speaker));
    Ok(page)
}

/// What stays in sight of a Call when some of its sound couldn't become text. The next start tries that again.
fn words_missing() -> Status {
    Status {
        phase: Phase::Complete,
        muted_by: None,
        offers_mute: false,
        reminds: false,
        room: call::Room::Everything,
        trouble: vec![Trouble::WordsMissing],
    }
}

/// A Call as Home shows it. `None` while it is recorded, because Home has another place for that one.
pub fn entry(store: &Store, call: CallId) -> steno_store::Result<Option<Entry>> {
    if store.call(call)?.state == CallState::Running {
        return Ok(None);
    }
    let page = load(store, call)?;
    let text = |is_raw: bool| {
        let line = |turn: &Turn| {
            let cleaned = page.cleaned.get(&turn.id).filter(|_| !is_raw);
            format!("{}: {}", page.name(turn.speaker), cleaned.unwrap_or(&turn.text))
        };
        page.turns().into_iter().map(line).collect::<Vec<_>>().join("\n")
    };
    let (raw, cleaned) = (text(true), text(false));
    let mut speakers = Vec::new();
    for name in page.people.iter().map(|speaker| page.name(*speaker)) {
        if !speakers.contains(&name) {
            speakers.push(name);
        }
    }
    let at = jiff::Timestamp::try_from(page.started_at).unwrap_or_default().to_zoned_datetime(TimeZone::system());
    let minutes = (time(page.end()).as_secs() + 30) / 60;
    let kind = Kind::Call { id: call, title: page.title.clone(), minutes: minutes.max(1) as u32, speakers };
    let cleaned = (cleaned != raw).then_some(cleaned);
    Ok(Some(Entry { id: CALL + call.0 as u64, at, kind, raw, cleaned }))
}

/// Entries of Calls on Home are numbered from here, far from those of dictations.
pub const CALL: u64 = 1 << 61;

impl Settings {
    fn redactor(&self) -> Redactor {
        redactor(&self.hides, &self.countries)
    }
}

/// Finds these kinds of details as people write them in these countries.
pub fn redactor(hides: &[Detail], countries: &[String]) -> Redactor {
    let countries: Vec<_> = countries.iter().filter_map(|code| Country::from_code(code)).collect();
    Redactor::new(hides, &countries)
}

/// What the Notes say, for search and the Markdown file.
pub fn notes_text(notes: &Notes) -> NotesText {
    use steno_notes::Kind;
    let lines = |kind| {
        let lines = notes.lines().iter().filter(|line| line.kind == kind);
        lines.map(|line| NoteLine { text: line.to_string(), at: (!line.turns.is_empty()).then_some(line.at) }).collect()
    };
    NotesText {
        summary: notes.summary.clone(),
        decisions: lines(Kind::Decision),
        todos: lines(Kind::ToDo),
        questions: lines(Kind::Question),
    }
}

/// The title until the Notes or the owner give another one.
fn first_title(page: &Page) -> &str {
    page.sources.iter().find(|source| !source.is_owner).map_or(IN_ROOM, |source| &source.name)
}

const IN_ROOM: &str = "In the room";

pub fn time(samples: u64) -> Duration {
    Duration::from_secs_f64(samples as f64 / f64::from(SAMPLE_RATE))
}

fn samples(time: Duration) -> u64 {
    (time.as_nanos() * u128::from(SAMPLE_RATE) / 1_000_000_000) as u64
}
