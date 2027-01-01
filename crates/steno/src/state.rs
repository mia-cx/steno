//! What the app shows, and everything the owner can ask for.
//!
//! Views draw from `State` and send an `Action`. They never learn who answers: made-up data now, the Engine later.
use crate::{
    agents::new_key,
    calls::{self, Images, Wish},
    models::{self, Job, Package},
    search::Search,
};
use gpui_kit::{App, Entity, base::dock::PanelState};
use jiff::ZonedDateTime;
use objc2_foundation::NSLocale;
use serde::{Deserialize, Serialize};
use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    rc::Rc,
    sync::{Arc, LazyLock},
    time::SystemTime,
};
pub use steno_core::talk::{Bar, Notice, Said, Why};
use steno_mac::{GlobeUse, HoldKey, OnRecorded};
use steno_store::CallId;

#[derive(Clone, Default)]
pub struct State {
    pub modes: BTreeMap<Mode, Now>,
    /// Modes that this version doesn't have yet.
    pub later: BTreeSet<Mode>,
    /// Switches that are on. A Mode that is off is not in here.
    pub on: BTreeSet<Switch>,
    pub granted: BTreeSet<Permission>,
    /// The owner went to allow something that only a new start of Steno gets.
    pub needs_new_start: bool,
    /// The app in front, by the ID it has in `apps`.
    pub front: Option<String>,
    pub apps: Vec<AppRule>,
    /// Newest first. Shared, because the whole state is copied to the window at every change.
    pub history: Arc<Vec<Entry>>,
    pub dictionary: BTreeSet<String>,
    pub pairs: BTreeMap<Pairs, BTreeMap<String, String>>,
    /// What was deleted last, for Undo.
    pub deleted: Option<Deleted>,
    /// This Mac's memory in GB.
    pub memory: u64,
    /// The model for each job, by name. See [`State::package`] for the one that does it now.
    pub chosen: BTreeMap<Job, String>,
    /// Takes over a job once it is there.
    pub next: BTreeMap<Job, Package>,
    pub downloaded: BTreeSet<Package>,
    /// How far each running download is, from 0 to 1.
    pub downloading: BTreeMap<Package, f32>,
    /// Downloads that stopped by themselves.
    pub download_failed: BTreeMap<Package, NotThere>,
    /// What keeps the clean-up model from working.
    pub model_trouble: Option<ModelTrouble>,
    pub trouble: Option<Trouble>,
    pub export: Option<Export>,
    /// What the owner holds to talk.
    pub talk_key: HoldKey,
    /// Another app has the key to talk.
    pub is_shortcut_taken: bool,
    /// What macOS does at a press of 🌐, besides Steno.
    pub globe_use: Option<GlobeUse>,
    pub server: Server,
    /// How the owner describes themself to Tab.
    pub about_me: String,
    /// How many pieces of their writing Tab remembers.
    pub learned: usize,
    /// The words that Tab learned, first the ones that save the most letters. `None` until the owner wants to see them.
    pub learned_words: Option<Arc<Vec<String>>>,
    /// Words that the owner removed from those, and when, in seconds since 1970.
    pub removed_words: BTreeMap<String, f64>,
    /// What the owner wrote with StenoTab. `None` when there is nothing to bring over.
    pub old_writing: Option<OldWriting>,
    /// macOS would ask before every look at the clipboard, so Tab leaves it alone.
    pub is_clipboard_closed: bool,
    pub call_folder: Option<PathBuf>,
    /// The Call that records now.
    pub call: Option<calls::Now>,
    /// Open apps that a Call can hear, the likeliest first.
    pub call_apps: Vec<CallApp>,
    /// The owner's own words to tell people about the recording. `None` takes Steno's.
    pub sentence: Option<String>,
    /// Where the panes of the Call window are. `None` until the owner moves one.
    pub call_panes: Option<PanelState>,
    /// The key that the owner's agents need. `None` until they are let in for the first time.
    pub agent_key: Option<String>,
    /// What writes the drafts. A model on this Mac isn't good enough at it yet.
    pub drafts: Option<Service>,
    /// The owner's own cloud model. Its key is in the password store, and never in here.
    pub cloud: Option<Cloud>,
    /// It makes the Notes, and not the model on this Mac.
    pub has_cloud_notes: bool,
    /// The password store didn't take the last key, or didn't give it up.
    pub is_key_refused: bool,
    /// An app on this Mac takes a draft through a link of T3 Code.
    pub has_t3_code: bool,
    pub keep: BTreeMap<Kept, u16>,
    pub stored_bytes: u64,
}

/// What the bar shows. Apart from the rest, because it changes many times a second.
#[derive(Default)]
pub struct Shown {
    pub bar: Option<Bar>,
    /// How loud it was lately, from 0 to 1. The first one is now.
    pub levels: [f32; 4],
    /// The app that got the last text.
    pub written_in: String,
}

impl Shown {
    pub fn show(&mut self, bar: Option<Bar>) {
        if bar.is_none() {
            // The next dictation starts in silence.
            self.levels = Default::default();
        }
        self.bar = bar;
    }

    pub fn hear(&mut self, level: f32) {
        self.levels.rotate_right(1);
        self.levels[0] = level;
    }
}

/// An app that a Call can hear.
#[derive(Clone, Debug, PartialEq)]
pub struct CallApp {
    /// Its bundle ID.
    pub id: String,
    pub name: String,
    /// It plays sound and uses the microphone.
    pub is_in_call: bool,
}

/// The owner's own coding agent, which Steno can ask for a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Service {
    ClaudeCode,
    Codex,
    /// Not an agent: the model in [`State::cloud`].
    Cloud,
}

/// How far the owner's writing from StenoTab is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OldWriting {
    /// StenoTab has this many texts at most that Steno doesn't.
    Waits(usize),
    Running,
    /// This many are new here.
    Done(usize),
    /// The owner said no when macOS asked them about StenoTab's key, or it is gone.
    NoKey,
    Failed,
}

/// How the last export went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Export {
    Running,
    /// Without this many recordings, because they are damaged.
    Done(usize),
    Failed,
}

/// Why a model didn't come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotThere {
    /// This many bytes are free, and that isn't enough.
    NoRoom(u64),
    BrokeOff,
}

/// Why nothing is remembered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The Keychain doesn't give the key.
    KeyLocked,
    KeyMissing,
    DiskFull,
    /// Another copy of Steno records with this database.
    OpenTwice,
    /// The database is damaged, or something else is wrong with it.
    CantOpen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelTrouble {
    NotOnThisMac,
    TurnedOff,
    Downloading,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Mode {
    Talk,
    Call,
    Tab,
}

/// What a Mode that is on does right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Now {
    /// Its models are not in memory yet.
    #[default]
    Loading,
    /// Its model still has to be downloaded.
    NoModel,
    Ready,
    /// Listening or recording.
    Busy,
    /// Tab waits until there is memory for it.
    Paused,
    /// StenoTab runs, and both would want the same keys.
    StenoTab,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Switch {
    Mode(Mode),
    LaunchAtLogin,
    /// The menu bar has an icon for each Mode that is on, instead of one for all.
    IconForEachMode,
    /// The owner's agents may read Calls and add documents, with the key in [`State::agent_key`].
    Agents,
    CleanUp,
    RemindInCall,
    LearnSuggestions,
    LearnTyping,
    /// What an app does that the owner never set.
    OtherApps(AppSwitch),
    Read(Context),
    Hide(Detail),
}

/// What can be on or off per app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AppSwitch {
    Suggest,
    CleanUp,
}

/// What Tab may tell its model besides the text in the field, as in `PromptSettings` of `steno-tab`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Context {
    Place,
    /// The text in the window around the field.
    Screen,
    Clipboard,
    Recent,
}

/// A kind of private text that is hidden before anything goes to a cloud model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Detail {
    Passwords,
    Bank,
    Cards,
    Identity,
    Names,
    Dates,
    Addresses,
    Phones,
    Emails,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
    /// Reading and writing text fields in other apps.
    Apps,
    Microphone,
    AppSound,
    /// Pictures of other windows, for the text around a field. Tab works without it.
    Screen,
    /// Not a permission, but handled like one: macOS shows no suggestions of its own beside Tab's.
    QuietMac,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppRule {
    pub id: String,
    pub name: String,
    pub path: String,
    /// Only what the owner set. The rest follows `Switch::OtherApps`.
    pub set: BTreeMap<AppSwitch, bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub at: ZonedDateTime,
    pub kind: Kind,
    pub raw: String,
    /// `None` when clean-up was off or changed nothing.
    pub cleaned: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Text for the app with this ID. `inserted` is false when no text field took it.
    Dictated {
        app: String,
        inserted: bool,
    },
    Call {
        id: CallId,
        title: String,
        minutes: u32,
        speakers: Vec<String>,
    },
}

/// A list where each text stands for another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Pairs {
    Corrections,
    Replacements,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Deleted {
    Word(String),
    LearnedWord(String),
    Pair(Pairs, String, String),
    Entries(Vec<Entry>),
}

/// A model of a service that the owner has an account with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cloud {
    /// Where it answers in OpenAI's way, up to the version. `None` is Anthropic.
    pub address: Option<String>,
    /// Its name there.
    pub model: String,
}

impl Cloud {
    /// Text and key only go over a line that nobody can listen to, or stay on this Mac. An address is kept and shown, so there
    /// is no key in it.
    pub fn is_safe(&self) -> bool {
        self.address.as_ref().is_none_or(|address| {
            let host = address.strip_prefix("https://").and_then(|rest| rest.split('/').next());
            let is_private = host.is_some_and(|host| !host.is_empty());
            (is_private || !steno_text::on_this_computer(address).is_empty()) && !address.contains(['@', '?', '#'])
        })
    }

    /// What the owner chooses it by.
    pub fn name(&self) -> String {
        let place = match &self.address {
            None => "Anthropic",
            Some(address) => address.split("://").last().and_then(|rest| rest.split('/').next()).unwrap_or_default(),
        };
        format!("{} at {place}", self.model)
    }
}

/// A key. It is in nothing that is written down, and [`Debug`] doesn't show it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a key")
    }
}

/// Where text models run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Server {
    /// The llama server that already runs on this Mac, or else Steno's own.
    #[default]
    Automatic,
    Own,
    Other(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kept {
    DictatedText,
    DictatedSound,
    CallSound,
    Writing,
}

#[derive(Clone, Debug)]
pub enum Action {
    Set(Switch, bool),
    SetApp(String, AppSwitch, bool),
    Call(Wish),
    KeepPanes(PanelState),
    /// Empty brings Steno's own words back.
    SetSentence(String),
    SetDrafts(Option<Service>),
    /// Keeps a cloud model with its key, or takes both away.
    SetCloud(Option<(Cloud, Secret)>),
    /// Whether that one makes the Notes.
    SetCloudNotes(bool),
    SetTalkKey(HoldKey),
    /// No agent with the old key gets in any more.
    ReplaceAgentKey,
    AddWord(String),
    DeleteWord(String),
    /// Saves a pair. The second value is the text that an edited pair had before.
    SavePair(Pairs, Option<String>, String, String),
    DeletePair(Pairs, String),
    DeleteEntry(u64),
    DeleteApp(String),
    Undo,
    /// Drops what Undo could still bring back.
    Forget,
    /// Gets it first when it isn't there. Until then, the job stays with the one it has.
    UseModel(Job, String),
    /// Takes the ones that suit this Mac.
    PickModels,
    /// Gives its room back. Only for one that has no job.
    DeleteModel(Package),
    Download(Package),
    StopDownload(Package),
    SetServer(Server),
    SetAboutMe(String),
    /// Whether the words that Tab learned show.
    ShowLearned(bool),
    RemoveLearned(String),
    /// Deletes everything that Tab learned.
    ForgetWriting,
    /// Learns from what the owner wrote with StenoTab.
    BringOver,
    SetCallFolder(Option<PathBuf>),
    /// How many days to keep something. 0 is forever.
    Keep(Kept, u16),
    /// The file and its password.
    Export(PathBuf, String),
    /// Whether to always make the correction that the bar asks about.
    Correct(bool),
    /// Tries once more to open the database.
    TryAgain,
    DeleteEverything,
    Allow(Permission),
    CloseBar,
    /// Ends hands-free from the bar, as the key and Escape do.
    InsertDictation,
    ThrowDictationAway,
}

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Cloud => "Cloud Model",
        }
    }

    /// It is the owner's own coding agent, which can read files.
    pub fn is_harness(self) -> bool {
        self != Self::Cloud
    }
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Talk, Self::Call, Self::Tab];

    pub fn name(self) -> &'static str {
        match self {
            Self::Talk => "Talk",
            Self::Call => "Call",
            Self::Tab => "Tab",
        }
    }

    pub fn needs(self) -> &'static [Permission] {
        match self {
            Self::Talk => &[Permission::Apps, Permission::Microphone],
            Self::Call => &[Permission::Microphone, Permission::AppSound],
            Self::Tab => &[Permission::Apps],
        }
    }
}

/// What the owner can paste into the chat of a call, in the first language of this Mac that Steno knows.
fn first_sentence() -> &'static str {
    static SENTENCE: LazyLock<&str> = LazyLock::new(|| {
        let languages = NSLocale::preferredLanguages();
        languages.iter().find_map(|language| sentence_in(&language.to_string())).unwrap_or(ENGLISH)
    });
    &SENTENCE
}

const ENGLISH: &str =
    "I'm using Steno to write down what we say, so I don't have to take notes. Is that okay with everyone?";
const DUTCH: &str =
    "Ik laat Steno meeschrijven met wat we zeggen, zodat ik geen notities hoef te maken. Vindt iedereen dat goed?";

fn sentence_in(language: &str) -> Option<&'static str> {
    match language.split('-').next()? {
        "en" => Some(ENGLISH),
        "nl" => Some(DUTCH),
        _ => None,
    }
}

impl State {
    /// How the owner tells people that a Call is written down.
    pub fn sentence(&self) -> &str {
        self.sentence.as_deref().unwrap_or_else(|| first_sentence())
    }

    /// The model that does a job now. When there is none yet, it is the one that comes first.
    pub fn package(&self, job: Job) -> Option<Package> {
        let first = || models::in_use(job, self.chosen.get(&job), &self.downloaded, self.memory);
        self.ready(job).or_else(|| self.next.get(&job).copied()).or_else(first)
    }

    /// The model that does a job now, when it is there.
    pub fn ready(&self, job: Job) -> Option<Package> {
        let package = models::in_use(job, self.chosen.get(&job), &self.downloaded, self.memory);
        package.filter(|package| self.downloaded.contains(package))
    }

    /// Whether nothing needs this model. A Call that runs stays with the one it began with.
    pub fn can_delete(&self, package: Package) -> bool {
        self.downloaded.contains(&package)
            && !self.in_call()
            && Job::ALL.iter().all(|job| self.ready(*job) != Some(package))
    }

    /// A model is there now, so it can begin.
    pub fn arrived(&mut self, package: Package) {
        self.downloading.remove(&package);
        self.downloaded.insert(package);
        for (job, _) in self.next.extract_if(.., |_, next| *next == package) {
            self.chosen.insert(job, package.model().into());
        }
    }

    /// It doesn't come after all.
    pub fn broke_off(&mut self, package: Package) {
        self.downloading.remove(&package);
        self.next.retain(|_, next| *next != package);
    }

    pub fn is_on(&self, switch: Switch) -> bool {
        self.on.contains(&switch)
    }

    pub fn app(&self, id: &str) -> Option<&AppRule> {
        self.apps.iter().find(|app| app.id == id)
    }

    pub fn app_does(&self, app: &AppRule, switch: AppSwitch) -> bool {
        app.set.get(&switch).copied().unwrap_or_else(|| self.is_on(Switch::OtherApps(switch)))
    }

    /// Whether a Mode that is on can't work without the owner.
    pub fn lacks_permission(&self) -> bool {
        Mode::ALL.iter().any(|mode| self.is_on(Switch::Mode(*mode)) && self.mode_lacks_permission(*mode))
    }

    /// Whether a page of Setup still has work for the owner.
    pub fn needs_setup(&self) -> bool {
        self.lacks_permission() || self.modes.get(&Mode::Talk) == Some(&Now::NoModel)
    }

    /// Nothing goes to the cloud model any more, and nobody else takes its place by itself.
    pub fn leave_cloud(&mut self) {
        self.drafts.take_if(|service| *service == Service::Cloud);
        self.has_cloud_notes = false;
    }

    /// What macOS does when the owner only wants to talk.
    pub fn in_the_way(&self) -> Option<GlobeUse> {
        self.globe_use.filter(|_| self.talk_key.has_globe() && self.is_on(Switch::Mode(Mode::Talk)))
    }

    pub fn may_work(&self, mode: Mode) -> bool {
        !self.mode_lacks_permission(mode)
    }

    pub fn mode_lacks_permission(&self, mode: Mode) -> bool {
        !mode.needs().iter().all(|permission| self.granted.contains(permission))
    }

    pub fn is_coming(&self, job: Job) -> bool {
        self.package(job).is_some_and(|package| self.downloading.contains_key(&package))
    }

    pub fn in_call(&self) -> bool {
        self.call.is_some()
    }

    /// Whether everything is there for a Call, and none runs.
    pub fn can_start_call(&self) -> bool {
        // Home says what is wrong with the store.
        let can_keep = self.trouble.is_none_or(|trouble| trouble == Trouble::DiskFull);
        can_keep && self.status(Mode::Call) == "Not Recording"
    }

    /// Whether a Mode that is on does its work, or could at once.
    pub fn works(&self, mode: Mode) -> bool {
        let is_ready = matches!(self.modes.get(&mode), Some(Now::Ready | Now::Busy));
        let is_blocked = self.mode_lacks_permission(mode) || mode == Mode::Talk && self.is_shortcut_taken;
        mode == Mode::Call && self.in_call() || is_ready && !is_blocked
    }

    /// What a Mode is doing, in the words of the menu and the Settings page.
    pub fn status(&self, mode: Mode) -> String {
        let now = self.modes.get(&mode).copied().unwrap_or_default();
        let status = match (mode, now) {
            _ if self.later.contains(&mode) => "Comes Later",
            _ if mode == Mode::Call && self.in_call() => "Recording",
            _ if !self.is_on(Switch::Mode(mode)) => "Turned Off",
            _ if self.mode_lacks_permission(mode) => "Needs Permission",
            (_, Now::Loading) => "Loading Model",
            (Mode::Talk, _) if self.is_shortcut_taken => return format!("Another App Uses {}", self.talk_key.name()),
            (Mode::Tab, Now::NoModel) if self.is_coming(Job::Tab) => "Downloading Model",
            (Mode::Tab, Now::NoModel) => "Needs a Model",
            (_, Now::NoModel) => "Needs Speech Model",
            (Mode::Talk, Now::Ready) => return format!("Ready, Hold {}", self.talk_key.name()),
            (Mode::Talk, Now::Busy) => "Listening",
            (Mode::Call, _) => "Not Recording",
            (Mode::Tab, Now::StenoTab) => "Quit StenoTab First",
            (Mode::Tab, Now::Paused) if self.in_call() => "Paused During the Call",
            (_, Now::Paused) => "Paused, Little Memory",
            (Mode::Tab, _) => "Ready",
            (Mode::Talk, Now::StenoTab) => unreachable!("only Tab has a rival"),
        };
        status.into()
    }

    /// The part of every action that only changes what is shown and kept.
    pub fn apply(&mut self, action: Action) {
        match action {
            Action::Set(switch, true) => {
                self.on.insert(switch);
                if switch == Switch::Agents {
                    self.agent_key.get_or_insert_with(new_key);
                }
            }
            Action::ReplaceAgentKey => self.agent_key = Some(new_key()),
            Action::Set(switch, false) => drop(self.on.remove(&switch)),
            Action::SetApp(id, switch, on) => {
                if let Some(app) = self.apps.iter_mut().find(|app| app.id == id) {
                    app.set.insert(switch, on);
                }
            }
            Action::SetSentence(text) => self.sentence = Some(text).filter(|text| !text.is_empty()),
            Action::KeepPanes(panes) => self.call_panes = Some(panes),
            Action::SetDrafts(service) => self.drafts = service,
            Action::SetCloud(cloud) => {
                self.cloud = cloud.map(|(cloud, _)| cloud);
                self.is_key_refused = false;
                if self.cloud.is_none() {
                    self.leave_cloud();
                }
            }
            Action::SetCloudNotes(is_on) => self.has_cloud_notes = is_on,
            Action::SetTalkKey(key) => self.talk_key = key,
            Action::AddWord(word) => drop(self.dictionary.insert(word)),
            Action::DeleteWord(word) => {
                self.dictionary.remove(&word);
                self.deleted = Some(Deleted::Word(word));
            }
            Action::ShowLearned(false) => self.learned_words = None,
            Action::RemoveLearned(word) => {
                let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
                self.removed_words.insert(word.clone(), now.as_secs_f64());
                self.deleted = Some(Deleted::LearnedWord(word));
            }
            // It is deleted together with everything that it came from.
            Action::ForgetWriting => (self.learned_words, self.removed_words) = (None, BTreeMap::new()),
            Action::SavePair(list, before, from, to) => {
                let pairs = self.pairs.entry(list).or_default();
                if let Some(before) = before {
                    pairs.remove(&before);
                }
                pairs.insert(from, to);
            }
            Action::DeletePair(list, from) => {
                if let Some(to) = self.pairs.entry(list).or_default().remove(&from) {
                    self.deleted = Some(Deleted::Pair(list, from, to));
                }
            }
            Action::DeleteEntry(id) => self.delete_entries(|entry| entry.id == id),
            Action::DeleteApp(id) => {
                self.delete_entries(|entry| matches!(&entry.kind, Kind::Dictated { app, .. } if *app == id));
            }
            Action::Undo => match self.deleted.take() {
                Some(Deleted::Word(word)) => drop(self.dictionary.insert(word)),
                Some(Deleted::LearnedWord(word)) => drop(self.removed_words.remove(&word)),
                Some(Deleted::Pair(list, from, to)) => drop(self.pairs.entry(list).or_default().insert(from, to)),
                Some(Deleted::Entries(entries)) => {
                    let history = Arc::make_mut(&mut self.history);
                    history.extend(entries);
                    history.sort_by(|a, b| b.at.cmp(&a.at));
                }
                None => {}
            },
            Action::Forget => self.deleted = None,
            Action::UseModel(job, model) => {
                self.next.remove(&job);
                match Package::of(job, &model, self.memory).filter(|package| !self.downloaded.contains(package)) {
                    Some(package) => {
                        self.next.insert(job, package);
                        self.apply(Action::Download(package));
                    }
                    None => drop(self.chosen.insert(job, model)),
                }
            }
            Action::PickModels => {
                for (job, model) in models::pick(self.memory) {
                    // A job that has no model yet, and none on its way, gets this one when the owner turns it on.
                    if self.ready(job).is_some() || self.next.contains_key(&job) {
                        self.apply(Action::UseModel(job, model));
                    } else {
                        self.chosen.insert(job, model);
                    }
                }
            }
            Action::Download(package) => {
                self.download_failed.remove(&package);
                self.downloading.entry(package).or_insert(0.);
            }
            Action::StopDownload(package) => self.broke_off(package),
            Action::DeleteModel(package) => {
                if self.can_delete(package) {
                    self.downloaded.remove(&package);
                }
            }
            Action::SetServer(server) => self.server = server,
            Action::SetAboutMe(text) => self.about_me = text,
            Action::SetCallFolder(folder) => self.call_folder = folder,
            Action::Keep(what, days) => drop(self.keep.insert(what, days)),
            Action::DeleteEverything => {
                self.history = Arc::default();
                self.deleted = None;
                self.stored_bytes = 0;
                (self.learned_words, self.removed_words) = (None, BTreeMap::new());
            }
            // Only the Engine can do these.
            Action::Call(_)
            | Action::CloseBar
            | Action::InsertDictation
            | Action::ThrowDictationAway
            | Action::Correct(_)
            | Action::Export(..)
            | Action::Allow(_)
            | Action::ShowLearned(true)
            | Action::BringOver
            | Action::TryAgain => {}
        }
    }

    fn delete_entries(&mut self, which: impl Fn(&Entry) -> bool) {
        let (gone, left) = self.history.iter().cloned().partition(which);
        self.history = Arc::new(left);
        self.deleted = Some(Deleted::Entries(gone));
    }
}

type Send = dyn Fn(Action, &mut App);

/// The state and the way to change it, handed to every view.
#[derive(Clone)]
pub struct Steno {
    pub state: Entity<State>,
    pub shown: Entity<Shown>,
    /// For the windows of Calls. Empty in a demo, where every board has its own.
    pub images: Images,
    /// For Home.
    pub search: Search,
    /// For a row that takes a key.
    pub record: Record,
    send: Rc<Send>,
}

/// Waits for a key that the owner presses, until what it gives is dropped.
pub type Record = Rc<dyn Fn(OnRecorded) -> Box<dyn Any>>;

impl Steno {
    pub fn new(state: Entity<State>, shown: Entity<Shown>, send: impl Fn(Action, &mut App) + 'static) -> Self {
        // In a demo no key ever comes.
        let record: Record = Rc::new(|on_end| Box::new(on_end));
        Self { state, shown, images: Images::default(), search: Search::default(), record, send: Rc::new(send) }
    }

    pub fn with(self, images: Images, search: Search) -> Self {
        Self { images, search, ..self }
    }

    pub fn recording(self, record: Record) -> Self {
        Self { record, ..self }
    }

    pub fn send(&self, action: Action, cx: &mut App) {
        (self.send)(action, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    #[test]
    fn undo_brings_back_what_was_deleted_last() {
        let before = demo::state();
        for action in [
            Action::DeleteWord("Daedalus".into()),
            Action::DeletePair(Pairs::Replacements, "my address".into()),
            Action::DeleteEntry(before.history[1].id),
            Action::DeleteApp("com.apple.mail".into()),
        ] {
            let mut state = before.clone();
            state.apply(action.clone());
            let gone = (state.dictionary.len(), state.pairs.clone(), state.history.len());
            assert_ne!(gone, (before.dictionary.len(), before.pairs.clone(), before.history.len()), "{action:?}");
            state.apply(Action::Undo);
            assert_eq!(state.dictionary, before.dictionary);
            assert_eq!(state.pairs, before.pairs);
            assert_eq!(state.history, before.history);
        }
    }

    #[test]
    fn an_edited_pair_replaces_the_old_one() {
        let mut state = demo::state();
        let count = state.pairs[&Pairs::Corrections].len();
        state.apply(Action::SavePair(
            Pairs::Corrections,
            Some("text aisle".into()),
            "text style".into(),
            "Textile".into(),
        ));
        assert_eq!(state.pairs[&Pairs::Corrections].len(), count);
        assert_eq!(state.pairs[&Pairs::Corrections]["text style"], "Textile");
    }

    #[test]
    fn an_app_follows_the_other_apps_until_it_is_set() {
        let mut state = demo::state();
        let app = state.apps.iter().find(|app| app.set.is_empty()).expect("an app nobody set").id.clone();
        let does = |state: &State| state.app_does(state.app(&app).unwrap(), AppSwitch::Suggest);
        let default = Switch::OtherApps(AppSwitch::Suggest);
        state.apply(Action::Set(default, false));
        assert!(!does(&state));
        state.apply(Action::SetApp(app.clone(), AppSwitch::Suggest, true));
        assert!(does(&state));
        state.apply(Action::Set(default, true));
        state.apply(Action::SetApp(app.clone(), AppSwitch::Suggest, false));
        assert!(!does(&state));
    }

    #[test]
    fn the_sentence_is_in_a_language_of_this_mac_until_the_owner_has_their_own() {
        assert_eq!(sentence_in("nl-BE"), Some(DUTCH));
        assert_eq!(sentence_in("en-NL"), Some(ENGLISH));
        assert_eq!(sentence_in("fr-FR"), None);
        let mut state = demo::state();
        let first = state.sentence().to_owned();
        state.apply(Action::SetSentence("Steno is listening.".into()));
        assert_eq!(state.sentence(), "Steno is listening.");
        state.apply(Action::SetSentence(String::new()));
        assert_eq!(state.sentence(), first);
    }

    #[test]
    fn macos_is_in_the_way_only_when_the_owner_talks_with_the_globe_key() {
        let mut state = demo::state();
        assert_eq!(state.in_the_way(), None);
        state.globe_use = Some(GlobeUse::Emoji);
        assert_eq!(state.in_the_way(), Some(GlobeUse::Emoji));
        for (key, does) in [("right-meta", None), ("fn+KeyE", Some(GlobeUse::Emoji)), ("Globe", Some(GlobeUse::Emoji))]
        {
            state.apply(Action::SetTalkKey(key.parse().unwrap()));
            assert_eq!(state.in_the_way(), does, "{key}");
        }
        state.apply(Action::Set(Switch::Mode(Mode::Talk), false));
        assert_eq!(state.in_the_way(), None);
    }

    #[test]
    fn a_mode_says_what_is_true() {
        let mut state = demo::state();
        assert_eq!(state.status(Mode::Talk), "Ready, Hold 🌐");
        state.apply(Action::SetTalkKey("right-meta".parse().unwrap()));
        assert_eq!(state.status(Mode::Talk), "Ready, Hold Right ⌘");
        state.is_shortcut_taken = true;
        assert_eq!(state.status(Mode::Talk), "Another App Uses Right ⌘");
        assert_eq!(state.status(Mode::Call), "Not Recording");
        state.call = Some(demo::call_now());
        assert_eq!(state.status(Mode::Call), "Recording");
        state.granted.remove(&Permission::Microphone);
        assert_eq!(state.status(Mode::Talk), "Needs Permission");
        state.apply(Action::Set(Switch::Mode(Mode::Talk), false));
        assert_eq!(state.status(Mode::Talk), "Turned Off");
    }
}
