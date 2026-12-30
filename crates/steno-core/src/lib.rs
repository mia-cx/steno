//! What every part of Steno shares. No I/O, no clock and nothing about one platform, so the iPhone app uses it too.

pub mod call;
pub mod clean;
pub mod pause;
mod sound;
pub mod talk;
pub mod transcript;
pub mod turns;
mod voices;
pub mod word_lists;

/// Every speech model hears mono audio at this rate, as `f32` samples from -1 to 1.
pub const SAMPLE_RATE: u32 = 16_000;
