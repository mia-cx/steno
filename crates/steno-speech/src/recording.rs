use std::path::Path;

use steno_core::transcript::Token;
use transcribe_cpp::{Backend, Feature, Model, RunOptions, Session};

use crate::{Result, load, words::samples};

/// Turns a whole recording into words, with any model that transcribe.cpp runs.
pub struct RecordingModel {
    session: Session,
}

impl RecordingModel {
    pub fn load(model: &Path) -> Result<Self> {
        Self::new(load(model, Backend::Auto)?)
    }

    pub(crate) fn new(model: Model) -> Result<Self> {
        Ok(Self { session: model.session()? })
    }

    /// Whether [`transcribe`](Self::transcribe) uses its `terms`.
    pub fn takes_terms(&self) -> bool {
        self.session.model().supports(Feature::Vocabulary)
    }

    /// Every token is a whole word. `terms` are names and words to recognise, most important first. Without a
    /// `language` the model finds out by itself, if it can.
    pub fn transcribe(&mut self, samples: &[f32], language: Option<&str>, terms: &[String]) -> Result<Vec<Token>> {
        let vocabulary = if self.takes_terms() { terms.to_vec() } else { Vec::new() };
        let options = RunOptions { language: language.map(Into::into), vocabulary, ..Default::default() };
        let heard = self.session.run(samples, &options)?;
        if heard.words.is_empty() {
            return Ok(heard.segments.iter().flat_map(|part| spread(&part.text, part.t0_ms, part.t1_ms)).collect());
        }
        Ok(heard.words.iter().map(|word| timed(&word.text, word.t0_ms, word.t1_ms)).collect())
    }
}

/// Some models only time whole sentences. Longer words then get more of that time.
fn spread(text: &str, start: i64, end: i64) -> Vec<Token> {
    let letters = |text: &str| text.chars().filter(|letter| !letter.is_whitespace()).count() as i64;
    let all = letters(text).max(1);
    let mut before = 0;
    text.split_whitespace()
        .map(|word| {
            let from = start + (end - start) * before / all;
            before += letters(word);
            timed(word, from, start + (end - start) * before / all)
        })
        .collect()
}

fn timed(word: &str, start: i64, end: i64) -> Token {
    Token { text: format!(" {}", word.trim()), start: samples(start), end: samples(end) }
}
