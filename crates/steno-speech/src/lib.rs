//! Speech models on this machine: live words, who talks when, whole recordings, and getting the model files.
//!
//! The app uses a [`Client`], which runs the models in a helper program and survives its crashes. A [`Listener`] does the
//! same work for one stream inside this process.
//!
//! Everything hears mono audio at [`steno_core::SAMPLE_RATE`]. Nothing here logs what was said.

mod abilities;
mod attention;
mod client;
mod download;
mod helper;
mod listener;
pub mod message;
mod pieces;
mod recording;
mod sound;
mod speakers;
mod voice;
mod words;

pub use client::{Client, Event, Helper, JobId, Ready};
pub use download::{ModelFile, download};
pub use helper::serve;
pub use listener::{Beginning, Company, Heard, Listener, Settings};
pub use recording::RecordingModel;
pub use speakers::LiveSpeakers;
pub use voice::LiveVoice;
pub use words::{Delay, LiveWords, Words};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the speech model failed: {0}")]
    Model(#[from] transcribe_cpp::Error),
    #[error("the download failed: {0}")]
    Download(#[from] ureq::Error),
    #[error("{0}")]
    File(#[from] std::io::Error),
    #[error("this model can't listen live")]
    CantListen,
    #[error("the download was stopped")]
    Stopped,
    /// The file is deleted, so the next try starts from nothing.
    #[error("{0} arrived damaged")]
    Damaged(&'static str),
}

/// Loads a model without the library's own reports, which go to stderr and tell nothing that an [`Error`] doesn't.
fn load(path: &std::path::Path, backend: transcribe_cpp::Backend) -> Result<transcribe_cpp::Model> {
    transcribe_cpp::disable_logging();
    let options = transcribe_cpp::ModelOptions { backend, ..Default::default() };
    Ok(transcribe_cpp::Model::load_with(path, &options)?)
}
