//! Everything outside the Engine: the microphone, the models, other apps and the window.
use super::{Input, log::Log};
use crate::{
    agents, calls,
    models::Package,
    state::{AppRule, Permission, State},
    tab,
};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};
use steno_core::talk::{Bar, Id};
use steno_mac::HoldKey;
use steno_store::{CallId, Store};

/// Work for a thread of its own. What it gives comes back as input.
pub type Chore = Box<dyn FnOnce() -> Option<Input> + Send>;

/// What the Engine asks for. Nothing here may wait: the answers come later, as [`Input`]. A test brings its own.
pub trait World {
    /// The app in front, unless that is Steno.
    fn front_app(&mut self) -> Option<AppRule>;

    /// Sound comes as [`Input::Sound`] for this dictation from now on, with the time since this call. [`Input::Stopped`]
    /// comes after the last of it, also when the next one is recorded already.
    fn record(&mut self, id: Id) -> Result<(), steno_mac::Error>;
    fn stop_recording(&mut self);
    /// What the key to talk meant is clear now. Until then, the voice of the owner waits in front of a Call.
    fn key_is_known(&mut self);

    /// Gives [`Input::SpeechReady`] or [`Input::SpeechBroken`]. The one of before leaves memory.
    fn load_speech(&mut self, model: &Path);
    fn unload_speech(&mut self);
    fn listen(&mut self, id: Id, model: &Path, from: u64);
    fn hear(&mut self, id: Id, samples: &[f32]);
    fn finish_live(&mut self, id: Id);
    fn stop_live(&mut self, id: Id);
    /// Gives [`Input::Heard`] with the same `id` and `piece`.
    fn transcribe(&mut self, id: Id, piece: usize, model: &Path, terms: Vec<String>, samples: &[f32]);
    /// Turns what the speech models tell into input for the Engine.
    fn speech(&mut self, event: steno_speech::Event) -> Vec<Input>;

    /// The English name of the language that this text is in, when that is clear.
    fn language(&mut self, text: &str) -> Option<String>;
    /// Gives [`Input::Cleaned`].
    fn clean(&mut self, ask: u64, prompt: String);
    /// Also after the answer came, to let go of what is left of it.
    fn stop_cleaning(&mut self, ask: u64);
    /// Keeps the model awake, so that its next answer comes sooner. This may be called for every bit of sound. Gives
    /// [`Input::Cleaner`].
    fn wake_cleaner(&mut self);

    /// Fixes where the cursor is now, and gives [`Input::Place`].
    fn find_place(&mut self, id: Id);
    /// Writes at the place of this dictation. While the key of the next one is down, it waits. Gives [`Input::Writing`]
    /// right before the text goes out, and [`Input::Written`] at the end. When a later dictation began at the same cursor,
    /// that moved along with this text, and [`Input::Place`] says where it is now.
    fn write(&mut self, id: Id, text: String);
    /// Says whether this came before the text went out. Then it never does.
    fn stop_writing(&mut self, id: Id) -> bool;
    /// Gives [`Input::Field`] whenever the text changes in the field that this dictation was written to, the last one.
    fn watch_field(&mut self, id: Id);
    fn stop_watching(&mut self);

    /// Gives [`Input::Download`] with the same number. When an earlier download still ends, this one waits for that.
    fn download(&mut self, number: u64, package: Package, folder: PathBuf);
    fn stop_download(&mut self);

    /// Starts the Engine of Calls with a store of its own.
    fn start_calls(&mut self, store: Store, settings: calls::Settings);
    fn tell_calls(&mut self, input: calls::Input);
    /// Starts the Engine of Tab with a store of its own.
    fn start_tabs(&mut self, store: Store, settings: tab::Settings);
    fn tell_tabs(&mut self, input: tab::Input);
    /// Counts what StenoTab has from after this moment and after the text with this number. Gives
    /// [`Input::OldWritingFound`] when that works.
    fn look_for_stenotab(&mut self, since: SystemTime, after: i64);
    /// Reads all of it. macOS can ask the owner first, and that can take minutes. Gives [`Input::OldWriting`].
    fn read_stenotab(&mut self, import: u64, since: SystemTime);
    /// Lets the owner's agents in as long as these settings have a key.
    fn start_agents(&mut self, store: Store, settings: agents::Settings);
    fn tell_agents(&mut self, settings: agents::Settings);
    /// While this is on, Steno opens again by itself after a crash.
    fn guard(&mut self, is_on: bool);
    /// Where the owner is, as ISO codes.
    fn countries(&self) -> Vec<String>;
    /// Whether an app takes a draft through a link of T3 Code.
    fn has_t3_code(&self) -> bool;

    fn ask_for(&mut self, permission: Permission);
    fn launch_at_login(&mut self, is_on: bool);
    fn later(&mut self, chore: Chore);
    fn show(&mut self, update: Update);
}

/// What changed for the window, the menu and the bar.
pub enum Update {
    State(Box<State>),
    /// With the name of the app that got the last text.
    Bar(Option<Bar>, String),
    /// How loud it is now, from 0 to 1.
    Level(f32),
    /// Something in this Call.
    Call(CallId, calls::Change),
    /// This Call was deleted.
    NoCall(CallId),
    /// The owner quit, and the disk doesn't take the last of this Call.
    Unsaved(CallId),
    /// Everything is finished, so the app can go.
    Left,
    /// The key to talk, and `None` while Talk is off.
    TalkKey(Option<HoldKey>),
    /// Whether Escape belongs to Steno.
    Escape(bool),
}

/// Where the Engine keeps its things.
pub struct Folders {
    pub store: PathBuf,
    pub models: PathBuf,
    pub log: Log,
}
