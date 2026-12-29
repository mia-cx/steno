//! What Tab suggests, from the text around the cursor to a cleaned suggestion.
//!
//! This crate reads no files, no clock and no network. Times come in as [`Time`].

mod apps;
mod field;
mod space;

pub use apps::{AppRules, SeenApp};
pub use field::{Field, Kind, Place, Role, field_kind};
pub use space::SpaceWidth;

/// Seconds since the start of 1970.
pub type Time = f64;
