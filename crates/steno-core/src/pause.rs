//! Hears when one person pauses, so that the words model can start afresh.

/// Below this chance of a voice it counts as silence.
const QUIET: f32 = 0.35;
/// Seconds without a voice after which the words model starts afresh.
const PAUSE: f64 = 0.75;

/// Decides when to restart the words model. Without that, the model loses the first words when the language changes and
/// sticks the rest to the sentence before. Use it for one person near the microphone only: people further away count as
/// a pause, and then a restart loses more words than it saves.
#[derive(Debug, Default)]
pub struct Pauses {
    silence: f64,
    has_spoken: bool,
}

impl Pauses {
    /// Hears how likely it is that somebody talks in the next few `seconds` of audio. Returns true once per pause, when it
    /// has lasted long enough. Then take the last words out of the words model, reset it, and call
    /// [`Turns::restart_words`](crate::turns::Turns::restart_words).
    pub fn hear(&mut self, voice: f32, seconds: f64) -> bool {
        if voice >= QUIET {
            *self = Self { silence: 0.0, has_spoken: true };
            return false;
        }
        self.silence += seconds;
        let is_pause = self.has_spoken && self.silence >= PAUSE;
        if is_pause {
            self.has_spoken = false;
        }
        is_pause
    }
}
