use std::path::Path;

use transcribe_cpp::{Backend, VadSession};

use crate::{Result, load};

/// How likely it is that somebody talks, with Silero. Tells the pauses of one person, for
/// [`Pauses`](steno_core::pause::Pauses).
pub struct LiveVoice {
    session: VadSession,
}

impl LiveVoice {
    /// How many samples each answer covers, 32 milliseconds.
    pub const STEP: u64 = 512;

    pub fn load(model: &Path) -> Result<Self> {
        // It is so small that sending it to the graphics chip takes longer than running it.
        Ok(Self { session: load(model, Backend::Cpu)?.vad_session()? })
    }

    /// Hears more audio, in pieces of any size, and gives a number from 0 to 1 for every step that is complete.
    pub fn hear(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
        Ok(self.session.stream_feed(samples)?.probs)
    }

    pub fn start_afresh(&mut self) {
        self.session.stream_reset();
    }
}
