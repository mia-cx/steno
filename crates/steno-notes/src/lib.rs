//! What a text model gets to see of a Call, and what happens with its answer.
//!
//! The turns of a [`Call`], the time and answers go in. [`Request`]s come out, and the [`Notes`], [`Draft`]s and
//! [`Whiteboard`]s change:
//!
//! 1. While people talk, the app calls [`Notes::during`] whenever a turn is finished. When there is a request, it asks
//!    the model, and gives the answer to [`Notes::take`].
//! 2. When the transcript is complete, it does the same with [`Notes::after`] until that returns nothing. This is the
//!    last pass. It reads what wasn't read yet, makes one line of all that say the same, and writes the title and the
//!    summary. It never reads a turn again, because that brings back what people had changed since.
//! 3. For an Artifact, it makes a [`Draft`] and does the same with [`Draft::next`], again until that returns nothing.
//!    After the Call, [`Draft::read_again`] starts the last pass over it. A [`Whiteboard`] works the same way, and so
//!    does a [`Sketch`], which takes its place on the drawing board of `steno-board`.
//!
//! One request runs at a time for the Notes, and one for each Artifact. The app may give up on a request whenever it wants:
//! what nobody answered is simply asked again. An answer that comes too late is refused with [`Error::Late`].
//!
//! Models make mistakes, so the rules that matter are kept here and not in the prompts: every line stands on turns that
//! the model was shown, later words win from earlier ones, and what the owner wrote stays as it is. Lines are only told
//! apart by their ids, and never compared by their words.
//!
//! The app hides private details in [`Request::text`]. For the Notes, it puts them back in the answer. An
//! Artifact takes the answer as it is, and the app puts them back in what it shows, see [`Draft::edit_shown`] and
//! [`Whiteboard::canvas`]. Nothing here logs. All three can be stored with serde, after every change, and go on from there
//! after a crash.

mod artifact;
mod call;
mod canvas;
mod draft;
mod notes;
mod sketch;
mod whiteboard;
mod words;

pub use call::{Call, Request, Said};
pub use draft::Draft;
pub use notes::{Kind, Line, LineId, Notes};
pub use sketch::Sketch;
pub use whiteboard::Whiteboard;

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
