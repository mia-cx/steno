//! Everything outside the Engine of Tab: the field with the cursor, the grey text, the model and the owner's keys.
use crate::state::{AppRule, AppSwitch, Context, Mode, Now, State, Switch};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use steno_mac::{Around, Take, Taken};
use steno_tab::{Focus, PromptSettings, Time};

/// What the Engine of Tab asks for. Nothing here may wait: the answers come later, as [`Input`](super::Input). A test
/// brings its own.
pub trait Parts {
    fn time(&self) -> Time;
    /// Gives [`Input::Seen`](super::Input::Seen) whenever something may have changed at the cursor, in the apps that these
    /// rules allow. Nothing in any other app is read. `None` stops it, and then nothing is read at all.
    fn follow(&mut self, rules: Option<Rules>);
    /// Gives [`Input::Seen`](super::Input::Seen) once more.
    fn look(&mut self);
    /// Shows this behind the cursor, or nothing. Then the keys that take it belong to their apps again.
    fn show(&mut self, text: Option<(String, Box<Around>)>);
    /// Writes at the cursor in this field, one text after another, and gives [`Input::Written`](super::Input::Written)
    /// for each.
    fn write(&mut self, text: String, field: String, key: KeyPress);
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
    pub real: Option<Taken>,
}

/// What a look at the cursor found.
pub struct Seen {
    /// The app in front, unless that is Steno.
    pub app: Option<AppRule>,
    pub what: What,
}

pub enum What {
    /// No field to write in, or one that can't be read, such as for a password.
    Nothing,
    /// The owner keeps Tab out of this app. Nothing in it was read.
    Elsewhere,
    Field {
        focus: Box<Focus>,
        around: Box<Around>,
    },
}

/// In which apps Tab works, by bundle ID.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    pub others: bool,
    pub apps: BTreeMap<String, bool>,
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
}

impl Settings {
    /// What every switch in the window means for Tab. `models` is the folder with the models.
    pub fn of(state: &State, models: &Path) -> Self {
        let set = |app: &AppRule| Some((app.id.clone(), *app.set.get(&AppSwitch::Suggest)?));
        let reads = |what| state.is_on(Switch::Read(what));
        let package = crate::models::Package::Tab;
        Self {
            is_on: state.is_on(Switch::Mode(Mode::Tab)) && state.may_work(Mode::Tab),
            model: state.downloaded.contains(&package).then(|| models.join(package.files()[0].name)),
            servers: crate::calls::mac::servers(&state.server),
            rules: Rules {
                others: state.is_on(Switch::OtherApps(AppSwitch::Suggest)),
                apps: state.apps.iter().filter_map(set).collect(),
            },
            prompt: PromptSettings {
                place: reads(Context::Place),
                clipboard: reads(Context::Clipboard),
                recent: reads(Context::Recent),
                voice: reads(Context::Voice),
                about_me: state.about_me.clone(),
                // Nothing gives Tab these yet, so the window has no switches for them.
                screen: false,
                similar: false,
            },
            learns_suggestions: state.is_on(Switch::LearnSuggestions),
            learns_typing: state.is_on(Switch::LearnTyping),
        }
    }
}

/// What changed for the rest of the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// This app came to the front.
    Front(AppRule),
    Doing(Now),
    /// How many pieces of writing Tab remembers.
    Learned(usize),
    /// Whether macOS keeps the clipboard from Tab.
    ClipboardClosed(bool),
}
