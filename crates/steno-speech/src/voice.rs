use std::path::Path;

use transcribe_cpp::{Backend, VadSession};

use crate::{Result, load};

/// How likely it is that somebody talks, with Silero. Tells the pauses of one person, for
/// [`Pauses`](steno_core::pause::Pauses).
pub struct LiveVoice {
    session: VadSession,
    /// Where it began, or last started afresh.
    began: u64,
    /// How far it was given sound.
    heard: u64,
}

impl LiveVoice {
    /// How many samples each answer covers, 32 milliseconds.
    pub const STEP: u64 = 512;

    pub fn load(model: &Path, from: u64) -> Result<Self> {
        // It is so small that sending it to the graphics chip takes longer than running it.
        Ok(Self { session: load(model, Backend::Cpu)?.vad_session()?, began: from, heard: from })
    }

    /// Hears more audio, in pieces of any size. Gives where every step that is complete starts, and a number from 0 to 1.
    pub fn hear(&mut self, samples: &[f32]) -> Result<Vec<(u64, f32)>> {
        self.heard += samples.len() as u64;
        let heard = self.session.stream_feed(samples)?;
        let first = self.began + heard.first_frame as u64 * Self::STEP;
        Ok(heard
            .probs
            .into_iter()
            .enumerate()
            .map(|(index, chance)| (first + index as u64 * Self::STEP, chance))
            .collect())
    }

    /// Forgets everything that it heard up to now.
    pub fn start_afresh(&mut self) {
        self.session.stream_reset();
        self.began = self.heard;
    }
}
