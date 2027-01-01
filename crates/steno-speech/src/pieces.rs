use std::path::Path;

use steno_core::{SAMPLE_RATE, transcript::Token};

use crate::{RecordingModel, Result, Words, recording::quietest};

const SECOND: u64 = SAMPLE_RATE as u64;
/// A piece ends when nobody talked for this long,
const PAUSE: u64 = SECOND * 7 / 10;
/// or at the quietest moment, when that doesn't come for this long. Longer ones have fewer wrong words, and come later. The
/// numbers are in `docs/research/speech-on-the-mac.md`.
const LONGEST: u64 = 8 * SECOND;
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

    /// The end of the sound that it has. The listener can have more, which comes in the next steps.
    pub fn heard(&self) -> u64 {
        self.began + self.sound.len() as u64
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
        ends(&self.sound, self.began, self.voices, known).map_or(Ok(Vec::new()), |end| self.end(end))
    }

    /// Ends the piece here, in a silence or at the end of the sound.
    pub fn end(&mut self, end: u64) -> Result<Vec<Words>> {
        let began = std::mem::replace(&mut self.began, end);
        let sound: Vec<f32> = self.sound.drain(..(end - began) as usize).collect();
        let mut words = Vec::new();
        // No word fits in less than the edge of a piece, and a model can fail on that.
        if let Some((first, last)) = self.voices.take().filter(|_| end - began > EDGE) {
            let from = first.saturating_sub(EDGE).max(began);
            let new = self.model.transcribe(&sound[(from - began) as usize..], &self.spoken, &self.terms, None)?;
            let later = from + self.model.abilities.early;
            let moved = |word: Token| Token { start: later + word.start, end: later + word.end, ..word };
            words.push(Words::Heard(new.into_iter().map(moved).collect()));
            self.voices = (last > end).then_some((end, last));
        }
        words.push(Words::StartedAfresh { at: end, heard_from: end });
        Ok(words)
    }
}

/// Where the piece that began at `began` ends, when it has.
fn ends(sound: &[f32], began: u64, voices: Option<(u64, u64)>, known: u64) -> Option<u64> {
    let place = |moment: u64| (moment - began) as usize;
    match voices {
        Some((_, last)) if known >= last + PAUSE => Some(last + EDGE),
        Some((first, _)) if known >= first + LONGEST => {
            Some(first + quietest(&sound[place(first)..place(known)]) as u64)
        }
        // So that a crash doesn't bring back all of a long silence.
        None if known >= began + LONGEST => Some(known - EDGE),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_ends_in_a_pause_or_where_a_long_one_is_quietest() {
        let mut sound = vec![0.5; 20 * SECOND as usize];
        sound[9 * SECOND as usize..][..SECOND as usize / 10].fill(0.);
        let (began, at) = (100 * SECOND, |tenths: u64| 100 * SECOND + tenths * SECOND / 10);
        let end = |voices: Option<(u64, u64)>, known| {
            ends(&sound, began, voices.map(|(from, to)| (at(from), at(to))), at(known))
        };
        assert_eq!(end(Some((10, 40)), 46), None, "somebody can still go on");
        assert_eq!(end(Some((10, 40)), 47), Some(at(40) + EDGE));
        // The silence before the first voice doesn't count.
        assert_eq!(end(Some((60, 139)), 139), None);
        assert_eq!(end(Some((60, 140)), 140), Some(at(90) + SECOND / 20));
        assert_eq!((end(None, 79), end(None, 80)), (None, Some(at(80) - EDGE)));
    }
}
