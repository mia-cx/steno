//! Where the sound of a dictation is cut, so that finished parts can become text while somebody still talks.

use std::ops::Range;

use crate::SAMPLE_RATE;

const SECOND: u64 = SAMPLE_RATE as u64;
/// Without a pause a piece ends after this long. The numbers are in `docs/research/talk.md`.
const LONGEST: u64 = 30 * SECOND;
/// The cut then comes at the quietest moment after this much of it.
const SOONEST: u64 = 20 * SECOND;
/// How loud it is gets remembered for each of these.
const STEP: u64 = SECOND / 10;
/// Shorter sound at the end holds no word, and a model refuses it.
const SHORTEST: u64 = STEP;
/// A gap between two words is at least this many steps.
const GAP: usize = 2;

/// Cuts at pauses, and at a quiet moment when no pause comes. Moments count from the start of the sound.
#[derive(Debug, Default)]
pub struct Cutter {
    /// Where the piece that still grows began, and how far the sound goes.
    from: u64,
    until: u64,
    /// The energy of each whole step since `from`, and of the one that isn't whole yet.
    steps: Vec<f32>,
    step: f32,
    in_step: u64,
}

impl Cutter {
    /// Where the sound ends that this has heard.
    pub fn heard(&self) -> u64 {
        self.until
    }

    /// Hears the next sound. Gives a piece when the one that grows became too long.
    pub fn hear(&mut self, samples: &[f32]) -> Option<Range<u64>> {
        for sample in samples {
            self.step += sample * sample;
            self.in_step += 1;
            if self.in_step == STEP {
                self.steps.push(self.step);
                (self.step, self.in_step) = (0., 0);
            }
        }
        self.until += samples.len() as u64;
        if self.until - self.from < LONGEST {
            return None;
        }
        let first = (SOONEST / STEP) as usize;
        let loudness = |start: &usize| self.steps[*start..start + GAP].iter().sum::<f32>();
        let quietest = (first..=self.steps.len() - GAP).min_by(|a, b| loudness(a).total_cmp(&loudness(b)));
        let quietest = quietest.expect("it heard more than the soonest");
        self.cut(self.from + (quietest as u64 * 2 + GAP as u64) * STEP / 2)
    }

    /// Cuts at this moment, if there is any sound between the last cut and there.
    pub fn cut(&mut self, at: u64) -> Option<Range<u64>> {
        let at = at.min(self.until);
        if at <= self.from {
            return None;
        }
        let piece = self.from..at;
        // Steps start at a cut, so one that falls inside a step makes the rest of the row a bit off. That is at most
        // 0.1 seconds, in a search for a moment between two words.
        self.steps.drain(..(((at - self.from) / STEP) as usize).min(self.steps.len()));
        self.from = at;
        Some(piece)
    }

    /// Ends the last piece here, if it is long enough for a word.
    pub fn finish(&mut self) -> Option<Range<u64>> {
        self.cut(self.until).filter(|piece| piece.end - piece.start >= SHORTEST)
    }
}
