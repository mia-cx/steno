//! The text of one dictation while it is being made: heard, corrected, and cleaned piece by piece.

use crate::{clean, word_lists::WordLists};

/// How much of the cleaned text the model sees before the piece that it cleans.
const WORDS_OF_CONTEXT: usize = 80;
/// The bar gets at least this much of the end of a long text, in bytes, and less than twice as much. It has room for two
/// lines.
const SHOWN: usize = 2_000;

#[derive(Debug, Default)]
pub struct Draft {
    lists: WordLists,
    /// Whether a model cleans it.
    cleans: bool,
    raw: String,
    /// How much of `raw` is in `clean` already.
    taken: usize,
    clean: String,
    /// What the model has now, and where that ends in `raw`.
    asked: Option<(String, usize)>,
    settled: String,
    loose: String,
}

impl Draft {
    pub fn new(lists: WordLists, cleans: bool) -> Self {
        Self { lists, cleans, ..Self::default() }
    }

    /// Adds the text of the next piece of sound.
    pub fn add(&mut self, text: &str) {
        self.raw = join(&self.raw, text.trim());
        self.show();
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// The next piece for the model, unless it still has one. Pieces that waited go together.
    pub fn next_piece(&mut self) -> Option<&str> {
        if !self.cleans || self.asked.is_some() {
            return None;
        }
        let rest = &self.raw[self.taken..];
        let start = self.taken + rest.len() - rest.trim_start().len();
        let (piece, _) = clean::next_piece(&self.raw[start..], true)?;
        self.asked = Some((self.lists.correct(piece.trim_end()), start + piece.len()));
        self.asked.as_ref().map(|(piece, _)| piece.as_str())
    }

    /// What to ask the model for the piece from [`next_piece`](Self::next_piece). `language` is the English name of its
    /// language.
    pub fn prompt(&self, language: Option<&str>) -> String {
        let piece = self.asked.as_ref().map_or("", |(piece, _)| piece);
        let words: Vec<&str> = self.clean.split(' ').collect();
        let context = words[words.len().saturating_sub(WORDS_OF_CONTEXT)..].join(" ");
        clean::prompt(&self.lists, &context, piece, language)
    }

    /// Takes the model's answer as far as it is allowed. Without an answer the piece stays as it was heard, with the
    /// owner's own words in it.
    pub fn answer(&mut self, answer: Option<&str>) {
        let Some((piece, end)) = self.asked.take() else { return };
        let text = answer.map_or(piece.clone(), |answer| clean::check(&self.lists, &piece, answer).text);
        self.clean = join(&self.clean, &text);
        self.taken = end;
        self.show();
    }

    /// The model isn't asked any more, and what it hasn't cleaned stays as it was heard.
    pub fn stop_cleaning(&mut self) {
        (self.cleans, self.asked) = (false, None);
        self.show();
    }

    /// Whether the model has nothing left to do.
    pub fn is_clean(&self) -> bool {
        !self.cleans || self.raw[self.taken..].trim().is_empty()
    }

    /// The part that the model has nothing left to do for, as it is in [`text`](Self::text). Only the end of a long one.
    pub fn settled(&self) -> &str {
        &self.settled
    }

    /// The part that the model can still change. Only the end of a long one.
    pub fn loose(&self) -> &str {
        &self.loose
    }

    /// The bar asks for its text with every bit of sound, and long word lists take a while to go through.
    fn show(&mut self) {
        let rest = self.lists.correct(newest(self.raw[self.taken..].trim()));
        let clean = newest(&self.clean);
        (self.settled, self.loose) = if self.cleans {
            (self.lists.expand(clean), rest)
        } else {
            (self.lists.expand(&join(clean, &rest)), String::new())
        };
    }

    /// The text as it stands, with the text replacements written out.
    pub fn text(&self) -> String {
        self.lists.expand(&join(&self.clean, &self.lists.correct(self.raw[self.taken..].trim())))
    }
}

/// The end of a text that grows. It begins at the same place for a long time, so that the lines of the bar don't break
/// anew with every word.
fn newest(text: &str) -> &str {
    let from = (text.len() / SHOWN).saturating_sub(1) * SHOWN;
    let is_word = |at: &usize| text.as_bytes()[at - 1] == b' ';
    if from == 0 { text } else { &text[(from..text.len()).find(is_word).unwrap_or(text.len())..] }
}

pub(super) fn join(before: &str, after: &str) -> String {
    let parts = [before, after].into_iter().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(" ")
}
