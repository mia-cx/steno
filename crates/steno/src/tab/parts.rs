//! Everything outside the Engine of Tab: the field with the cursor, the grey text, the model and the owner's keys.
use super::Input;
use crate::state::AppRule;
use std::{collections::BTreeMap, path::PathBuf};
use steno_mac::{Around, Take, Taken};
use steno_tab::{Focus, PromptSettings, Time};

/// What the Engine of Tab asks for. Nothing here may wait: the answers come later, as [`Input`]. A test brings its own.
pub trait Parts {
    fn time(&self) -> Time;
    /// Gives [`Input::Seen`] whenever something may have changed at the cursor, in the apps that these rules allow. No
    /// other app is read. `None` stops it.
    fn follow(&mut self, rules: Option<Rules>);
    /// Gives [`Input::Seen`] once more.
    fn look(&mut self);
    /// Shows this behind the cursor, or nothing. Then the keys that take it belong to their apps again.
    fn show(&mut self, text: Option<(String, Box<Around>)>);
    /// Writes at the cursor, and gives [`Input::Written`].
    fn write(&mut self, text: String, key: KeyPress);
    /// The app gets its key after all.
    fn give_back(&mut self, key: KeyPress);

    /// Gives [`Input::Answer`], piece by piece.
    fn ask(&mut self, ask: u64, model: PathBuf, prompt: String, most: u32);
    fn stop(&mut self, ask: u64);
    /// Takes the model out of memory, with all that it still knows of what it read.
    fn unload(&mut self);

    /// Text on the clipboard, when macOS lets Steno read it without asking and no password manager put it there.
    fn clipboard(&mut self) -> Option<String>;
    /// Gives [`Input::Words`]: those in the dictionary of the Mac that begin like this.
    fn words(&mut self, half: String);
    fn tell(&mut self, update: Update);
}

/// A press of one of the two keys that take a suggestion. A test has none.
#[derive(Debug)]
pub struct KeyPress {
    pub take: Take,
    pub real: Option<Taken>,
}

/// What a look at the cursor found.
pub enum Seen {
    /// No field to write in, or one that can't be read, such as for a password.
    Nothing,
    /// The owner keeps Tab out of this app. Nothing in it was read.
    Elsewhere,
    Field { app: AppRule, focus: Box<Focus>, around: Box<Around> },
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
#[derive(Clone, Default, PartialEq)]
pub struct Settings {
    pub is_on: bool,
    /// The GGUF file.
    pub model: Option<PathBuf>,
    pub rules: Rules,
    pub prompt: PromptSettings,
    pub learns_suggestions: bool,
    pub learns_typing: bool,
}

/// What changed for the rest of the app.
#[derive(Debug, PartialEq)]
pub enum Update {
    /// The owner writes in this app, so it belongs in the list in Settings.
    Saw(AppRule),
    /// How many pieces of writing Tab has learned from.
    Learned(usize),
    /// The import is over, with how many pieces came in. `None` when it failed.
    Imported(Option<usize>),
}

impl From<Settings> for Input {
    fn from(settings: Settings) -> Self {
        Self::Settings(Box::new(settings))
    }
}
