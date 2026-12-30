//! What a text model gets to see of a Call, and what happens with its answer.
//!
//! The turns of a [`Call`], the time and answers go in. [`Request`]s come out, and the [`Notes`] and [`Draft`]s change:
//!
//! 1. While people talk, the app calls [`Notes::during`] whenever a turn is finished. When there is a request, it asks
//!    the model, and gives the answer to [`Notes::take`].
//! 2. When the transcript is complete, it does the same with [`Notes::after`] until that returns nothing. This is the
//!    last pass, and it also makes the title and the summary.
//! 3. For an Artifact, it makes a [`Draft`] and does the same with [`Draft::next`], again until that returns nothing.
//!    After the Call, [`Draft::read_again`] starts the last pass over it.
//!
//! One request runs at a time for the Notes, and one for each draft. The app may give up on a request whenever it wants:
//! what nobody answered is simply asked again. An answer that comes too late is refused with [`Error::Late`].
//!
//! Models make mistakes, so the rules that matter are kept here and not in the prompts: every line stands on turns that
//! the model was shown, later words win from earlier ones, and what the owner wrote stays as it is.
//!
//! The app hides private details in [`Request::text`] and puts them back in the answer. Nothing here logs. `Notes` and
//! `Draft` can be stored with serde, after every change, and go on from there after a crash.

mod call;
mod draft;
mod notes;
mod words;

pub use call::{Call, Request, Said};
pub use draft::Draft;
pub use notes::{Kind, Line, LineId, Notes};

/// Why an answer changed nothing. What it was about is asked again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The next request covers less, in case the answer was too long.
    #[error("the answer is not in the expected form")]
    Broken,
    /// Another answer came first.
    #[error("the answer came too late")]
    Late,
}

pub type Result<T> = std::result::Result<T, Error>;
