use std::path::Path;

use self_cell::{MutBorrow, self_cell};
use steno_core::transcript::Activity;
use transcribe_cpp::{
    Backend, DiarizeExtension, DiarizeOptions, DiarizeSession, DiarizeStream, DiarizeUpdate,
    Nemotron3DiarDiarizeOptions, Nemotron3DiarPreset,
};

use crate::{Result, load, words::samples};

self_cell!(
    struct Listening {
        owner: MutBorrow<DiarizeSession>,
        #[not_covariant]
        dependent: DiarizeStream,
    }
);

/// Tells who talks when in live audio, with Nemotron 3 Diarization, for up to 8 people. It runs about a second behind.
pub struct LiveSpeakers {
    listening: Listening,
    from: u64,
    /// How many milliseconds after `from` were given out already.
    known: i64,
}

impl LiveSpeakers {
    /// The first audio is at `from`.
    pub fn load(model: &Path, from: u64) -> Result<Self> {
        let session = load(model, Backend::Auto)?.diarize_session()?;
        // The default waits 30 seconds.
        let preset = Some(Nemotron3DiarPreset::LowLatency);
        let family = Some(DiarizeExtension::Nemotron3Diar(Nemotron3DiarDiarizeOptions { preset }));
        let listening = Listening::try_new(MutBorrow::new(session), |session| {
            session.borrow_mut().stream(&DiarizeOptions { family })
        })?;
        Ok(Self { listening, from, known: 0 })
    }

    /// Hears more audio, in pieces of any size, and gives the voices up to the new [`known_until`](Self::known_until).
    ///
    /// The library only tells whether somebody talks, not how sure it is, so every level is 1. A voice that goes on is
    /// given in parts.
    pub fn hear(&mut self, samples: &[f32]) -> Result<Vec<Activity>> {
        let update = self.listening.with_dependent_mut(|_, stream| stream.feed(samples))?;
        Ok(self.take(&update))
    }

    /// Gives the voices up to the end of the audio.
    pub fn finish(&mut self) -> Result<Vec<Activity>> {
        let update = self.listening.with_dependent_mut(|_, stream| stream.flush())?;
        Ok(self.take(&update))
    }

    /// The moment before which no more voices come.
    pub fn known_until(&self) -> u64 {
        self.from + samples(self.known)
    }

    /// The library gives all voices since the start every time, so this leaves out what was given already.
    fn take(&mut self, update: &DiarizeUpdate) -> Vec<Activity> {
        let known = std::mem::replace(&mut self.known, update.processed_ms);
        let new = update.segments.iter().filter(|turn| turn.t1_ms > known);
        new.map(|turn| Activity {
            voice: turn.speaker_id as u32 - 1,
            start: self.from + samples(turn.t0_ms.max(known)),
            end: self.from + samples(turn.t1_ms),
            level: 1.0,
        })
        .collect()
    }
}
