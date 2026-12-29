//! What Tab suggests, from the text around the cursor to a cleaned suggestion.
//!
//! [`Tab`] follows one text field. Keys and what the app reads from the field go in. The suggestion to show, questions
//! for a text model and things to learn come out:
//!
//! 1. The app gives every key to [`Tab::key`], and reads the field a few times per second for [`Tab::read`]. Where the
//!    system gives no keys, it sets [`Tab::reads_only`], and also reads whenever the field says that it changed.
//! 2. When there is a [`Question`], the app waits [`PAUSE`], reads the field once more, and goes on if
//!    [`Tab::wants`] still says yes. It builds the text for the model with [`prompt`]. That read may not be skipped:
//!    it keeps letters typed into a password field away from the model.
//! 3. While the answer streams in, each longer version goes through [`clean`] into [`Tab::answer`].
//! 4. [`Tab::suggestion`] is what to show now. [`Tab::take_word`] and [`Tab::take_all`] give the text to insert. If
//!    that fails, the app calls [`Tab::write_failed`].
//! 5. If the owner allows learning, the app stores everything [`Learned`], and gives its passages to [`Tab::words`].
//!    Nothing is learned until a read has shown it in the field.
//!
//! This crate reads no files, no clock and no network. Times come in as [`Time`].

mod apps;
mod clean;
mod field;
mod history;
mod prompt;
mod space;
mod tab;
mod text;
mod voice;
mod words;

pub use apps::{AppRules, SeenApp};
pub use clean::{MAX_TOKENS, MAX_WORDS, Style, clean};
pub use field::{Field, Kind, Place, Role, field_kind};
pub use history::{By, Edit, Ending, Episode, How, Learned, Passage, recent, similar};
pub use prompt::{Context, PromptSettings, SYSTEM, prompt};
pub use space::SpaceWidth;
pub use tab::{Focus, Key, PAUSE, Question, Step, Tab, Taken};
pub use voice::describe_voice;
pub use words::{KnownWord, WordModel};

/// Seconds since the start of 1970.
pub type Time = f64;
