use std::path::Path;

use steno_core::{SAMPLE_RATE, transcript::Token};
use transcribe_cpp::{Backend, Model, RunOptions, Session};

use crate::{LiveVoice, Result, abilities::Abilities, load, words::samples};

/// From this chance on, somebody may talk. It is low, because a word that nobody said is better than a lost sentence.
const VOICE: f32 = 0.2;
/// A part that a model fails on is tried again in two halves, down to this length.
const SHORTEST: usize = 4 * SAMPLE_RATE as usize;
/// The size of a step when looking for the quietest moment.
const STEP: usize = SAMPLE_RATE as usize / 10;

/// Turns a whole recording into words, with any model that transcribe.cpp runs.
pub struct RecordingModel {
    session: Session,
    pub(crate) abilities: Abilities,
}

impl RecordingModel {
    pub fn load(model: &Path) -> Result<Self> {
        Self::new(load(model, Backend::Auto)?)
    }

    pub(crate) fn new(model: Model) -> Result<Self> {
        Ok(Self { abilities: Abilities::of(&model)?, session: model.session()? })
    }

    /// Every token is a whole word. `spoken` are the languages of the owner, the likeliest first, for a model that can't
    /// find out by itself. `terms` are names and words to recognise, most important first, for a model that takes them.
    /// Some models write words where nobody talks, and `voice` keeps them from doing that.
    pub fn transcribe(
        &mut self,
        sound: &[f32],
        spoken: &[String],
        terms: &[String],
        voice: Option<&Path>,
    ) -> Result<Vec<Token>> {
        if let Some(voice) = voice.filter(|_| self.abilities.imagines_words)
            && !LiveVoice::load(voice, 0)?.hear(sound)?.iter().any(|(_, chance)| *chance >= VOICE)
        {
            return Ok(Vec::new());
        }
        let vocabulary = if self.abilities.takes_terms { terms.to_vec() } else { Vec::new() };
        let options = RunOptions { language: self.abilities.language(spoken), vocabulary, ..Default::default() };
        let mut words = Vec::new();
        self.hear(sound, 0, &options, &mut words)?;
        Ok(words)
    }

    /// Hears a part that begins at `from`. What is too long, or what the model fails on, goes in two halves.
    fn hear(&mut self, sound: &[f32], from: u64, options: &RunOptions, words: &mut Vec<Token>) -> Result<()> {
        let is_short = self.abilities.longest.is_none_or(|longest| sound.len() as u64 <= longest);
        let error = if is_short {
            match self.session.run(sound, options) {
                Ok(heard) => {
                    let end = sound.len() as u64;
                    let timed =
                        heard.words.iter().map(|word| timed(&word.text, samples(word.t0_ms), samples(word.t1_ms)));
                    let new: Vec<Token> = if heard.words.is_empty() {
                        let parts = heard.segments.iter().filter(|part| part.text.contains(char::is_alphanumeric));
                        // Some models don't time anything, and give 0 for it.
                        let until = |t1_ms| if t1_ms > 0 { samples(t1_ms).min(end) } else { end };
                        parts.flat_map(|part| spread(&part.text, samples(part.t0_ms), until(part.t1_ms))).collect()
                    } else {
                        timed.collect()
                    };
                    let moved = |word: Token| Token { start: from + word.start, end: from + word.end, ..word };
                    words.extend(new.into_iter().map(moved));
                    return Ok(());
                }
                Err(error) => Some(error),
            }
        } else {
            None
        };
        if let Some(error) = error.filter(|_| sound.len() < 2 * SHORTEST) {
            return Err(error.into());
        }
        let (first, second) = sound.split_at(quietest(sound));
        self.hear(first, from, options, words)?;
        self.hear(second, from + first.len() as u64, options, words)
    }
}

/// Where it is quietest in the middle half of this sound, so that no word is cut in two.
pub(crate) fn quietest(sound: &[f32]) -> usize {
    let (steps, _) = sound.as_chunks::<STEP>();
    let loudness: Vec<f32> = steps.iter().map(|step| step.iter().map(|sample| sample * sample).sum()).collect();
    let middle = loudness.len() / 4..loudness.len() * 3 / 4;
    let quietest = middle.min_by(|a, b| loudness[*a].total_cmp(&loudness[*b]));
    quietest.map_or(sound.len() / 2, |step| step * STEP + STEP / 2)
}

/// Some models only time whole sentences. Longer words then get more of that time.
fn spread(text: &str, start: u64, end: u64) -> Vec<Token> {
    let letters = |text: &str| text.chars().filter(|letter| !letter.is_whitespace()).count() as u64;
    let (all, length) = (letters(text).max(1), end.saturating_sub(start));
    let mut before = 0;
    text.split_whitespace()
        .map(|word| {
            let from = start + length * before / all;
            before += letters(word);
            timed(word, from, start + length * before / all)
        })
        .collect()
}

fn timed(word: &str, start: u64, end: u64) -> Token {
    Token { text: format!(" {}", word.trim()), start, end }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_part_is_cut_where_it_is_quietest() {
        let mut sound = vec![0.5; 40 * STEP];
        // Quieter at the very start, but a cut there would help nobody.
        sound[..STEP].fill(0.);
        sound[25 * STEP..26 * STEP].fill(0.01);
        assert_eq!(quietest(&sound), 25 * STEP + STEP / 2);
        assert_eq!(quietest(&sound[..STEP]), STEP / 2);
    }

    #[test]
    fn words_without_times_share_the_time_of_their_part() {
        let words = spread("we meet again", 1_000, 2_100);
        let times: Vec<_> = words.iter().map(|word| (word.text.as_str(), word.start, word.end)).collect();
        assert_eq!(times, [(" we", 1_000, 1_200), (" meet", 1_200, 1_600), (" again", 1_600, 2_100)]);
    }
}
