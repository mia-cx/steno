//! The Engine: joins the rules of Talk with the microphone, the models, other apps and the store.
//!
//! It runs on one thread and never waits for anything. What takes time goes to a [`World`], and comes back as [`Input`].
mod log;
pub mod mac;
mod noticing;
mod recovery;
mod saved;
mod speech;
#[cfg(test)]
mod tests;
mod world;

pub use log::Log;
pub use saved::word_lists;
pub use world::{Chore, Folders, Update, World};

use crate::{
    agents,
    calls::{self, CALL, TextModel},
    models::{self, Job, Package},
    state::{
        Action, AppRule, AppSwitch, CallApp, Deleted, Detail, Entry, Export, Kept, Kind, Mode, ModelTrouble, NotThere,
        Now, OldWriting, Pairs, Permission, Secret, Service, State, Switch, Trouble,
    },
    tab,
};
use noticing::Noticing;
use recovery::Recovery;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant, SystemTime},
};
use steno_core::{
    SAMPLE_RATE,
    talk::{self, Around, Event, Id, Notice, Press, Talk, Why},
    transcript::Token,
    word_lists::Pair,
};
use steno_mac::{
    GlobeUse, apple_model,
    microphone::{self, Loudness},
    permissions::{AppSound, Control, Microphone, Permissions},
};
use steno_redact::Kind as Hidden;
use steno_store::{Audio, CallId, Dictation, DictationId, Error, KeyStore, Recorder, SecretStore, Store, Written};

/// A longer gap in the sound is this long for the models, and as long as it was in the recording.
const GAP: u64 = SAMPLE_RATE as u64;
/// What couldn't be cleared or saved gets another try after this long.
const AGAIN: Duration = Duration::from_secs(60);
/// How long Steno may still work after the owner quit it, for a text that is on its way.
const LEAVING: Duration = Duration::from_secs(10);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// More than anybody dictates in the longest time that texts stay.
const MOST: usize = 100_000;
/// The meter moves this often.
const METER: Duration = Duration::from_millis(50);

pub type Keys = Arc<dyn SecretStore + Send + Sync>;
/// One that is only read.
pub type OtherKeys = Arc<dyn KeyStore + Send + Sync>;

/// The name of the key for the owner's cloud model.
const CLOUD_KEY: &str = "cloud model";

/// Everything that the Engine hears about.
pub enum Input {
    /// The key to talk, and Escape while there is something to throw away.
    Press,
    Release,
    Escape,
    /// The key to talk was down for another key, such as 🌐+E.
    Combined,
    ShortcutTaken(bool),
    /// What macOS does with 🌐.
    GlobeUse(Option<GlobeUse>),
    /// From the window, the menu or the bar.
    Action(Action),

    /// From the recording of this dictation.
    Sound(Id, microphone::Event),
    /// All sound of this dictation has come.
    Stopped(Id),
    Speech(steno_speech::Event),
    SpeechReady,
    SpeechBroken(String),
    Live {
        id: Id,
        tokens: Vec<Token>,
    },
    LiveAfresh {
        id: Id,
        at: u64,
    },
    LiveEnded(Id),
    Heard {
        id: Id,
        piece: usize,
        text: Option<String>,
    },
    Cleaner(apple_model::State),
    Cleaned {
        ask: u64,
        answer: Result<String, steno_mac::Error>,
    },

    Place {
        id: Id,
        place: Result<Around, Why>,
    },
    Writing {
        id: Id,
    },
    Written {
        id: Id,
        result: Result<(), Why>,
    },
    /// The text around the cursor in the field that this dictation was written to. `None` when the cursor left it.
    Field {
        id: Id,
        text: Option<String>,
    },

    Permissions(Permissions),
    /// From the download with this number.
    Download {
        number: u64,
        package: Package,
        progress: Progress,
    },
    /// How many bytes the store takes, after something slow was done with it.
    Stored {
        bytes: u64,
        trouble: Option<Error>,
        /// It deleted what became too old.
        is_cleared: bool,
    },
    /// The Call that records now.
    Call(Option<calls::Now>),
    /// This Call is new, or something changed that Home shows of it.
    CallSaved(CallId),
    /// Calls as Home shows them. `None` for one that isn't there now.
    CallEntries(Vec<(CallId, Option<Entry>)>),
    CallNotStarted(Error),
    /// Whether Tab has to give its memory to a Call.
    CallNeedsMemory(bool),
    /// The owner quit, and the disk doesn't take the last of this Call.
    CallUnsaved(CallId),
    /// The Engine of Calls has finished.
    CallsLeft,
    Tab(tab::Update),
    /// How many texts StenoTab has that Steno never looked at.
    OldWritingFound(usize),
    /// What the owner wrote with StenoTab, and the number of the last of it, for the import with this number.
    OldWriting(u64, steno_store::Result<(i64, Vec<Written>)>),
    /// The open apps that a Call can hear changed.
    CallApps(Vec<CallApp>),
    /// With how many recordings it had to leave out, because they are damaged.
    Exported(steno_store::Result<usize>),
    Tick,
    /// `loses` when Steno may go without what it couldn't save of a Call.
    Quit {
        loses: bool,
    },
}

struct Leaves {
    by: Duration,
    /// What a Call couldn't save may go.
    loses: bool,
    is_late: bool,
}

pub enum Progress {
    Bytes(u64),
    Done,
    /// With the reason in the words of the system, for the log.
    Failed(NotThere, String),
}

pub struct Engine<W> {
    world: W,
    folders: Folders,
    keys: Keys,
    /// For the cloud model, from the password store.
    cloud_key: Secret,
    store: Option<Store>,
    state: State,
    /// The window doesn't have this state yet.
    is_changed: bool,
    talk: Talk,
    last_id: Id,
    /// The dictations that aren't done yet.
    rows: BTreeMap<Id, Row>,
    /// The sound of the dictations that aren't text yet.
    sounds: BTreeMap<Id, Sound>,
    /// The text that is watched for changes, and in which dictation it was.
    noticing: Option<(Id, Noticing)>,
    asking: Option<Pair>,
    /// The name of the app that got the last text.
    written_in: String,
    has_speech: bool,
    is_speech_loaded: bool,
    /// The one that Talk has in memory, or that is on its way there.
    loaded_speech: Option<PathBuf>,
    /// Dictations without text, from before a crash.
    unfinished: VecDeque<DictationId>,
    recovery: Option<Recovery>,
    /// Dictations whose text misses a part. The next start tries those again.
    /// Each has the number of words that were heard in the fullest of its texts so far.
    incomplete: BTreeMap<i64, usize>,
    /// Whether the Engine of Calls runs, and what it knows.
    has_calls: bool,
    call_settings: Option<calls::Settings>,
    /// What the Engine of Tab knows. `None` until that runs.
    tab_settings: Option<tab::Settings>,
    /// The number of the last question for the words that Tab learned. It also goes up when they may not show any more.
    word_list: u64,
    /// The number of the import from StenoTab that counts. It goes up when the owner deletes what Tab learned, which ends
    /// the one that runs: macOS can wait for minutes on their answer about the key.
    import: u64,
    /// The number of the last text in it, for StenoTab.
    last_old_writing: i64,
    /// What those know who answer agents. `None` until they are there.
    agent_settings: Option<agents::Settings>,
    /// The dictation that the microphone records now.
    recording: Option<Id>,
    /// Until when Steno may still finish what it does before it quits.
    /// The owner quit. Talk gets until then, and a Call too when the owner gave up what isn't saved of it.
    leaves: Option<Leaves>,
    clear_at: Duration,
    /// The number of the last download, or of the stop after it.
    downloads: u64,
    /// Those that come after the one that runs.
    to_download: VecDeque<Package>,
    /// Entries on Home that aren't in the store yet, and when to try again.
    unsaved: BTreeSet<u64>,
    /// Recordings whose end the disk can't take now. Nothing listens to them before it is there.
    late_sounds: Vec<(DictationId, Recorder)>,
    save_at: Duration,
}

struct Row {
    /// `None` when nothing can be kept.
    saved: Option<DictationId>,
    app: String,
    at: SystemTime,
    /// Whether a model cleans its text.
    cleans: bool,
}

/// The number of the last text of StenoTab that Steno looked at.
const OLD_WRITING: &str = "writing from StenoTab";
const INCOMPLETE: &str = "texts that miss a part";
/// The same from before it was counted how many words were heard: only the numbers of the dictations.
const INCOMPLETE_ONCE: &str = "incomplete dictations";
/// Entries on Home that the store doesn't know at all are numbered down from the last number.
const UNSAVED: u64 = u64::MAX / 2;

impl Row {
    /// Names it on Home.
    fn number(&self, id: Id) -> u64 {
        self.saved.map_or(u64::MAX - id, |saved| saved.0 as u64)
    }
}

/// The sound of one dictation.
struct Sound {
    recorder: Option<Recorder>,
    /// The recorder can't write now. It keeps the sound, and tries again with the next.
    is_failing: bool,
    /// Where the sound so far ends.
    end: u64,
    /// What the models hear, from the last cut on. Moments count without the long gaps.
    kept: Vec<f32>,
    kept_from: u64,
    /// Raises a microphone that a call app made too quiet, for the models only.
    loudness: Loudness,
    metered: Duration,
}

/// What this version has and does before the owner changed anything, on a Mac with this much memory in GB.
pub fn new_installation(memory: u64) -> State {
    let mut state = State { memory, modes: [(Mode::Talk, Now::NoModel)].into(), ..State::default() };
    saved::load(&mut state, None).expect("only a store can fail");
    state.chosen = models::pick(memory);
    state
}

impl<W: World> Engine<W> {
    pub fn new(world: W, folders: Folders, keys: Keys, memory: u64) -> Self {
        Self {
            world,
            folders,
            keys,
            cloud_key: Secret::default(),
            store: None,
            state: new_installation(memory),
            is_changed: true,
            talk: Talk::default(),
            last_id: 0,
            rows: BTreeMap::new(),
            sounds: BTreeMap::new(),
            noticing: None,
            asking: None,
            written_in: String::new(),
            has_speech: false,
            is_speech_loaded: false,
            loaded_speech: None,
            unfinished: VecDeque::new(),
            recovery: None,
            incomplete: BTreeMap::new(),
            has_calls: false,
            call_settings: None,
            tab_settings: None,
            import: 0,
            word_list: 0,
            last_old_writing: 0,
            agent_settings: None,
            recording: None,
            leaves: None,
            clear_at: Duration::ZERO,
            downloads: 0,
            to_download: VecDeque::new(),
            unsaved: BTreeSet::new(),
            late_sounds: Vec::new(),
            save_at: Duration::ZERO,
        }
    }

    /// Opens the store and gets everything ready.
    pub fn start(&mut self, now: Duration) {
        // A Call that goes on needs its models at once. Without the one for the Notes, its last pass would be over.
        self.look_for_speech();
        if let Err(error) = self.open_store() {
            self.store_failed(&error);
        }
        if self.state.chosen.is_empty() {
            self.state.chosen = models::pick(self.state.memory);
        }
        self.world.wake_cleaner();
        // Talk can't do without the first one. The second one is small, and without it everybody in an app is the same person.
        self.get_for(Job::TalkSpeech);
        self.get_for(Job::CallVoices);
        self.turn_talk(now);
        self.settle(now);
    }

    pub fn wake_at(&self) -> Option<Duration> {
        let noticing = self.noticing.as_ref().map(|(_, noticing)| noticing.wake_at());
        let clear = self.store.is_some().then_some(self.clear_at);
        let save = (self.store.is_some() && self.is_late()).then_some(self.save_at);
        let leaves = self.leaves.as_ref().filter(|leaves| !leaves.is_late).map(|leaves| leaves.by);
        [self.talk.wake_at(), noticing, clear, save, leaves].into_iter().flatten().min()
    }

    pub fn hear(&mut self, input: Input, now: Duration) {
        match input {
            Input::Speech(event) => {
                for input in self.world.speech(event) {
                    self.hear(input, now);
                }
            }
            Input::Press => {
                if self.leaves.is_none() {
                    self.press(now);
                }
                self.world.key_is_known();
            }
            Input::Release => self.tell(Event::Released, now),
            Input::Escape => self.tell(Event::Escaped, now),
            Input::Combined => self.tell(Event::Combined, now),
            Input::GlobeUse(does) => {
                self.state.globe_use = does;
                self.is_changed = true;
            }
            Input::ShortcutTaken(is_taken) => {
                self.state.is_shortcut_taken = is_taken;
                self.is_changed = true;
            }
            Input::Action(action) => self.act(action, now),
            Input::Sound(id, event) => self.hear_sound(id, event, now),
            Input::Stopped(id) => {
                self.recording.take_if(|recording| *recording == id);
                // The owner waits for the text now, and a busy disk can take half a second.
                self.tell(Event::Stopped { id }, now);
                self.flush_sound(id);
            }
            Input::SpeechReady => {
                self.is_speech_loaded = true;
                self.is_changed = true;
            }
            Input::SpeechBroken(reason) => {
                self.folders.log.write(&format!("the speech model doesn't work: {reason}"));
                self.tell(Event::Trouble(Notice::SpeechBroken), now);
            }
            Input::Live { id, tokens } => self.tell(Event::Live { id, tokens }, now),
            Input::LiveAfresh { id, at } => self.tell(Event::LiveAfresh { id, at }, now),
            Input::LiveEnded(id) => self.tell(Event::LiveEnded { id }, now),
            Input::Heard { id, piece, text } => {
                if text.is_none() {
                    self.folders.log.write("a piece of sound didn't become text");
                }
                if !self.recovery_heard(id, text.as_deref()) {
                    self.tell(Event::Heard { id, piece, text }, now);
                }
            }
            Input::Cleaner(state) => {
                let trouble = match state {
                    apple_model::State::Ready => None,
                    apple_model::State::NotOnThisMac => Some(ModelTrouble::NotOnThisMac),
                    apple_model::State::TurnedOff => Some(ModelTrouble::TurnedOff),
                    apple_model::State::Downloading => Some(ModelTrouble::Downloading),
                };
                self.is_changed |= std::mem::replace(&mut self.state.model_trouble, trouble) != trouble;
            }
            Input::Cleaned { ask, answer } => {
                self.world.stop_cleaning(ask);
                if let Err(error) = &answer
                    && *error != steno_mac::Error::Stopped
                {
                    self.folders.log.write(&format!("a text stays as it was heard: {error}"));
                }
                if !self.recovery_cleaned(ask, answer.as_deref().ok()) {
                    self.tell(Event::Cleaned { ask, answer: answer.ok() }, now);
                }
            }
            Input::Place { id, place } => self.tell(Event::Place { id, place }, now),
            Input::Writing { id } => self.tell(Event::Writing { id }, now),
            Input::Written { id, result } => {
                if let Err(why) = result {
                    self.folders.log.write(&format!("a text wasn't written: {why:?}"));
                }
                self.tell(Event::Written { id, result }, now);
            }
            Input::Field { id, text } => self.hear_field(id, text, now),
            Input::Permissions(permissions) => {
                let mut granted = BTreeSet::new();
                if permissions.microphone == Microphone::Allowed {
                    granted.insert(Permission::Microphone);
                }
                if matches!(permissions.app_sound, AppSound::Allowed | AppSound::Unknown) {
                    granted.insert(Permission::AppSound);
                }
                if permissions.screen {
                    granted.insert(Permission::Screen);
                }
                if permissions.control != Control::Nowhere {
                    granted.insert(Permission::Apps);
                }
                if permissions.is_quiet {
                    granted.insert(Permission::QuietMac);
                }
                self.state.granted = granted;
                self.is_changed = true;
            }
            // Only the last one counts, because one that was stopped still has something to say.
            Input::Download { number, package, progress } if number == self.downloads => {
                self.downloaded(package, progress, now);
            }
            Input::Download { .. } => {}
            Input::Stored { bytes, trouble, is_cleared } => {
                if is_cleared {
                    self.world.tell_tabs(tab::Input::Cleared);
                }
                self.state.stored_bytes = bytes;
                self.is_changed = true;
                match trouble {
                    None => {}
                    Some(error @ (Error::StillInLog | Error::InUse | Error::CallIsRunning)) => {
                        self.folders.log.write(&format!("clearing goes on later: {error}"));
                        self.clear_at = now + AGAIN;
                    }
                    Some(error) => self.store_failed(&error),
                }
            }
            Input::Call(call) => {
                self.world.guard(call.is_some());
                self.state.call = call;
                self.is_changed = true;
            }
            Input::CallSaved(call) => self.load_calls(Some(call)),
            Input::CallEntries(entries) => self.show_calls(entries),
            // The bar shows it, because the owner can be anywhere.
            Input::CallNotStarted(error) => self.tell(self.recording_failed(&error), now),
            Input::CallNeedsMemory(needs) => self.world.tell_tabs(tab::Input::CallNeedsMemory(needs)),
            Input::Tab(update) => self.hear_tab(update),
            Input::OldWritingFound(count) => {
                self.state.old_writing = (count > 0).then_some(OldWriting::Waits(count));
                self.is_changed = true;
            }
            // The owner deleted what Tab learned meanwhile, so nothing may come back.
            Input::OldWriting(import, _) if import != self.import => {}
            Input::OldWriting(import, Ok((last, mut texts))) => {
                // The owner can have shortened how long writing is kept while macOS waited for their answer.
                let since = self.keeps_writing_since();
                texts.retain(|text| text.at >= since);
                self.last_old_writing = last;
                self.world.tell_tabs(tab::Input::BringOver(texts, import));
            }
            Input::OldWriting(_, Err(error)) => {
                self.folders.log.write(&format!("nothing came over from StenoTab: {error}"));
                let is_key = matches!(error, Error::KeyLocked(_) | Error::KeyMissing | Error::KeyWrong);
                self.state.old_writing = Some(if is_key { OldWriting::NoKey } else { OldWriting::Failed });
                self.is_changed = true;
            }
            Input::CallUnsaved(call) => self.world.show(Update::Unsaved(call)),
            Input::CallsLeft => self.has_calls = false,
            Input::CallApps(apps) => {
                self.state.call_apps = apps;
                self.is_changed = true;
            }
            Input::Exported(result) => {
                self.state.export = Some(result.as_ref().map_or(Export::Failed, |left_out| Export::Done(*left_out)));
                self.is_changed = true;
                if let Err(error) = result {
                    self.folders.log.write(&format!("the export failed: {error}"));
                }
            }
            Input::Tick => self.tell(Event::Tick, now),
            Input::Quit { loses } => {
                self.leaves = Some(Leaves { by: now + LEAVING, loses, is_late: false });
                if self.recording.is_some() {
                    self.world.stop_recording();
                }
                self.world.tell_tabs(tab::Input::Quit);
                if self.has_calls {
                    self.world.tell_calls(calls::Input::Quit { loses });
                }
            }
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
                Err(RecvTimeoutError::Disconnected) => return self.quit(),
                Ok(input) => self.hear(input, began.elapsed()),
                Err(RecvTimeoutError::Timeout) => self.hear(Input::Tick, began.elapsed()),
            }
            if self.has_left(began.elapsed()) {
                return self.quit();
            }
        }
    }

    /// Whether the last sound has come and the last text is written, or that takes too long. Calls take as long as they
    /// need, because only the disk or the owner can say that the end of one may go.
    fn has_left(&self, now: Duration) -> bool {
        let Some(Leaves { by, loses, .. }) = self.leaves else { return false };
        let (is_late, is_talking) = (by <= now, self.recording.is_some() || self.talk.is_finishing());
        (is_late || !is_talking) && (is_late && loses || !self.has_calls)
    }

    /// Finishes what may not wait until the next start.
    pub fn quit(mut self) {
        for id in self.sounds.keys().copied().collect::<Vec<_>>() {
            self.flush_sound(id);
        }
        self.world.guard(false);
        self.save_what_is_late();
        // Undo is over, and nothing remembers a Call that should go.
        if let Some(store) = &mut self.store {
            let calls = deleted_calls(&self.state);
            let failed = calls.into_iter().filter_map(|call| store.delete_call(call).err()).last();
            failed.into_iter().for_each(|error| self.folders.log.write(&format!("a Call isn't deleted: {error}")));
        }
        self.world.show(Update::Left);
    }

    /// Does what became possible, and shows what changed.
    fn settle(&mut self, now: Duration) {
        self.leaves.iter_mut().for_each(|leaves| leaves.is_late = leaves.by <= now);
        if let Some((_, noticing)) = &mut self.noticing {
            let (found, is_over) = (noticing.look(now), noticing.is_over(now));
            if is_over {
                self.stop_noticing();
            }
            self.notice(found, now);
        }
        if self.store.is_some() && self.clear_at <= now {
            self.clear_at = now + DAY;
            self.change_store(true, |store| store.clear(SystemTime::now()));
        }
        if self.is_late() && self.save_at <= now {
            self.save_at = now + AGAIN;
            self.save_what_is_late();
        }
        self.recover(now);
        // The owner chose another one.
        if self.loaded_speech.as_ref().is_some_and(|loaded| *loaded != self.speech_model(Job::TalkSpeech)) {
            self.load_speech();
        }
        let mode = match () {
            () if !self.has_speech => Now::NoModel,
            () if !self.is_speech_loaded => Now::Loading,
            () if self.talk.is_busy() => Now::Busy,
            () => Now::Ready,
        };
        self.is_changed |= self.state.modes.insert(Mode::Talk, mode) != Some(mode);
        let mode = if self.state.ready(Job::CallLive).is_some() { Now::Ready } else { Now::NoModel };
        self.is_changed |= self.state.modes.insert(Mode::Call, mode) != Some(mode);
        self.tell_settings();
        self.tell_tab_settings();
        self.tell_agent_settings();
        if std::mem::take(&mut self.is_changed) {
            self.world.show(Update::State(Box::new(self.state.clone())));
        }
    }

    fn is_on(&self) -> bool {
        self.state.is_on(Switch::Mode(Mode::Talk))
    }

    fn turn_talk(&mut self, now: Duration) {
        let is_on = self.is_on();
        self.show_talk_key();
        if !is_on {
            self.tell(Event::TurnedOff, now);
        } else if self.has_speech {
            self.tell(Event::TurnedOn, now);
        }
    }

    fn show_talk_key(&mut self) {
        let key = self.is_on().then_some(self.state.talk_key);
        self.world.show(Update::TalkKey(key));
    }

    fn press(&mut self, now: Duration) {
        if !self.has_speech {
            return self.tell(Event::Trouble(Notice::ModelNotThere), now);
        }
        if self.store.is_none() || self.state.trouble == Some(Trouble::OpenTwice) {
            self.state.trouble = self.open_store().err().map(|error| trouble(&error));
        }
        self.stop_noticing();
        let app = self.world.front_app();
        let cleans = self.state.is_on(Switch::CleanUp)
            && app
                .as_ref()
                .is_none_or(|app| self.state.app_does(self.state.app(&app.id).unwrap_or(app), AppSwitch::CleanUp));
        if cleans {
            self.world.wake_cleaner();
        }
        if !self.talk.is_busy() {
            // The ones whose text the owner copies from the bar or from Home.
            self.rows.clear();
        }
        let id = self.last_id + 1;
        let press = Press { id, lists: saved::word_lists(&self.state), cleans };
        if self.talk.starts_new() {
            self.last_id = id;
            let id_of_app = app.as_ref().map(|app| app.id.clone()).unwrap_or_default();
            self.rows.insert(id, Row { saved: None, app: id_of_app, at: SystemTime::now(), cleans });
        }
        self.tell(Event::Pressed(press), now);
        if let Some(app) = app.filter(|app| self.state.app(&app.id).is_none()) {
            self.add_app(app);
        }
    }

    fn add_app(&mut self, app: AppRule) {
        self.state.apps.push(app);
        self.state.apps.sort_by_key(|app| app.name.to_lowercase());
        self.save();
    }

    fn tell(&mut self, event: Event, now: Duration) {
        let mut events = VecDeque::from([event]);
        while let Some(event) = events.pop_front() {
            // What goes wrong on the way comes after the rest, so that the rules see everything in order.
            for action in self.talk.hear(event, now) {
                events.extend(self.perform(action, now));
            }
        }
    }

    /// Gives what went wrong at once.
    fn perform(&mut self, action: talk::Action, now: Duration) -> Option<Event<'static>> {
        use talk::Action::*;
        match action {
            Load => self.load_speech(),
            Unload => {
                self.loaded_speech = None;
                self.world.unload_speech();
            }
            Record { id } => return self.record(id, now),
            StopRecording => self.world.stop_recording(),
            Listen { id, from } => self.world.listen(id, &self.speech_model(Job::TalkSpeech), from),
            FinishLive { id } => self.world.finish_live(id),
            StopLive { id } => self.world.stop_live(id),
            Transcribe { id, piece, from, until } => self.transcribe(id, piece, from, until),
            Clean { ask, piece } => {
                let language = self.world.language(&piece);
                if let Some(draft) = self.talk.draft(ask) {
                    self.world.clean(ask, draft.prompt(language.as_deref()));
                }
            }
            StopCleaning { ask } => self.world.stop_cleaning(ask),
            FindPlace { id } => self.world.find_place(id),
            Save { id, raw, cleaned, is_whole } => {
                let saved = self.rows.get(&id).and_then(|row| row.saved).filter(|_| !is_whole);
                saved.into_iter().for_each(|saved| self.set_incomplete(saved, Some(count_words(&raw))));
                return self.keep(id, raw, cleaned, now);
            }
            Keep { id } => {
                self.end_sound(id, now);
                let saved = self.rows.remove(&id).and_then(|row| row.saved);
                self.unfinished.extend(saved);
            }
            Write { id, text } => self.world.write(id, text),
            StopWriting { id } => return self.world.stop_writing(id).then_some(Event::NotWritten { id }),
            Landed { id, text } => self.landed(id, text, now),
            Delete { id } => {
                self.sounds.remove(&id);
                if let Some(row) = self.rows.remove(&id) {
                    let number = row.number(id);
                    // It is on Home already when Escape came right before the text went out.
                    Arc::make_mut(&mut self.state.history).retain(|entry| entry.id != number);
                    self.unsaved.remove(&number);
                    self.is_changed = true;
                    let saved = row.saved.into_iter().collect::<Vec<_>>();
                    self.discard(&saved, true);
                    self.delete(saved);
                }
            }
            Escape(is_on) => self.world.show(Update::Escape(is_on)),
            Show(bar) => {
                if !matches!(bar, Some(talk::Bar::Ask { .. })) {
                    self.asking = None;
                }
                self.world.show(Update::Bar(bar, self.written_in.clone()));
            }
        }
        None
    }

    /// The microphone goes first, because the first word is on its way. The rest takes some hundredths of a second.
    fn record(&mut self, id: Id, now: Duration) -> Option<Event<'static>> {
        if let Err(error) = self.world.record(id) {
            self.folders.log.write(&format!("no recording: {error}"));
            let notice = match error {
                steno_mac::Error::NoMicrophonePermission => Notice::NoMicrophonePermission,
                _ => Notice::NoMicrophone,
            };
            return Some(Event::NoSound(notice));
        }
        let (recorder, trouble) = match self.start_recording(id) {
            Ok(recorder) => (Some(recorder), None),
            Err(error) => (None, Some(self.recording_failed(&error))),
        };
        let sound = Sound {
            recorder,
            is_failing: false,
            end: 0,
            kept: Vec::new(),
            kept_from: 0,
            loudness: Loudness::default(),
            metered: now,
        };
        self.sounds.insert(id, sound);
        self.recording = Some(id);
        trouble
    }

    fn start_recording(&mut self, id: Id) -> steno_store::Result<Recorder> {
        let (Some(store), Some(row)) = (&self.store, self.rows.get_mut(&id)) else {
            return Err(Error::NotFound);
        };
        let saved = store.start_dictation(&row.app, row.at)?;
        row.saved = Some(saved);
        store.record(Audio::Dictation(saved))
    }

    fn recording_failed(&self, error: &Error) -> Event<'static> {
        self.folders.log.write(&format!("the sound isn't kept: {error}"));
        Event::Trouble(if matches!(error, Error::DiskFull) { Notice::DiskFull } else { Notice::NothingKept })
    }

    /// Sound only goes to the dictation that it was recorded for. The last of a cancelled one can come after the next began.
    fn hear_sound(&mut self, id: Id, event: microphone::Event, now: Duration) {
        let Some(sound) = self.sounds.get_mut(&id) else { return };
        let chunk = match event {
            microphone::Event::Audio(chunk) => chunk,
            microphone::Event::Device(name) => return self.tell(Event::Deaf(name.is_none()), now),
        };
        if self.rows.get(&id).is_some_and(|row| row.cleans) {
            self.world.wake_cleaner();
        }
        // The disk comes before the models.
        let failed = sound.keep(&chunk);
        let chunk = sound.loudness.raise(&chunk);
        let gap = chunk.at.saturating_sub(sound.end).min(GAP) as usize;
        let mut samples = vec![0.; gap];
        samples.extend(&chunk.samples);
        sound.end = chunk.end();
        sound.kept.extend(&samples);
        let level = (now >= sound.metered + METER).then(|| {
            sound.metered = now;
            loudness(chunk.level())
        });
        if let Some(level) = level {
            self.world.show(Update::Level(level));
        }
        self.world.hear(id, &samples);
        self.tell(Event::Sound { id, samples: &samples }, now);
        if let Some(error) = failed {
            self.tell(self.recording_failed(&error), now);
        }
    }

    fn transcribe(&mut self, id: Id, piece: usize, from: u64, until: u64) {
        let model = self.speech_model(Job::TalkSpeech);
        let Some(sound) = self.sounds.get_mut(&id) else { return };
        let place = |moment: u64| (moment.saturating_sub(sound.kept_from) as usize).min(sound.kept.len());
        let (start, end) = (place(from), place(until));
        let terms = saved::terms(&self.state);
        self.world.transcribe(id, piece, &model, terms, &sound.kept[start..end]);
        sound.kept.drain(..end);
        sound.kept_from = until;
    }

    /// Everything that was recorded goes to the disk, so that the next start has it if this one makes no text.
    fn flush_sound(&mut self, id: Id) {
        let recorder = self.sounds.get_mut(&id).and_then(|sound| sound.recorder.as_mut());
        if let Some(Err(error)) = recorder.map(Recorder::finish) {
            self.folders.log.write(&format!("the end of the sound isn't kept: {error}"));
        }
    }

    /// What the disk can't take now stays in memory, and is tried again.
    fn end_sound(&mut self, id: Id, now: Duration) {
        self.flush_sound(id);
        let recorder = self.sounds.remove(&id).and_then(|sound| sound.recorder);
        let saved = self.rows.get(&id).and_then(|row| row.saved);
        if let Some((saved, mut recorder)) = saved.zip(recorder)
            && recorder.finish().is_err()
        {
            self.late_sounds.push((saved, recorder));
            self.save_at = now + AGAIN;
        }
    }

    fn keep(&mut self, id: Id, raw: String, cleaned: String, now: Duration) -> Option<Event<'static>> {
        self.end_sound(id, now);
        let row = self.rows.get(&id)?;
        let saved = match (&self.store, row.saved) {
            (Some(store), Some(saved)) => store.save_dictation(saved, &raw, &cleaned),
            _ => Err(Error::NotFound),
        };
        let trouble = saved.err().map(|error| self.recording_failed(&error));
        if trouble.is_some() {
            self.unsaved.insert(row.number(id));
            self.save_at = now + AGAIN;
        }
        self.add_entry(entry((row.number(id), row.at, row.app.clone()), raw, cleaned, false));
        self.look_at_size();
        trouble
    }

    fn add_entry(&mut self, entry: Entry) {
        let history = Arc::make_mut(&mut self.state.history);
        let place = history.partition_point(|other| other.at > entry.at);
        history.insert(place, entry);
        self.is_changed = true;
    }

    fn landed(&mut self, id: Id, text: String, now: Duration) {
        if let Some(row) = self.rows.remove(&id) {
            self.written_in = self.state.app(&row.app).map(|app| app.name.clone()).unwrap_or_default();
            if let (Some(store), Some(saved)) = (&self.store, row.saved)
                && let Err(error) = store.mark_inserted(saved)
            {
                self.folders.log.write(&format!("Home doesn't know that a text was inserted: {error}"));
            }
            let history = Arc::make_mut(&mut self.state.history);
            if let Some(entry) = history.iter_mut().find(|entry| entry.id == row.number(id))
                && let Kind::Dictated { inserted, .. } = &mut entry.kind
            {
                *inserted = true;
            }
        }
        self.is_changed = true;
        self.noticing = Some((id, Noticing::new(text, now)));
        self.world.watch_field(id);
    }

    /// A look at the field can take a while, so it says for which text it was.
    fn hear_field(&mut self, id: Id, field: Option<String>, now: Duration) {
        let Some((_, noticing)) = self.noticing.as_mut().filter(|(watched, _)| *watched == id) else { return };
        match field {
            Some(text) => noticing.hear(text, now),
            None => noticing.leave(now),
        }
    }

    fn stop_noticing(&mut self) {
        if self.noticing.take().is_some() {
            self.world.stop_watching();
        }
    }

    fn notice(&mut self, found: Vec<Pair>, now: Duration) {
        let known = saved::word_lists(&self.state).corrections;
        for pair in found.into_iter().filter(|pair| !known.contains(pair)) {
            let Some(store) = &self.store else { return };
            match noticing::count(store, &pair) {
                Ok(true) => {
                    self.asking = Some(pair.clone());
                    self.tell(Event::Noticed { from: pair.from, to: pair.to }, now);
                    return;
                }
                Ok(false) => {}
                Err(error) => self.folders.log.write(&format!("a change isn't remembered: {error}")),
            }
        }
    }

    /// Does what the owner asked for in the window, the menu or the bar.
    fn act(&mut self, action: Action, now: Duration) {
        let action = match action {
            Action::Call(wish) => {
                // The owner can install it while Steno runs.
                if let calls::Wish::Start(_) | calls::Wish::Open(_) | calls::Wish::OpenAt(..) = wish {
                    let has_t3_code = self.world.has_t3_code();
                    self.is_changed |= std::mem::replace(&mut self.state.has_t3_code, has_t3_code) != has_t3_code;
                }
                return self.world.tell_calls(calls::Input::Wish(wish));
            }
            action => action,
        };
        self.is_changed = true;
        if matches!(action, Action::DeleteEntry(_) | Action::DeleteApp(_) | Action::Forget) {
            let deleted = self.deleted();
            self.delete(deleted);
            self.delete_calls(deleted_calls(&self.state));
        }
        match &action {
            Action::Correct(yes) => {
                if let Some(pair) = self.asking.take() {
                    if *yes {
                        self.state.apply(Action::SavePair(Pairs::Corrections, None, pair.from, pair.to));
                    } else if let Some(store) = &self.store {
                        let _ = noticing::refuse(store, &pair);
                    }
                }
                self.tell(Event::Closed, now);
            }
            Action::CloseBar => self.tell(Event::Closed, now),
            Action::InsertDictation => self.tell(Event::Ended, now),
            Action::ThrowDictationAway => self.tell(Event::Escaped, now),
            Action::TryAgain => match self.open_store() {
                Ok(()) => self.state.trouble = None,
                Err(error) => self.store_failed(&error),
            },
            Action::Allow(permission) => {
                self.state.needs_new_start |= *permission == Permission::Screen;
                self.world.ask_for(*permission);
            }
            Action::Export(file, password) => {
                let (file, password) = (file.clone(), password.clone());
                self.state.export = Some(Export::Running);
                let (folder, keys) = (self.folders.store.clone(), self.keys.clone());
                self.world.later(Box::new(move || {
                    let store = Store::open(&folder, &*keys);
                    let left_out = store.and_then(|store| store.export(&file, &password));
                    Some(Input::Exported(left_out.map(|left_out| left_out.len())))
                }));
            }
            Action::DeleteEverything => {
                if !self.delete_everything() {
                    // Home shows what is still there.
                    return;
                }
            }
            Action::StopDownload(package) => {
                if self.to_download.front() == Some(package) {
                    self.downloads += 1;
                    self.world.stop_download();
                }
            }
            // Nothing else can be done without it.
            Action::Set(Switch::Mode(Mode::Tab), true) => self.get_for(Job::Tab),
            Action::DeleteModel(package) if self.state.can_delete(*package) => {
                if let Err(error) = std::fs::remove_file(package.path(&self.folders.models)) {
                    self.folders.log.write(&format!("a model isn't deleted: {error}"));
                    return;
                }
            }
            Action::ForgetWriting => {
                self.world.tell_tabs(tab::Input::Forget);
                // Something that reads the store now can keep the deleted text in its log. This empties that.
                self.clear_at = now + AGAIN;
                self.offer_old_writing_again();
            }
            Action::ShowLearned(true) => self.ask_for_words(),
            Action::ShowLearned(false) => self.word_list += 1,
            Action::BringOver if self.state.old_writing != Some(OldWriting::Running) => {
                self.state.old_writing = Some(OldWriting::Running);
                self.world.read_stenotab(self.import, self.keeps_writing_since());
            }
            Action::Set(Switch::LaunchAtLogin, is_on) => self.world.launch_at_login(*is_on),
            Action::SetCloud(cloud) => {
                let key = cloud.as_ref().map(|(_, key)| key.clone());
                let kept = match &key {
                    Some(key) => self.keys.write(CLOUD_KEY, key.0.as_bytes()),
                    None => self.keys.delete(CLOUD_KEY),
                };
                if let Err(error) = kept {
                    self.folders.log.write(&format!("the password store refused a change of a key: {error}"));
                    self.state.is_key_refused = true;
                    if key.is_none() {
                        // It stays in Settings, so the owner can try again, but nothing uses it any more.
                        self.cloud_key = Secret::default();
                        self.state.leave_cloud();
                        self.save();
                    }
                    return;
                }
                self.cloud_key = key.unwrap_or_default();
            }
            _ => {}
        }
        let is_talk = matches!(action, Action::Set(Switch::Mode(Mode::Talk), _));
        let is_key = matches!(action, Action::SetTalkKey(_));
        let to_download = if let Action::Download(package) = &action { Some(*package) } else { None };
        let is_keep = matches!(action, Action::Keep(..));
        let is_deleting = matches!(action, Action::DeleteEntry(_) | Action::DeleteApp(_));
        let is_undo = matches!(action, Action::Undo);
        let deleted = self.deleted();
        let to_stop = if let Action::StopDownload(package) = &action { Some(*package) } else { None };
        self.state.apply(action);
        if let Some(package) = to_stop {
            self.after_download(package);
        }
        if is_deleting {
            let deleted = self.deleted();
            self.discard(&deleted, true);
        } else if is_undo {
            self.discard(&deleted, false);
        }
        self.save();
        if is_talk {
            self.turn_talk(now);
        }
        if is_key {
            self.show_talk_key();
        }
        // A model that is chosen comes by itself.
        for package in to_download.into_iter().chain(self.state.next.values().copied()).collect::<Vec<_>>() {
            self.download(package);
        }
        if is_keep {
            self.clear_at = now;
        }
    }

    fn save(&mut self) {
        let Some(store) = &self.store else { return };
        if let Err(error) = saved::save(&self.state, store) {
            self.store_failed(&error);
        }
    }

    fn open_store(&mut self) -> steno_store::Result<()> {
        let store = Store::open(&self.folders.store, &*self.keys)?;
        self.save_late(&store)?;
        saved::load(&mut self.state, Some(&store))?;
        if self.state.cloud.is_some() {
            let key = self.keys.read(CLOUD_KEY).ok().and_then(|key| String::from_utf8(key).ok());
            // Without its key it is there, and says that the key isn't accepted.
            self.cloud_key = key.map(Secret).unwrap_or_default();
        }
        let dictations = store.dictations(MOST)?;
        self.incomplete = store.setting(INCOMPLETE)?.unwrap_or_default();
        self.take_over(&store, &dictations)?;
        // Another copy of Steno that runs has dictations of its own, and they only look as if a crash cut them off.
        let for_calls = match store.share() {
            Ok(shared) => Some(shared),
            Err(Error::InUse) => None,
            Err(error) => return Err(error),
        };
        let is_alone = for_calls.is_some();
        // Only one Steno learns, and the keys of the two would get in each other's way.
        let for_tab = is_alone.then(|| store.share()).transpose()?;
        let for_agents = is_alone.then(|| store.share()).transpose()?;
        let running: Vec<_> = self.rows.values().filter_map(|row| row.saved).collect();
        let is_unfinished = |dictation: &&Dictation| {
            let is_open = dictation.raw.is_empty() || self.incomplete.contains_key(&dictation.id.0);
            is_alone && is_open && dictation.memo.is_none() && !running.contains(&dictation.id)
        };
        self.unfinished = dictations.iter().filter(is_unfinished).map(|dictation| dictation.id).collect();
        // What was discarded right before the last time that Steno stopped.
        let discarded = if is_alone { store.discarded()? } else { Vec::new() };
        let known = dictations.into_iter().filter(|dictation| !dictation.raw.is_empty());
        self.state.history = Arc::new(known.map(entry_of).collect());
        (self.store, self.is_changed) = (Some(store), true);
        if let Some(store) = for_calls.filter(|_| !self.has_calls) {
            let settings = self.settings_for_calls();
            self.call_settings = Some(settings.clone());
            self.world.start_calls(store, settings);
            self.has_calls = true;
        }
        if self.tab_settings.is_none()
            && let Some(store) = for_tab
        {
            let settings = tab::Settings::of(&self.state, &self.folders.models);
            self.tab_settings = Some(settings.clone());
            self.world.start_tabs(store, settings);
            self.look_for_old_writing();
        }
        if self.agent_settings.is_none()
            && let Some(store) = for_agents
        {
            let settings = self.settings_for_agents();
            self.agent_settings = Some(settings.clone());
            self.world.start_agents(store, settings);
        }
        self.load_calls(None);
        self.delete(discarded);
        self.look_at_size();
        if is_alone { Ok(()) } else { Err(Error::InUse) }
    }

    /// Whatever is older would go again at once.
    fn keeps_writing_since(&self) -> SystemTime {
        let days = self.state.keep.get(&Kept::Writing).copied().filter(|days| *days > 0);
        let since = days.and_then(|days| SystemTime::now().checked_sub(DAY * u32::from(days)));
        since.unwrap_or(SystemTime::UNIX_EPOCH)
    }

    /// Offers what StenoTab wrote since the last time that something came over.
    fn look_for_old_writing(&mut self) {
        let after = self.store.as_ref().and_then(|store| store.setting(OLD_WRITING).ok()?).unwrap_or_default();
        self.world.look_for_stenotab(self.keeps_writing_since(), after);
    }

    /// Tab starts afresh, so the owner can also bring everything over once more. An import that runs ends here. Tab gets to
    /// the deletion after the texts that it was given already, so those go too.
    fn offer_old_writing_again(&mut self) {
        if let Some(store) = &self.store {
            let _ = store.set_setting(OLD_WRITING, &0);
        }
        self.import += 1;
        self.word_list += 1;
        self.state.old_writing = None;
        self.look_for_old_writing();
    }

    /// Remembers what an earlier version knew of texts that miss a part.
    fn take_over(&mut self, store: &Store, dictations: &[Dictation]) -> steno_store::Result<()> {
        let once: BTreeSet<i64> = store.setting(INCOMPLETE_ONCE)?.unwrap_or_default();
        if once.is_empty() {
            return Ok(());
        }
        for dictation in dictations.iter().filter(|dictation| once.contains(&dictation.id.0)) {
            self.incomplete.entry(dictation.id.0).or_insert(count_words(&dictation.raw));
        }
        store.set_setting(INCOMPLETE, &self.incomplete)?;
        store.set_setting(INCOMPLETE_ONCE, &BTreeSet::<i64>::new())
    }

    /// Puts this Call on Home as it is now, or all of them.
    fn load_calls(&mut self, call: Option<CallId>) {
        let (folder, keys) = (self.folders.store.clone(), self.keys.clone());
        self.world.later(Box::new(move || {
            let store = Store::open(&folder, &*keys).ok()?;
            let calls = match call {
                Some(call) => vec![call],
                None => store.calls().ok()?.into_iter().map(|call| call.id).collect(),
            };
            let entry = |call| (call, calls::entry(&store, call).ok().flatten());
            Some(Input::CallEntries(calls.into_iter().map(entry).collect()))
        }));
    }

    fn show_calls(&mut self, entries: Vec<(CallId, Option<Entry>)>) {
        let deleted = deleted_calls(&self.state);
        for (call, entry) in entries {
            Arc::make_mut(&mut self.state.history).retain(|there| there.id != CALL + call.0 as u64);
            if let Some(entry) = entry.filter(|_| !deleted.contains(&call)) {
                self.add_entry(entry);
            }
        }
        self.is_changed = true;
    }

    fn settings_for_calls(&self) -> calls::Settings {
        let state = &self.state;
        let notes = state.ready(Job::CallNotes);
        let notes = notes.map(|package| TextModel::Local(package.path(&self.folders.models)));
        // A Call that runs stays with the model that it began with.
        let begun = self.call_settings.as_ref().filter(|_| state.in_call());
        let speech = begun.map_or_else(|| self.speech_model(Job::CallLive), |settings| settings.speech.clone());
        let begun = begun.and_then(|settings| settings.notes.clone());
        let notes = begun.filter(|model| matches!(model, TextModel::Local(_))).or(notes);
        let cloud = || Some(TextModel::Cloud(state.cloud.clone()?, self.cloud_key.clone()));
        // Only the owner sends the Notes there. Without it, they are made here again.
        let notes = if state.has_cloud_notes { cloud() } else { notes };
        let kinds = [
            (Detail::Passwords, &[Hidden::Password, Hidden::Key][..]),
            (Detail::Bank, &[Hidden::Bank]),
            (Detail::Cards, &[Hidden::Card]),
            (Detail::Identity, &[Hidden::Id]),
            (Detail::Names, &[Hidden::Name]),
            (Detail::Dates, &[Hidden::Date]),
            (Detail::Addresses, &[Hidden::Address]),
            (Detail::Phones, &[Hidden::Phone]),
            (Detail::Emails, &[Hidden::Email]),
        ];
        let hides = kinds.iter().filter(|(detail, _)| state.is_on(Switch::Hide(*detail)));
        calls::Settings {
            memory: state.memory,
            lists: saved::word_lists(state),
            cleans: state.model_trouble.is_none(),
            reminds: state.is_on(Switch::RemindInCall),
            speech,
            notes,
            servers: calls::mac::servers(&state.server),
            drafts: state.drafts.and_then(|service| match service {
                Service::ClaudeCode => Some(TextModel::ClaudeCode),
                Service::Codex => Some(TextModel::Codex),
                Service::Cloud => cloud(),
            }),
            hides: hides.flat_map(|(_, kinds)| kinds.iter().copied()).collect(),
            countries: self.world.countries(),
            folder: state.call_folder.clone(),
        }
    }

    /// The rules on private details are those for the models of a Call.
    fn settings_for_agents(&self) -> agents::Settings {
        let calls = self.call_settings.clone().unwrap_or_default();
        agents::Settings {
            key: self.state.agent_key.clone().filter(|_| self.state.is_on(Switch::Agents)),
            hides: calls.hides,
            countries: calls.countries,
            gone: deleted_calls(&self.state),
        }
    }

    fn tell_agent_settings(&mut self) {
        if self.agent_settings.is_none() {
            return;
        }
        let settings = self.settings_for_agents();
        if self.agent_settings.as_ref() != Some(&settings) {
            self.agent_settings = Some(settings.clone());
            self.world.tell_agents(settings);
        }
    }

    fn ask_for_words(&mut self) {
        self.word_list += 1;
        self.world.tell_tabs(tab::Input::ShowWords(self.word_list));
    }

    /// Tab hears about the settings only when one of its own changed.
    fn tell_tab_settings(&mut self) {
        if self.tab_settings.is_none() {
            return;
        }
        let settings = tab::Settings::of(&self.state, &self.folders.models);
        if self.tab_settings.as_ref() != Some(&settings) {
            let old = self.tab_settings.replace(settings.clone());
            // An app that is turned off takes its words out of sight too.
            let of_words = |settings: &tab::Settings| (settings.removed_words.clone(), settings.rules.clone());
            let has_words = old.is_none_or(|old| of_words(&old) != of_words(&settings));
            self.world.tell_tabs(tab::Input::Settings(Box::new(settings)));
            if has_words && self.state.learned_words.is_some() {
                self.ask_for_words();
            }
        }
    }

    fn hear_tab(&mut self, update: tab::Update) {
        self.is_changed = true;
        match update {
            tab::Update::Front(app) => {
                self.state.front = Some(app.id.clone());
                if self.state.app(&app.id).is_none() {
                    self.add_app(app);
                }
            }
            tab::Update::Doing(now) => drop(self.state.modes.insert(Mode::Tab, now)),
            tab::Update::Learned(count) => self.state.learned = count,
            // A list from before the owner hid or deleted the words doesn't show any more.
            tab::Update::Words(number, words) if number == self.word_list => {
                self.state.learned_words = Some(Arc::new(words));
            }
            tab::Update::Words(..) => {}
            tab::Update::ClipboardClosed(is_closed) => self.state.is_clipboard_closed = is_closed,
            tab::Update::BroughtOver(_, import) if import != self.import => {}
            tab::Update::BroughtOver(Ok(count), _) => {
                self.state.old_writing = Some(OldWriting::Done(count));
                // Without this it is only offered again, and then nothing comes twice.
                let last = self.last_old_writing;
                if let Some(Err(error)) = self.store.as_ref().map(|store| store.set_setting(OLD_WRITING, &last)) {
                    self.store_failed(&error);
                }
            }
            tab::Update::BroughtOver(Err(error), _) => {
                self.state.old_writing = Some(OldWriting::Failed);
                self.store_failed(&error);
            }
            tab::Update::NotDeleted(error) => self.store_failed(&error),
        }
    }

    /// Calls hear about the settings only when one of theirs changed.
    fn tell_settings(&mut self) {
        if self.call_settings.is_none() {
            return;
        }
        let settings = self.settings_for_calls();
        if self.call_settings.as_ref() != Some(&settings) {
            self.call_settings = Some(settings.clone());
            self.world.tell_calls(calls::Input::Settings(Box::new(settings)));
        }
    }

    /// The Engine of Calls lets go of them first.
    fn delete_calls(&mut self, calls: Vec<CallId>) {
        if calls.is_empty() {
            return;
        }
        self.world.tell_calls(calls::Input::Deleted(calls.clone()));
        calls.iter().for_each(|call| self.world.show(Update::NoCall(*call)));
        self.with_store(move |store| {
            calls.into_iter().try_for_each(|call| match store.delete_call(call) {
                Err(Error::NotFound) => Ok(()),
                result => result,
            })
        });
    }

    /// Saves the texts that are only on Home, because the store was locked or the disk was full.
    fn save_late(&mut self, store: &Store) -> steno_store::Result<()> {
        for entry in Arc::make_mut(&mut self.state.history) {
            let Kind::Dictated { app, inserted } = &entry.kind else { continue };
            if !self.unsaved.contains(&entry.id) {
                continue;
            }
            let id = if entry.id > UNSAVED {
                store.start_dictation(app, entry.at.timestamp().try_into().unwrap_or(SystemTime::now()))?
            } else {
                DictationId(entry.id as i64)
            };
            store.save_dictation(id, &entry.raw, entry.cleaned.as_ref().unwrap_or(&entry.raw))?;
            if *inserted {
                store.mark_inserted(id)?;
            }
            self.unsaved.remove(&entry.id);
            entry.id = id.0 as u64;
        }
        // What is left was deleted.
        self.unsaved.clear();
        self.is_changed = true;
        Ok(())
    }

    /// Remembers that the text of this dictation misses a part, and how many words were heard. With `None` it is whole.
    fn set_incomplete(&mut self, dictation: DictationId, heard: Option<usize>) {
        let before = match heard {
            Some(heard) => self.incomplete.insert(dictation.0, heard),
            None => self.incomplete.remove(&dictation.0),
        };
        if before != heard
            && let Some(Err(error)) = self.store.as_ref().map(|store| store.set_setting(INCOMPLETE, &self.incomplete))
        {
            self.folders.log.write(&format!("nobody remembers that a text misses a part: {error}"));
        }
    }

    fn is_late(&self) -> bool {
        !self.unsaved.is_empty() || !self.late_sounds.is_empty()
    }

    fn save_what_is_late(&mut self) {
        self.late_sounds.retain_mut(|(_, recorder)| recorder.finish().is_err());
        let Some(store) = self.store.take() else { return };
        if let Err(error) = self.save_late(&store) {
            self.folders.log.write(&format!("texts are still only on Home: {error}"));
        }
        self.store = Some(store);
    }

    fn store_failed(&mut self, error: &Error) {
        self.folders.log.write(&format!("the store: {error}"));
        self.state.trouble = Some(trouble(error));
        self.is_changed = true;
    }

    /// Everything except what somebody says right now. `false` when it didn't work, and then all of it is still there.
    fn delete_everything(&mut self) -> bool {
        let running: Vec<_> = self.talk.ids().filter_map(|id| self.rows.get(&id)?.saved).collect();
        if let Some(store) = &self.store {
            let all = store.dictations(MOST).map(|all| all.into_iter().map(|dictation| dictation.id));
            let all = all.map(|all| all.chain(self.deleted()).filter(|id| !running.contains(id)).collect::<Vec<_>>());
            let result = all.and_then(|all| store.set_discarded(&all, true).map(|()| all));
            let _ = noticing::forget(store);
            let calls = store.calls().unwrap_or_default();
            let running = self.state.call.as_ref().map(|call| call.id);
            let calls = calls.iter().map(|call| call.id).filter(|call| Some(*call) != running).collect();
            match result {
                Ok(all) => {
                    self.delete(all);
                    self.delete_calls(calls);
                    self.world.tell_tabs(tab::Input::Forget);
                    self.offer_old_writing_again();
                }
                Err(error) => {
                    self.store_failed(&error);
                    return false;
                }
            }
        }
        self.unfinished.clear();
        self.recovery = None;
        self.unsaved.clear();
        true
    }

    /// Marks dictations, so that they stay away also when the app stops before they are deleted.
    fn discard(&mut self, dictations: &[DictationId], is_discarded: bool) {
        let Some(store) = self.store.as_ref().filter(|_| !dictations.is_empty()) else { return };
        if let Err(error) = store.set_discarded(dictations, is_discarded) {
            self.store_failed(&error);
        }
    }

    /// What was deleted, once Undo can't bring it back any more.
    fn deleted(&self) -> Vec<DictationId> {
        match &self.state.deleted {
            Some(Deleted::Entries(entries)) => {
                let dictations = entries.iter().filter(|entry| matches!(entry.kind, Kind::Dictated { .. }));
                dictations.map(|entry| DictationId(entry.id as i64)).collect()
            }
            _ => Vec::new(),
        }
    }

    fn delete(&mut self, dictations: Vec<DictationId>) {
        self.late_sounds.retain(|(id, _)| !dictations.contains(id));
        if !dictations.is_empty() {
            self.with_store(move |store| {
                dictations.into_iter().try_for_each(|id| match store.delete_dictation(id) {
                    Err(Error::NotFound) => Ok(()),
                    result => result,
                })
            });
        }
    }

    fn look_at_size(&mut self) {
        self.with_store(|_| Ok(()));
    }

    /// Does something slow with a store of its own, and then looks how large it is.
    fn with_store(&mut self, work: impl FnOnce(&mut Store) -> steno_store::Result<()> + Send + 'static) {
        self.change_store(false, work);
    }

    /// `clears` says that it deletes what became too old.
    fn change_store(
        &mut self,
        clears: bool,
        work: impl FnOnce(&mut Store) -> steno_store::Result<()> + Send + 'static,
    ) {
        let (folder, keys) = (self.folders.store.clone(), self.keys.clone());
        self.world.later(Box::new(move || {
            let result = Store::open(&folder, &*keys).and_then(|mut store| work(&mut store));
            Some(Input::Stored { bytes: size(&folder), trouble: result.err(), is_cleared: clears })
        }));
    }

    /// The file for this job, also when it isn't there yet.
    fn speech_model(&self, job: Job) -> PathBuf {
        self.state.package(job).map(|package| package.path(&self.folders.models)).unwrap_or_default()
    }

    fn load_speech(&mut self) {
        let model = self.speech_model(Job::TalkSpeech);
        self.is_speech_loaded = false;
        self.world.load_speech(&model);
        self.loaded_speech = Some(model);
    }

    fn look_for_speech(&mut self) {
        self.state.downloaded = Package::all().filter(|package| package.is_in(&self.folders.models)).collect();
        self.has_speech = self.state.ready(Job::TalkSpeech).is_some();
        self.is_changed = true;
    }

    /// Gets the model for a job that has none.
    fn get_for(&mut self, job: Job) {
        if self.state.ready(job).is_none()
            && let Some(package) = self.state.package(job)
        {
            self.download(package);
        }
    }

    fn download(&mut self, package: Package) {
        self.state.apply(Action::Download(package));
        if !self.to_download.contains(&package) {
            self.to_download.push_back(package);
            if self.to_download.len() == 1 {
                self.download_next();
            }
        }
    }

    fn download_next(&mut self) {
        if let Some(package) = self.to_download.front() {
            self.downloads += 1;
            self.world.download(self.downloads, *package, self.folders.models.clone());
        }
    }

    /// Goes on with the next one, once this one is done, broke off or was stopped.
    fn after_download(&mut self, package: Package) {
        let was_running = self.to_download.front() == Some(&package);
        self.to_download.retain(|other| *other != package);
        if was_running {
            self.download_next();
        }
    }

    fn downloaded(&mut self, package: Package, progress: Progress, now: Duration) {
        self.is_changed = true;
        match progress {
            Progress::Bytes(bytes) => {
                if let Some(done) = self.state.downloading.get_mut(&package) {
                    *done = bytes as f32 / package.bytes() as f32;
                }
            }
            Progress::Done => {
                self.state.arrived(package);
                self.look_for_speech();
                self.save();
                self.after_download(package);
                if self.state.package(Job::TalkSpeech) == Some(package) {
                    self.turn_talk(now);
                }
            }
            Progress::Failed(why, reason) => {
                self.folders.log.write(&format!("the download stopped: {reason}"));
                if self.state.downloading.contains_key(&package) {
                    self.state.broke_off(package);
                    self.state.download_failed.insert(package, why);
                }
                self.after_download(package);
            }
        }
    }
}

impl Sound {
    /// Writes the chunk to the recording. Gives an error the first time that it doesn't work.
    fn keep(&mut self, chunk: &microphone::Chunk) -> Option<Error> {
        let recorder = self.recorder.as_mut()?;
        // The gap before a device gets going is in the recording too.
        let gap = if chunk.at > self.end { recorder.skip_to(chunk.at) } else { Ok(()) };
        let result = recorder.append(&chunk.samples).and(gap);
        let was_failing = std::mem::replace(&mut self.is_failing, result.is_err());
        result.err().filter(|_| !was_failing)
    }
}

/// The Calls that Undo could still bring back.
fn deleted_calls(state: &State) -> Vec<CallId> {
    let Some(Deleted::Entries(entries)) = &state.deleted else { return Vec::new() };
    let call = |entry: &Entry| if let Kind::Call { id, .. } = entry.kind { Some(id) } else { None };
    entries.iter().filter_map(call).collect()
}

fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// What an error of the store means to the owner.
fn trouble(error: &Error) -> Trouble {
    match error {
        Error::KeyLocked(_) => Trouble::KeyLocked,
        Error::KeyMissing => Trouble::KeyMissing,
        Error::DiskFull => Trouble::DiskFull,
        Error::InUse => Trouble::OpenTwice,
        _ => Trouble::CantOpen,
    }
}

/// How loud speech of this level looks on the meter, from 0 to 1.
fn loudness(level: f32) -> f32 {
    const SILENT: f32 = -55.;
    const LOUD: f32 = -15.;
    ((20. * level.max(1e-6).log10() - SILENT) / (LOUD - SILENT)).clamp(0., 1.)
}

fn entry((id, at, app): (u64, SystemTime, String), raw: String, cleaned: String, inserted: bool) -> Entry {
    let at = jiff::Timestamp::try_from(at).unwrap_or_default().to_zoned_datetime(jiff::tz::TimeZone::system());
    let cleaned = (cleaned != raw).then_some(cleaned);
    Entry { id, at, kind: Kind::Dictated { app, inserted }, raw, cleaned }
}

pub fn entry_of(dictation: Dictation) -> Entry {
    let place = (dictation.id.0 as u64, dictation.at, dictation.app);
    entry(place, dictation.raw, dictation.cleaned, dictation.is_inserted)
}

fn size(folder: &Path) -> u64 {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| match entry.metadata() {
            Ok(file) if file.is_dir() => size(&entry.path()),
            Ok(file) => file.len(),
            Err(_) => 0,
        })
        .sum()
}
