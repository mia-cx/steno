//! Everything outside the Engine of Tab: the field with the cursor, the grey text, the model and the owner's keys.
use crate::engine::word_lists;
use crate::models::Job;
use crate::state::{AppRule, AppSwitch, Context, Mode, Now, Permission, State, Switch};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};
use steno_core::word_lists::WordLists;
use steno_mac::{Around, Destination, Take, Taken};
use steno_store::Error;
use steno_tab::{Focus, PromptSettings, Time};

/// What the Engine of Tab asks for. Nothing here may wait: the answers come later, as [`Input`](super::Input). A test
/// brings its own.
pub trait Parts {
    /// The cursor in a field and the text beside it, as one look found them.
    type Place;
    fn time(&self) -> Time;
    /// Gives [`Input::Seen`](super::Input::Seen) whenever something may have changed at the cursor, in the apps that these
    /// rules allow. Nothing in any other app is read. `None` stops it, and then nothing is read at all. Also gives the
    /// number of the first look with these rules.
    fn follow(&mut self, rules: Option<Rules>) -> u64;
    /// Gives [`Input::Seen`](super::Input::Seen) once more, with this number or a higher one.
    fn look(&mut self) -> u64;
    /// Takes a picture of the window with the cursor, and gives [`Input::Window`](super::Input::Window) with its text. Nothing
    /// comes for a password field, or in an app where Tab may not be.
    fn look_around(&mut self);
    /// Shows this behind the cursor, or nothing. Then the keys that take it belong to their apps again. Their presses come
    /// with this number.
    fn show(&mut self, text: Option<(String, Box<Around>)>, number: u64);
    /// Writes in this place, when nothing changed there, and gives [`Input::Written`](super::Input::Written).
    fn write(&mut self, text: String, place: Self::Place, key: KeyPress);
    /// Takes the permission for the write that is out back, for good. If there is one and its text isn't in the field yet,
    /// it never gets there.
    fn call_off(&mut self);
    /// The app gets its key after all.
    fn give_back(&mut self, key: KeyPress);

    /// Gives [`Input::Answer`](super::Input::Answer), piece by piece.
    fn ask(&mut self, ask: u64, model: PathBuf, prompt: String, most: u32);
    fn stop(&mut self, ask: u64);
    /// Takes the model out of memory, with all that it still knows of what it read.
    fn unload(&mut self);
    fn use_servers(&mut self, servers: Vec<String>);

    /// Text on the clipboard, unless a password manager put it there.
    fn clipboard(&mut self) -> Result<Option<String>, Closed>;
    /// Gives [`Input::Words`](super::Input::Words): those in the dictionary of the Mac that begin like this.
    fn words(&mut self, half: String);
    fn is_short_of_memory(&self) -> bool;
    /// StenoTab runs, and both would want the same keys.
    fn has_rival(&self) -> bool;
    fn tell(&mut self, update: Update);
}

/// macOS would ask the owner before every look at the clipboard, so nobody looks.
#[derive(Clone, Copy, Debug)]
pub struct Closed;

/// A press of one of the two keys that take a suggestion. A test has none.
#[derive(Debug)]
pub struct KeyPress {
    pub take: Take,
    /// Which text it is for, see [`Parts::show`].
    pub number: u64,
    /// All that showed at the press.
    pub text: String,
    pub real: Option<Taken>,
}

/// A key press on its way to the Engine of Tab. The first one to take it has it, so when nobody there does in time, the
/// app still gets its key.
#[derive(Clone, Debug)]
pub struct Pressed(Arc<Mutex<Option<KeyPress>>>);

impl Pressed {
    pub fn new(key: KeyPress) -> Self {
        Self(Arc::new(Mutex::new(Some(key))))
    }

    pub fn take(&self) -> Option<KeyPress> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// What a look at the cursor found.
pub struct Seen<P = Destination> {
    /// A look that began later has a higher one.
    pub number: u64,
    /// The app in front, unless that is Steno.
    pub app: Option<AppRule>,
    pub what: What<P>,
}

pub enum What<P = Destination> {
    /// No field to write in, or one that can't be read now.
    Nothing,
    /// Tab stays out of here: in Steno itself, in an app where the owner doesn't want it, and in a field for a password.
    Elsewhere,
    Field {
        focus: Box<Focus>,
        around: Box<Around>,
        place: P,
    },
}

/// In which apps Tab works, by bundle ID.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    pub others: bool,
    pub apps: BTreeMap<String, bool>,
    /// Whether it may read what is around the field in those.
    pub reads_windows: bool,
}

impl Rules {
    pub fn allow(&self, app: &str) -> bool {
        self.apps.get(app).copied().unwrap_or(self.others)
    }
}

/// What the owner set, as far as Tab needs it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub is_on: bool,
    /// The GGUF file.
    pub model: Option<PathBuf>,
    /// The llama servers on this Mac to look at before Steno starts its own.
    pub servers: Vec<String>,
    pub rules: Rules,
    pub prompt: PromptSettings,
    pub learns_suggestions: bool,
    pub learns_typing: bool,
    pub removed_words: BTreeMap<String, f64>,
    /// Without the text replacements, because those are for speaking.
    pub lists: WordLists,
}

impl Settings {
    /// What every switch in the window means for Tab. `models` is the folder with the models.
    pub fn of(state: &State, models: &Path) -> Self {
        let set = |app: &AppRule| Some((app.id.clone(), *app.set.get(&AppSwitch::Suggest)?));
        let reads = |what| state.is_on(Switch::Read(what));
        // The model is always on this Mac, see `servers`, so the text never leaves it.
        let reads_windows = reads(Context::Screen) && state.granted.contains(&Permission::Screen);
        Self {
            is_on: state.is_on(Switch::Mode(Mode::Tab)) && state.may_work(Mode::Tab),
            model: state.ready(Job::Tab).map(|package| package.path(models)),
            servers: crate::calls::mac::servers(&state.server),
            rules: Rules {
                others: state.is_on(Switch::OtherApps(AppSwitch::Suggest)),
                apps: state.apps.iter().filter_map(set).collect(),
                reads_windows,
            },
            prompt: PromptSettings {
                place: reads(Context::Place),
                clipboard: reads(Context::Clipboard),
                recent: reads(Context::Recent),
                screen: reads_windows,
                about_me: state.about_me.clone(),
            },
            learns_suggestions: state.is_on(Switch::LearnSuggestions),
            learns_typing: state.is_on(Switch::LearnTyping),
            removed_words: state.removed_words.clone(),
            lists: WordLists { replacements: Vec::new(), ..word_lists(state) },
        }
    }
}

/// What changed for the rest of the app.
#[derive(Debug)]
pub enum Update {
    /// This app came to the front.
    Front(AppRule),
    Doing(Now),
    /// How many pieces of writing Tab remembers.
    Learned(usize),
    /// The words that it learned, first the ones that save the most letters.
    Words(u64, Vec<String>),
    /// Whether macOS keeps the clipboard from Tab.
    ClipboardClosed(bool),
    /// How many texts of StenoTab are new here, and the number of the last one that it had.
    BroughtOver(Result<usize, Error>, u64),
    /// The owner deleted what Tab learned, and it is still there.
    NotDeleted(Error),
}
