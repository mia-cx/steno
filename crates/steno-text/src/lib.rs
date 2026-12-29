//! Asks text models something. A question goes in, and a [`Reply`] comes back piece by piece.
//!
//! - [`Model`] is a model that only writes text: on a llama server, at Anthropic, or anywhere that speaks OpenAI's
//!   protocol.
//!
//! **Hide private details first.** This crate sends what it gets. The caller passes everything that leaves the computer
//! through `steno-redact` before it comes here: prompts, transcripts.
//!
//! Nothing here logs, and an [`Error`] never repeats a key, a prompt or an answer. The types that hold them have no
//! `Debug`, so they can't end up in a log by accident either.
//!
//! Everything runs on the caller's Tokio runtime.

mod anthropic;
mod error;
mod http;
mod llama;
mod model;
mod openai;
mod reply;
mod tools;

pub use error::Error;
pub use llama::{Llama, RUNNING};
pub use model::{ANTHROPIC, Message, Model, Prompt, Request, Role};
pub use reply::{Answer, Event, Question, Reply};
pub use tools::Tools;

use std::time::Duration;

/// How long anything may stay silent before it counts as hung. Long, because a model can think for minutes, and the
/// owner can always stop it sooner.
const SILENCE: Duration = Duration::from_secs(600);

