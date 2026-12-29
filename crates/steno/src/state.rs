//! What the app shows, and everything the owner can ask for.
//!
//! Views draw from `State` and send an `Action`. They never learn who answers: made-up data now, the Engine later.
use crate::models::{self, Job};
use gpui_kit::{App, Entity};
use jiff::ZonedDateTime;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    rc::Rc,
};

#[derive(Clone, Default)]
pub struct State {
    pub modes: BTreeMap<Mode, Now>,
    /// Switches that are on. A Mode that is off is not in here.
    pub on: BTreeSet<Switch>,
    pub granted: BTreeSet<Permission>,
    /// The app in front, by the ID it has in `apps`.
    pub front: Option<String>,
    pub apps: Vec<AppRule>,
    /// Newest first.
    pub history: Vec<Entry>,
    pub dictionary: BTreeSet<String>,
    pub pairs: BTreeMap<Pairs, BTreeMap<String, String>>,
    /// What was deleted last, for Undo.
    pub deleted: Option<Deleted>,
    /// This Mac's memory in GB.
    pub memory: u64,
    pub chosen: BTreeMap<Job, String>,
    pub downloaded: BTreeSet<String>,
    /// How far each running download is, from 0 to 1.
    pub downloading: BTreeMap<String, f32>,
    pub server: Server,
    /// How the owner describes themself to Tab.
    pub about_me: String,
    pub call_folder: Option<PathBuf>,
    pub keep: BTreeMap<Kept, u16>,
    pub stored_bytes: u64,
    pub bar: Option<Bar>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
    Ready,
    /// Listening, recording or suggesting.
    Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Switch {
    Mode(Mode),
    LaunchAtLogin,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AppSwitch {
    Suggest,
    CleanUp,
}

/// What Tab may tell its model besides the text in the field, as in `PromptSettings` of `steno-tab`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Context {
    Place,
    Screen,
    Clipboard,
    Recent,
    Similar,
    Voice,
}

/// A kind of private text that is hidden before anything goes to a cloud model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
    Screen,
    /// Not a permission, but handled like one: macOS shows no suggestions of its own beside Tab's.
    QuietMac,
}

#[derive(Clone, Debug, PartialEq)]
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
        title: String,
        minutes: u32,
        speakers: Vec<String>,
    },
}

/// A list where each text stands for another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pairs {
    Corrections,
    Replacements,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Deleted {
    Word(String),
    Pair(Pairs, String, String),
    Entries(Vec<Entry>),
}

/// Where text models run.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Server {
    /// The llama server that already runs on this Mac, or else Steno's own.
    #[default]
    Automatic,
    Own,
    Other(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kept {
    DictatedText,
    DictatedSound,
    CallSound,
    Writing,
}

/// What the bar at the bottom of the screen says while somebody dictates.
#[derive(Clone, Debug, PartialEq)]
pub enum Bar {
    /// `level` is the loudness, from 0 to 1.
    Listening {
        level: f32,
        words: String,
    },
    Finishing {
        words: String,
    },
    Done {
        app: String,
    },
    /// No text field took the text.
    NoPlace {
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Set(Switch, bool),
    SetApp(String, AppSwitch, bool),
    StartCall,
    EndCall,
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
    UseModel(Job, String),
    PickModels,
    Download(String),
    StopDownload(String),
    SetServer(Server),
    SetAboutMe(String),
    SetCallFolder(Option<PathBuf>),
    /// How many days to keep something. 0 is forever.
    Keep(Kept, u16),
    Export(PathBuf),
    DeleteEverything,
    Allow(Permission),
    CloseBar,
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

    fn needs(self) -> &'static [Permission] {
        match self {
            Self::Talk => &[Permission::Apps, Permission::Microphone],
            Self::Call => &[Permission::Microphone, Permission::AppSound],
            Self::Tab => &[Permission::Apps],
        }
    }
}

impl State {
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

    fn mode_lacks_permission(&self, mode: Mode) -> bool {
        !mode.needs().iter().all(|permission| self.granted.contains(permission))
    }

    pub fn in_call(&self) -> bool {
        self.modes.get(&Mode::Call) == Some(&Now::Busy)
    }

    /// What a Mode is doing, in the words of the menu and the Settings page.
    pub fn status(&self, mode: Mode) -> &'static str {
        let now = self.modes.get(&mode).copied().unwrap_or_default();
        match (mode, now) {
            _ if !self.is_on(Switch::Mode(mode)) => "Turned Off",
            _ if self.mode_lacks_permission(mode) => "Needs Permission",
            (_, Now::Loading) => "Loading Model",
            (Mode::Talk, Now::Ready) => "Ready, Hold ⌥Space",
            (Mode::Talk, Now::Busy) => "Listening",
            (Mode::Call, Now::Ready) => "Not Recording",
            (Mode::Call, Now::Busy) => "Recording",
            (Mode::Tab, Now::Ready) => "Ready",
            (Mode::Tab, Now::Busy) => "Suggesting",
        }
    }

    /// The part of every action that only changes what is shown and kept.
    pub fn apply(&mut self, action: Action) {
        match action {
            Action::Set(switch, true) => drop(self.on.insert(switch)),
            Action::Set(switch, false) => drop(self.on.remove(&switch)),
            Action::SetApp(id, switch, on) => {
                if let Some(app) = self.apps.iter_mut().find(|app| app.id == id) {
                    app.set.insert(switch, on);
                }
            }
            Action::StartCall => drop(self.modes.insert(Mode::Call, Now::Busy)),
            Action::EndCall => drop(self.modes.insert(Mode::Call, Now::Ready)),
            Action::AddWord(word) => drop(self.dictionary.insert(word)),
            Action::DeleteWord(word) => {
                self.dictionary.remove(&word);
                self.deleted = Some(Deleted::Word(word));
            }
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
                Some(Deleted::Pair(list, from, to)) => drop(self.pairs.entry(list).or_default().insert(from, to)),
                Some(Deleted::Entries(entries)) => {
                    self.history.extend(entries);
                    self.history.sort_by(|a, b| b.at.cmp(&a.at));
                }
                None => {}
            },
            Action::Forget => self.deleted = None,
            Action::UseModel(job, model) => drop(self.chosen.insert(job, model)),
            Action::PickModels => self.chosen = models::pick(self.memory),
            Action::Download(model) => drop(self.downloading.insert(model, 0.)),
            Action::StopDownload(model) => drop(self.downloading.remove(&model)),
            Action::SetServer(server) => self.server = server,
            Action::SetAboutMe(text) => self.about_me = text,
            Action::SetCallFolder(folder) => self.call_folder = folder,
            Action::Keep(what, days) => drop(self.keep.insert(what, days)),
            Action::DeleteEverything => {
                self.history.clear();
                self.deleted = None;
                self.stored_bytes = 0;
            }
            Action::CloseBar => self.bar = None,
            // Only the Engine can do these.
            Action::Export(_) | Action::Allow(_) => {}
        }
    }

    fn delete_entries(&mut self, which: impl Fn(&Entry) -> bool) {
        let (gone, left) = std::mem::take(&mut self.history).into_iter().partition(which);
        self.history = left;
        self.deleted = Some(Deleted::Entries(gone));
    }
}

type Send = dyn Fn(Action, &mut App);

/// The state and the way to change it, handed to every view.
#[derive(Clone)]
pub struct Steno {
    pub state: Entity<State>,
    send: Rc<Send>,
}

impl Steno {
    pub fn new(state: Entity<State>, send: impl Fn(Action, &mut App) + 'static) -> Self {
        Self { state, send: Rc::new(send) }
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
    fn a_mode_says_what_is_true() {
        let mut state = demo::state();
        assert_eq!(state.status(Mode::Talk), "Ready, Hold ⌥Space");
        state.apply(Action::StartCall);
        assert_eq!(state.status(Mode::Call), "Recording");
        state.granted.remove(&Permission::Microphone);
        assert_eq!(state.status(Mode::Talk), "Needs Permission");
        state.apply(Action::Set(Switch::Mode(Mode::Talk), false));
        assert_eq!(state.status(Mode::Talk), "Turned Off");
    }
}
