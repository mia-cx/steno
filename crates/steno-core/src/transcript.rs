//! Words with their times, and the turns they make.

use serde::{Deserialize, Serialize};

/// One word as the speech model heard it. Times are seconds from the start of the recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

/// A Speaker within one Call, counted from 0 in the order they were first heard. Names live beside the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SpeakerId(pub u32);

/// What one Speaker said until somebody else spoke. The Raw Transcript is a list of these, and is never rewritten.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    /// Its place in the transcript, from 0. Never changes, so the Cleaned Transcript and Notes can point to it.
    pub id: u32,
    pub speaker: SpeakerId,
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Everything heard so far.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    /// Only the last turn can still grow.
    pub turns: Vec<Turn>,
    /// Words that are heard but can still change, or whose Speaker isn't known yet. Shown in grey.
    pub pending: String,
}
