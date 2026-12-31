use std::path::Path;

use steno_core::{SAMPLE_RATE, transcript::Token};

use crate::{RecordingModel, Result, Words, recording::quietest};

const SECOND: u64 = SAMPLE_RATE as u64;
/// A piece ends when nobody talked for this long,
const PAUSE: u64 = SECOND * 7 / 10;
/// or at the quietest moment, when that doesn't come for this long.
const LONGEST: u64 = 15 * SECOND;
/// How much of the silence around a piece the model hears too.
const EDGE: u64 = SECOND * 35 / 100;

/// Live words from a model that can't listen: it gets a piece whenever somebody has finished talking.
pub(crate) struct Pieces {
    model: RecordingModel,
    spoken: Vec<String>,
    terms: Vec<String>,
    /// Sound that the model didn't hear yet, and where it begins.
    sound: Vec<f32>,
    began: u64,
    /// Where voices in it start and end.
    voices: Option<(u64, u64)>,
}

impl Pieces {
    pub fn load(model: &Path, spoken: &[String], terms: &[String], from: u64) -> Result<Self> {
        let model = RecordingModel::load(model)?;
        Ok(Self { model, spoken: spoken.into(), terms: terms.into(), sound: Vec::new(), began: from, voices: None })
    }

    /// Where the sound begins that has no words yet.
    pub fn began(&self) -> u64 {
        self.began
    }

    pub fn hear(&mut self, samples: &[f32]) {
        self.sound.extend_from_slice(samples);
    }

    pub fn hear_voice(&mut self, start: u64, end: u64) {
        if end > self.began {
            let (first, last) = self.voices.unwrap_or((start.max(self.began), end));
            self.voices = Some((first.min(start.max(self.began)), last.max(end)));
        }
    }

    /// Gives the words of the piece that has ended, if any, now that all voices before `known` are heard.
    pub fn take(&mut self, known: u64) -> Result<Vec<Words>> {
        let waiting = known.saturating_sub(self.began);
        let end = match self.voices {
            Some((_, last)) if known >= last + PAUSE => last + EDGE,
            _ if waiting < LONGEST => return Ok(Vec::new()),
            Some(_) => self.began + quietest(&self.sound[..waiting as usize]) as u64,
            None => known - EDGE,
        };
        self.end(end)
    }

    /// Ends the piece here.
    pub fn end(&mut self, end: u64) -> Result<Vec<Words>> {
        let began = std::mem::replace(&mut self.began, end);
        let sound: Vec<f32> = self.sound.drain(..(end - began) as usize).collect();
        let mut words = Vec::new();
        if let Some((first, last)) = self.voices.take() {
            let from = first.saturating_sub(EDGE).max(began);
            let new = self.model.transcribe(&sound[(from - began) as usize..], &self.spoken, &self.terms, None)?;
            let moved = |word: Token| Token { start: from + word.start, end: from + word.end, ..word };
            words.push(Words::Heard(new.into_iter().map(moved).collect()));
            self.voices = (last > end).then_some((end, last));
        }
        words.push(Words::StartedAfresh { at: end, heard_from: end });
        Ok(words)
    }
}
