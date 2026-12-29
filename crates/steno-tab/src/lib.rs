//! What Tab suggests, from the text around the cursor to a cleaned suggestion.
//!
//! This crate reads no files, no clock and no network. Times come in as [`Time`].

mod apps;
mod clean;
mod field;
mod history;
mod prompt;
mod space;
mod text;
mod voice;

pub use apps::{AppRules, SeenApp};
pub use clean::{MAX_TOKENS, MAX_WORDS, Style, clean};
pub use field::{Field, Kind, Place, Role, field_kind};
pub use history::{By, Edit, Ending, Episode, How, Learned, Passage, recent, similar};
pub use prompt::{Context, PromptSettings, SYSTEM, prompt};
pub use space::SpaceWidth;
pub use voice::describe_voice;

/// Seconds since the start of 1970.
pub type Time = f64;
