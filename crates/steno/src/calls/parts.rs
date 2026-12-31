//! Everything outside the Engine of a Call: the microphone and the app, the models and the window.
use super::{Change, Input, Paper};
use crate::state::{Cloud, Secret};
use serde_json::Value;
use std::{path::PathBuf, time::SystemTime};
use steno_board::Step;
use steno_core::{
    call::{MutedBy, Phase},
    transcript::SourceId,
    word_lists::WordLists,
};
use steno_redact::Kind;
use steno_store::CallId;

/// What the Engine of a Call asks for. Nothing here may wait: the answers come later, as [`Input`]. A test brings its own.
pub trait Parts {
    fn time(&self) -> SystemTime;
    /// Records the microphone, and this app when there is one. Gives the moment that every place in [`Input::Sound`] counts
    /// from, on the clock of the [`Gate`](super::Gate). [`Input::Stopped`] comes after the last of it. Both get this
    /// number.
    fn record(&mut self, call: u64, app: Option<&str>) -> Result<u64, steno_mac::Error>;
    /// Ends it at this moment, which can be a little ago.
    fn stop_recording(&mut self, at: u64);
    fn is_open(&self, app: &str) -> bool;

    /// The microphone from the disk without what the app played meanwhile. Both begin at the same moment.
    fn clear_again(&self, microphone: &[f32], app: &[f32]) -> Vec<f32>;
    /// Whether the model is there that hears who is who.
    fn tells_people_apart(&self) -> bool;
    /// Starts a stream of the speech models for a Source of this Call. `is_several` asks who is who in it.
    fn listen(&mut self, stream: u64, source: (CallId, SourceId), is_several: bool, from: u64);
    fn hear(&mut self, stream: u64, samples: &[f32]);
    /// [`Input::Ended`] comes after its last words.
    fn finish(&mut self, stream: u64);
    /// Stops this stream without its last words.
    fn forget(&mut self, stream: u64);
    /// What the speech models tell, when it is about a stream of these.
    fn speech(&mut self, event: steno_speech::Event) -> Option<Input>;

    /// The English name of the language that this text is in, when that is clear.
    fn language(&mut self, text: &str) -> Option<String>;
    /// Gives [`Input::Cleaned`].
    fn clean(&mut self, ask: u64, prompt: String);
    /// Gives [`Input::Answered`]. Everything private is hidden in it already when the model isn't on this Mac.
    fn ask(&mut self, ask: u64, model: &TextModel, question: Question);
    /// Stops the answer to any of the two.
    fn stop(&mut self, ask: u64);
    /// What is asked already still gets its answer from the server of before.
    fn use_servers(&mut self, servers: Vec<String>);
    /// For the streams from now on.
    fn use_speech(&mut self, model: PathBuf);

    fn pressure(&self) -> Pressure;
    fn show(&mut self, update: Update);
}

/// How short macOS is of memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pressure {
    #[default]
    None,
    Some,
    Much,
}

/// Where a text model is.
#[derive(Clone, Debug, PartialEq)]
pub enum TextModel {
    /// A GGUF file, for a llama server on this Mac. No other one gets text of a Call, see [`servers`](super::mac::servers).
    Local(PathBuf),
    /// The owner's own Claude Code or Codex.
    ClaudeCode,
    Codex,
    /// The owner's own model at a service, with its key.
    Cloud(Cloud, Secret),
}

impl TextModel {
    /// The owner's own coding agent, which can read files.
    pub fn is_harness(&self) -> bool {
        matches!(self, Self::ClaudeCode | Self::Codex)
    }

    /// Whether the text goes to a service. Then private details are hidden first.
    pub fn is_elsewhere(&self) -> bool {
        !matches!(self, Self::Local(_))
    }
}

pub struct Question {
    pub system: String,
    pub text: String,
    /// The JSON schema of the answer. `None` when the answer is Markdown.
    pub schema: Option<Value>,
    pub max_tokens: u32,
    /// A folder that the model may read for this, when it is a Harness.
    pub project: Option<PathBuf>,
}

pub struct Answer {
    pub text: String,
    /// The model reached the longest answer that it was allowed to give.
    pub is_cut_off: bool,
    /// It was made without the folder, because that couldn't be read.
    pub misses_project: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The question doesn't fit the model, so a shorter one may work.
    TooLong,
    /// The service or the agent doesn't know who asks.
    SignIn,
    /// No credit, or too many questions.
    Limit,
    NoConnection,
    NoModel,
    Other,
}

impl Failure {
    /// One sentence for the owner, or nothing when only another try can help.
    pub fn why(self) -> &'static str {
        match self {
            Self::SignIn => "The key or the sign-in isn't accepted",
            Self::Limit => "There is no credit left, or the limit is reached",
            Self::NoConnection => "There is no connection to the model",
            Self::NoModel => "The model doesn't exist there",
            Self::TooLong | Self::Other => "",
        }
    }
}

/// What the owner set, as far as a Call needs it.
#[derive(Clone, Default, PartialEq)]
pub struct Settings {
    /// This Mac's memory in GB.
    pub memory: u64,
    pub lists: WordLists,
    pub cleans: bool,
    pub reminds: bool,
    /// The model that writes down what people say.
    pub speech: PathBuf,
    pub notes: Option<TextModel>,
    /// The llama servers on this Mac to look at before Steno starts its own.
    pub servers: Vec<String>,
    pub drafts: Option<TextModel>,
    pub hides: Vec<Kind>,
    /// Where the owner is, as ISO codes. Numbers and addresses look different in each.
    pub countries: Vec<String>,
    /// Where every Call goes as a Markdown file.
    pub folder: Option<PathBuf>,
}

/// What changed for the window, the menu and Home.
pub enum Update {
    Page(CallId, Change),
    Now(Option<Now>),
    /// Whether a Call or its Notes need the memory that Tab has.
    NeedsMemory(bool),
    /// A Call was added, or changed in what Home shows of it.
    Saved(CallId),
    /// The owner wanted a Call, and there is none.
    NotStarted(steno_store::Error),
    /// The owner quit, and the disk doesn't take the last of this Call. Steno goes once it does, or when the owner gives
    /// that up.
    Unsaved(CallId),
    /// Everything is finished, so the app can go.
    Left,
}

/// The Call that runs, for the menu bar.
#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub id: CallId,
    pub title: String,
    pub started_at: SystemTime,
    pub phase: Phase,
    pub muted_by: Option<MutedBy>,
    pub offers_mute: bool,
}

/// What the owner does in the window or the menu.
#[derive(Clone, Debug)]
pub enum Wish {
    /// Records the microphone, and this app too when there is one: its bundle ID and its name.
    Start(Option<(String, String)>),
    Stop,
    Mute(bool),
    Reminded,
    /// Shows a Call, and lets go of it.
    Open(CallId),
    /// The same at a moment, such as one that a search found.
    OpenAt(CallId, steno_core::transcript::TurnId),
    Close(CallId),
    Title(CallId, String),
    /// Lets the documents of this Call read a folder, or takes that back.
    SetProject(CallId, Option<PathBuf>),
    Name(CallId, steno_core::transcript::SpeakerId, String),
    /// Says that the first Speaker is the same person as the second.
    Join(CallId, steno_core::transcript::SpeakerId, steno_core::transcript::SpeakerId),
    Split(CallId, steno_core::transcript::SpeakerId),
    AddNote(CallId, steno_notes::Kind, String),
    EditNote(CallId, Box<steno_notes::Line>),
    RemoveNote(CallId, steno_notes::LineId),
    /// Makes a document, from the owner's words for it.
    Draft(CallId, String),
    EditDraft(CallId, String, String),
    /// Draws a whiteboard, from the owner's words for it.
    Board(CallId, String),
    /// What the owner did on the whiteboard with this name.
    EditBoard(CallId, String, Box<Step>),
    /// They begin to write in a document, or in the thing with this id on a whiteboard.
    Begin(CallId, String, String),
    /// They are done with that.
    End(CallId, String),
    /// They hold these things on it with the mouse, until this comes with nothing.
    HoldBoard(CallId, String, Vec<String>),
    /// Lets a model go on with it after a failure.
    DraftAgain(CallId, String),
    /// Opens T3 Code with the text of this document.
    OpenInT3Code(CallId, String),
    DeleteDraft(CallId, String),
    /// Undoes that.
    KeepDraft(CallId, Box<Paper>),
}

impl From<Wish> for Input {
    fn from(wish: Wish) -> Self {
        Self::Wish(wish)
    }
}
