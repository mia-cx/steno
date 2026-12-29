//! The bridge between the iPhone app and the shared crates. Rust decides and Swift does.
//!
//! [`Steno`] is everything that is remembered, and a [`Recording`] is one Memo or Call from its first sound to its cleaned
//! text. Swift appends what the microphone hears and does nothing else with it. Then it asks [`Recording::next_step`] what
//! to do, gives that sound to the model that the [`Step`] names, and tells what the model said. All sound comes back out of
//! the encrypted store. So a model that still loads, one that failed and an app that iOS ended all go the same way.

mod cleaning;
mod hearing;
mod recording;
mod steno;

use std::sync::{Mutex, MutexGuard, PoisonError};

pub use hearing::{Step, Token};
pub use recording::{Heard, Line, Recording};
pub use steno::{Call, Entry, KeyError, KeyStore, Memo, Pair, Steno, WordLists};
pub use steno_store::{Delivery, Destination};

uniffi::setup_scaffolding!();

/// What the app can tell its owner apart. No message holds what somebody said.
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum StenoError {
    #[error("the key of the database is not on this iPhone")]
    KeyMissing,
    /// Also until the first unlock after the iPhone starts.
    #[error("the key of the database can't be read now")]
    KeyLocked,
    #[error("the disk is full")]
    DiskFull,
    #[error("a Call is still running")]
    CallIsRunning,
    #[error("it doesn't exist, or not any more")]
    NotFound,
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, StenoError>;

impl From<steno_store::Error> for StenoError {
    fn from(error: steno_store::Error) -> Self {
        match error {
            steno_store::Error::KeyMissing | steno_store::Error::KeyWrong => Self::KeyMissing,
            steno_store::Error::KeyLocked(_) => Self::KeyLocked,
            steno_store::Error::DiskFull => Self::DiskFull,
            steno_store::Error::CallIsRunning => Self::CallIsRunning,
            steno_store::Error::NotFound => Self::NotFound,
            other => Self::Other(other.to_string()),
        }
    }
}

/// For the system prompt of the model that cleans.
#[uniffi::export]
pub fn cleaning_instructions() -> String {
    steno_core::clean::INSTRUCTIONS.into()
}

/// A panic in one call says nothing about the next one: everything that matters is in the store.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
