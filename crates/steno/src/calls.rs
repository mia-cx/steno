//! The Engine of a Call: joins the rules in `steno-core` with both sides of the sound, the models and the store.
//!
//! It has a thread and a connection to the store of its own, so that Talk never waits for it. One Call is live at a time:
//! the one that records, or else the last one that still has something left to do. Everything about it is in the store at
//! every moment, so a crash, a quit and a newer Call that needs its place are all the same: it goes on later from there.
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

pub use page::{Change, Page, Paper, Work};
pub use parts::{Answer, Failure, Now, Parts, Pressure, Question, Settings, TextModel, Update, Wish};

use crate::{
    engine::Log,
    state::{Entry, Kind},
};
use jiff::tz::TimeZone;
use live::Live;
use papers::Papers;
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant, SystemTime},
};
use steno_core::{
    SAMPLE_RATE,
    call::{Phase, Status, Trouble},
    transcript::{SpeakerId, Turn},
};
use steno_notes::Notes;
use steno_redact::{Country, Redactor, Session};
use steno_store::{Call, CallId, CallState, NoteLine, NotesText, Store};

/// When Steno was gone for longer than this, the Call that a crash cut off is over.
const OVER: Duration = Duration::from_secs(15 * 60);
/// How long Steno waits for the last sound when it quits.
const LEAVING: Duration = Duration::from_secs(2);

/// Everything that the Engine of a Call hears about.
pub enum Input {
    Wish(Wish),
    Settings(Box<Settings>),
    Sound(steno_mac::call::Event),
    Speech(steno_speech::Event),
    Stopped,
    Heard {
        stream: u64,
        heard: steno_speech::Heard,
    },
    /// A stream gave its last words. `is_whole` is false when some are missing.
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
    /// These Calls were deleted.
    Deleted(Vec<CallId>),
    Tick,
    Quit,
}

pub struct Calls<P> {
    desk: Desk<P>,
    live: Option<Live>,
    /// Calls that still have something left to do, the next one first.
    unfinished: VecDeque<CallId>,
    papers: Papers,
    leaves_by: Option<Duration>,
}

/// What all Calls share.
struct Desk<P> {
    parts: P,
    store: Store,
    settings: Settings,
    log: Log,
    /// Those that a window shows, and the live one.
    pages: HashMap<CallId, Page>,
    shown: HashSet<CallId>,
    redactor: Redactor,
    /// The stand-ins for private details, for each Call.
    sessions: HashMap<CallId, Session>,
    /// How many Calls were live. It keeps late answers for one of them away from the next.
    epoch: u64,
}

impl<P: Parts> Calls<P> {
    pub fn new(parts: P, store: Store, settings: Settings, log: Log) -> Self {
        let redactor = settings.redactor();
        let desk = Desk {
            parts,
            store,
            settings,
            log,
            pages: HashMap::new(),
            shown: HashSet::new(),
            redactor,
            sessions: HashMap::new(),
            epoch: 0,
        };
        Self { desk, live: None, unfinished: VecDeque::new(), papers: Papers::default(), leaves_by: None }
    }

    /// Goes on with what a crash or a quit cut off.
    pub fn start(&mut self, now: Duration) {
        let calls = match self.desk.store.resume_calls() {
            Ok(calls) => calls,
            Err(error) => return self.desk.log.write(&format!("no Call goes on: {error}")),
        };
        for call in calls {
            let end = self.desk.heard_until(&call);
            let is_over = self.desk.parts.time().duration_since(end).is_ok_and(|gone| gone > OVER);
            if call.state == CallState::Running && is_over {
                self.desk.write("a Call that is over isn't stopped", |store| store.stop_call(call.id, end));
            }
            self.unfinished.push_back(call.id);
        }
        self.settle(now);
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
        [self.live.as_ref().map(Live::wake_at), self.leaves_by].into_iter().flatten().min()
    }

    /// Whether the last sound is on the disk after the owner quit, or that takes too long.
    fn has_left(&self, now: Duration) -> bool {
        let is_recording = self.live.as_ref().is_some_and(Live::is_recording);
        self.leaves_by.is_some_and(|by| !is_recording || by <= now)
    }

    /// Everything else is in the store already.
    pub fn quit(mut self) {
        if let Some(live) = &mut self.live {
            live.let_go(&mut self.desk);
        }
        self.desk.parts.show(Update::Left);
    }

    pub fn hear(&mut self, input: Input, now: Duration) {
        match input {
            Input::Wish(wish) => self.wish(wish, now),
            Input::Settings(settings) => {
                self.desk.redactor = settings.redactor();
                self.desk.sessions.clear();
                self.desk.settings = *settings;
            }
            Input::Speech(event) => {
                if let Some(input) = self.desk.parts.speech(event) {
                    self.tell(input, now);
                }
            }
            Input::Deleted(calls) => calls.into_iter().for_each(|call| self.deleted(call)),
            Input::Quit => {
                self.leaves_by = Some(now + LEAVING);
                // The next start makes the rest of it.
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
            let id = live.id;
            self.desk.completed(id);
            // Every document is read once more against the whole transcript.
            self.papers.read_again(id, &mut self.desk);
            self.desk.let_go_of(id);
        }
        while self.live.is_none() && self.leaves_by.is_none() {
            let Some(next) = self.unfinished.pop_front() else { break };
            self.live = Live::go_on(next, &mut self.desk, now);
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
    }

    fn wish(&mut self, wish: Wish, now: Duration) {
        match wish {
            Wish::Start(app) => self.start_call(app, now),
            Wish::Stop | Wish::Mute(_) | Wish::Reminded => self.tell(Input::Wish(wish), now),
            Wish::Open(call) => {
                if self.desk.open(call) {
                    self.desk.shown.insert(call);
                    let page = Box::new(self.desk.pages[&call].clone());
                    self.desk.parts.show(Update::Page(call, Change::Opened(page)));
                    self.papers.find(call, &mut self.desk);
                }
            }
            Wish::Close(call) => {
                self.desk.shown.remove(&call);
                if self.live.as_ref().is_none_or(|live| live.id != call) {
                    self.desk.let_go_of(call);
                }
            }
            Wish::Draft(call, asked) => self.papers.add(call, &asked, &mut self.desk),
            Wish::EditDraft(call, name, text) => self.papers.edit(call, &name, &text, &mut self.desk),
            Wish::DraftAgain(call, name) => self.papers.again(call, &name, &mut self.desk),
            wish => {
                let is_live = |call| self.live.as_ref().is_some_and(|live| live.id == call);
                if let Some(call) = self.desk.edit(wish) {
                    self.desk.parts.show(Update::Saved(call));
                    if !is_live(call) {
                        self.desk.write_file(call);
                    }
                }
            }
        }
    }

    fn start_call(&mut self, app: Option<(String, String)>, now: Duration) {
        if self.live.as_ref().is_some_and(|live| live.phase() == Phase::Recording) {
            return;
        }
        // An older one that still has something left to do waits for this one.
        if let Some(mut live) = self.live.take() {
            live.let_go(&mut self.desk);
            self.unfinished.push_front(live.id);
            self.desk.let_go_of(live.id);
        }
        self.live = Live::start(app, &mut self.desk, now);
        // Its window comes with it.
        if let Some(call) = self.live.as_ref().map(|live| live.id) {
            self.wish(Wish::Open(call), now);
        }
    }

    fn deleted(&mut self, call: CallId) {
        if let Some(mut live) = self.live.take_if(|live| live.id == call) {
            live.let_go(&mut self.desk);
        }
        self.unfinished.retain(|other| *other != call);
        self.papers.forget(call, &mut self.desk);
        self.desk.shown.remove(&call);
        self.desk.pages.remove(&call);
    }
}

impl<P: Parts> Desk<P> {
    /// Writes to the store, and to the log when that fails. Gives what came out.
    fn write<T>(&mut self, what: &str, write: impl FnOnce(&mut Store) -> steno_store::Result<T>) -> Option<T> {
        let result = write(&mut self.store);
        result.inspect_err(|error| self.log.write(&format!("{what}: {error}"))).ok()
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
            self.pages.extend(page.map(|page| (call, page)));
        }
        self.pages.contains_key(&call)
    }

    /// Forgets a page that nobody looks at.
    fn let_go_of(&mut self, call: CallId) {
        if !self.shown.contains(&call) {
            self.pages.remove(&call);
            self.sessions.remove(&call);
        }
    }

    /// When the last sound of this Call was recorded.
    fn heard_until(&mut self, call: &Call) -> SystemTime {
        let recorded = self.write("the sound of a Call can't be found", |store| store.recorded(call.id));
        let ends = recorded.iter().flatten().filter_map(|source| Some(source.sound.last()?.end));
        call.started_at + time(ends.max().unwrap_or(0))
    }

    /// Does what the owner changed in a Call. Gives the Call when something did.
    fn edit(&mut self, wish: Wish) -> Option<CallId> {
        let (call, notes) = match wish {
            Wish::Title(call, title) => {
                self.write("a title isn't saved", |store| store.rename_call(call, &title))?;
                self.change(call, Change::Title(title));
                return Some(call);
            }
            Wish::Name(call, speaker, name) => {
                return self.edit_speakers(call, |s| s.name_speaker(call, speaker, &name));
            }
            Wish::Join(call, one, other) => return self.edit_speakers(call, |s| s.join_speakers(call, one, other)),
            Wish::Split(call, speaker) => return self.edit_speakers(call, |s| s.split_speaker(call, speaker)),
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

    fn edit_speakers(&mut self, call: CallId, edit: impl FnOnce(&Store) -> steno_store::Result<()>) -> Option<CallId> {
        let speakers = self.write("a Speaker isn't saved", |store| edit(store).and_then(|()| store.speakers(call)))?;
        self.change(call, Change::Speakers(speakers));
        Some(call)
    }

    fn notes(&mut self, call: CallId, edit: impl FnOnce(&mut Notes)) -> Option<Notes> {
        let mut notes = self.pages.get(&call)?.notes.clone();
        edit(&mut notes);
        Some(notes)
    }

    fn save_notes(&mut self, call: CallId, notes: Notes) {
        let text = notes_text(&notes);
        self.write("the Notes aren't saved", |store| store.save_notes(call, &notes, &text));
        self.change(call, Change::Notes(Box::new(notes)));
    }

    /// Nothing is left to do for the Call itself. Its title comes from the Notes, unless the owner gave one.
    fn completed(&mut self, call: CallId) {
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
            self.write("a title isn't saved", |store| store.rename_call(call, &title));
            self.change(call, Change::Title(title));
        }
        self.write_file(call);
        self.parts.show(Update::Saved(call));
    }

    fn write_file(&mut self, call: CallId) {
        if let Some(folder) = self.settings.folder.clone() {
            self.write("the Markdown file isn't written", |store| store.write_markdown(call, &folder));
        }
    }

    /// Hides private details from a model that isn't on this Mac.
    fn hide(&mut self, call: CallId, model: &TextModel, text: String) -> String {
        if !model.is_elsewhere() {
            return text;
        }
        self.sessions.entry(call).or_insert_with(|| self.redactor.session()).hide(&text)
    }

    /// Puts the private details back.
    fn restore(&self, call: CallId, model: &TextModel, answer: &str) -> String {
        let Some(session) = self.sessions.get(&call).filter(|_| model.is_elsewhere()) else { return answer.into() };
        // A quote in a detail would break the JSON around it.
        match serde_json::from_str::<serde_json::Value>(answer) {
            Ok(mut value) => {
                restore_in(&mut value, session);
                value.to_string()
            }
            Err(_) => session.restore(answer),
        }
    }
}

fn restore_in(value: &mut serde_json::Value, session: &Session) {
    use serde_json::Value::*;
    match value {
        String(text) => *text = session.restore(text),
        Array(values) => values.iter_mut().for_each(|value| restore_in(value, session)),
        Object(fields) => fields.values_mut().for_each(|value| restore_in(value, session)),
        Null | Bool(_) | Number(_) => {}
    }
}

/// A Call as the store has it.
fn load(store: &Store, call: CallId) -> steno_store::Result<Page> {
    let Call { id, title, started_at, sources, .. } = store.call(call)?;
    let transcripts = sources.iter().map(|source| Ok((source.id, store.transcript(call, source.id)?)));
    let transcripts: BTreeMap<_, _> = transcripts.collect::<steno_store::Result<_>>()?;
    let papers = store.artifacts(call)?.into_iter().filter_map(|artifact| {
        let draft = store.draft(call, &artifact.name).transpose()?;
        Some(draft.map(|draft| Paper { name: artifact.name, draft, work: Work::Done }))
    });
    let mut page = Page {
        id,
        title,
        started_at,
        transcripts,
        cleaned: store.cleaned(call)?,
        speakers: store.speakers(call)?,
        gaps: store.gaps(call)?,
        notes: store.notes(call)?.unwrap_or_default(),
        papers: papers.collect::<steno_store::Result<_>>()?,
        status: None,
        people: Vec::new(),
        sources,
    };
    let people: Vec<SpeakerId> = page.turns().iter().map(|turn| turn.speaker).collect();
    people.into_iter().for_each(|speaker| page.meet(speaker));
    Ok(page)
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
        let countries: Vec<_> = self.countries.iter().filter_map(|code| Country::from_code(code)).collect();
        Redactor::new(&self.hides, &countries)
    }
}

/// What the Notes say, for search and the Markdown file.
fn notes_text(notes: &Notes) -> NotesText {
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

fn time(samples: u64) -> Duration {
    Duration::from_secs_f64(samples as f64 / f64::from(SAMPLE_RATE))
}

fn samples(time: Duration) -> u64 {
    (time.as_secs_f64() * f64::from(SAMPLE_RATE)) as u64
}
