//! Everything that only macOS can do for Steno: other apps' text fields, shortcuts, the clipboard, permissions, the
//! microphone, both sides of a call, Apple's own language model, and Tab's grey text on the screen. It logs nothing.
//!
//! Questions to other apps can take a moment, so ask them off the main thread. The clipboard and the keyboard layout
//! belong to the main thread, and [`Destination::insert`] goes there by itself. That thread has to run its event loop.

mod accept;
pub mod apple_model;
mod ax;
pub mod call;
mod clipboard;
mod event;
mod field;
mod ghost;
mod globe;
mod hold;
mod insert;
mod key;
mod keys;
pub mod microphone;
mod notices;
pub mod pdf;
pub mod permissions;
mod private;
mod record;
mod screen;
mod shortcuts;
mod sound;
mod suggestion;

#[doc(hidden)]
pub use accept::Keys;
pub use accept::Take;
#[doc(hidden)]
pub use field::Hands;
#[doc(hidden)]
pub use field::stretch;
pub use field::{App, Around, Caret, Destination, Refusal, Role, WebCursor, Writing};
pub use globe::GlobeUse;
pub use hold::HoldPress;
pub use insert::{Insertion, Permit, Trace};
pub use key::{HoldKey, Shortcut};
#[doc(hidden)]
pub use keys::{paste_events, printed};
pub use notices::FieldWatch;
pub use private::is_private;
pub use record::{OnRecorded, Owner, Recorded, Recording, WrongKey};
pub use screen::Line;
pub use shortcuts::{Press, Shortcuts};
pub use suggestion::{Suggestion, Taken};

/// What went wrong in macOS. It never holds text, or the name of an app or a window.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Steno may not use the microphone")]
    NoMicrophonePermission,
    #[error("Steno may not record what apps play")]
    NoAppSoundPermission,
    #[error("recording an app needs macOS 15")]
    NeedsMacOs15,
    #[error("another app uses this shortcut")]
    ShortcutTaken,
    #[error("this shortcut can't be used: {0}")]
    BadShortcut(String),
    #[error("the answer was stopped")]
    Stopped,
    #[error("Apple's model is busy, so try again later")]
    ModelBusy,
    #[error("the text is too long for Apple's model")]
    TooLong,
    #[error("Apple's model doesn't answer this text or this language")]
    WontAnswer,
    #[error("Apple's model failed")]
    ModelFailed,
    #[error("macOS could not {doing} (error {code})")]
    Os { doing: &'static str, code: i32 },
}
