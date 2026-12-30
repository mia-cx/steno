//! Asks text models something. A question goes in, and a [`Reply`] comes back piece by piece.
//!
//! - [`Model`] is a model that only writes text: on a llama server, at Anthropic, or anywhere that speaks OpenAI's
//!   protocol.
//! - [`Harness`] is the installed Claude Code or Codex. It reads one folder and writes drafts in another.
//! - [`T3`] is a running T3 Code, which gets a thread of its own.
//!
//! **Hide private details first.** This crate sends what it gets. The caller passes everything that leaves the computer
//! through `steno-redact` before it comes here: prompts, transcripts, and the files in the folders of a Harness.
//!
//! Nothing here logs, and an [`Error`] never repeats a key, a prompt or an answer. The types that hold them have no
//! `Debug`, so they can't end up in a log by accident either.
//!
//! Everything runs on the caller's Tokio runtime.

mod anthropic;
mod claude;
mod codex;
mod error;
mod harness;
mod http;
mod llama;
mod model;
mod openai;
mod process;
mod reply;
mod t3;
mod tools;

pub use error::Error;
pub use harness::{Harness, Task};
pub use http::on_this_computer;
pub use llama::{Llama, RUNNING};
pub use model::{ANTHROPIC, Message, Model, Prompt, Request, Role};
pub use reply::{Answer, Event, Question, Reply};
pub use t3::{Mode, T3, T3Model, T3Project, T3Task, T3Thread};
pub use tools::Tools;

use std::time::Duration;

/// How long anything may stay silent before it counts as hung. Long, because a model can think for minutes, and the
/// owner can always stop it sooner.
const SILENCE: Duration = Duration::from_secs(600);

/// What this program calls itself where a protocol asks for a name. Services don't need to know which app it is.
const CLIENT_NAME: &str = "local-app";
