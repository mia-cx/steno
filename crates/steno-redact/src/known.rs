//! Finds details again that were found before, where nothing around them says what they are.

use std::{collections::HashMap, sync::LazyLock};

use regex::Regex;

use crate::{
    Kind,
    text::{Span, regex},
};

/// With fewer characters, a text is too often something else.
const LEAST_CHARACTERS: usize = 6;

/// The details of a session that can't be ordinary words, and those that are private anyway.
#[derive(Clone, Default)]
pub struct Known {
    /// By their first word, because there can be hundreds.
    by_word: HashMap<String, Vec<Detail>>,
    /// Those without a letter or a digit.
    symbols: Vec<(String, Kind)>,
}

#[derive(Clone)]
struct Detail {
    /// Quotes, dots and such around it, which don't have to be there the next time.
    before: String,
    core: String,
    behind: String,
    kind: Kind,
}

impl Known {
    /// Remembers a detail when it has a digit or a symbol in it. A password can be "welkom", and then the word has to
    /// stay in the rest of a conversation.
    pub fn learn(&mut self, detail: &str, kind: Kind) {
        let is_odd = |character: char| character.is_numeric() || "!#$%&*+=@^_~".contains(character);
        let start = detail.find(char::is_alphanumeric).unwrap_or(detail.len());
        let core = detail[start..].trim_end_matches(|character: char| !character.is_alphanumeric());
        if !core.contains(is_odd) || core.chars().count() < LEAST_CHARACTERS {
            return;
        }
        self.add((&detail[..start], core, &detail[start + core.len()..]), kind);
    }

    /// Remembers a detail whatever it looks like.
    pub fn insist(&mut self, detail: &str, kind: Kind) {
        // What starts with a symbol is found by its first word.
        let start = detail.find(char::is_alphanumeric).unwrap_or(detail.len());
        let core = detail[start..].trim_end_matches(|character: char| !character.is_alphanumeric());
        if !core.is_empty() {
            self.add((&detail[..start], core, &detail[start + core.len()..]), kind);
        } else if !detail.is_empty() && !self.symbols.iter().any(|(known, _)| known == detail) {
            self.symbols.push((detail.into(), kind));
        }
    }

    fn add(&mut self, (before, core, behind): (&str, &str, &str), kind: Kind) {
        let word = core.split(|character: char| !character.is_alphanumeric()).next().unwrap_or(core);
        let same_word = self.by_word.entry(word.to_owned()).or_default();
        if !same_word.iter().any(|known| (&*known.before, &*known.core, &*known.behind) == (before, core, behind)) {
            same_word.push(Detail { before: before.into(), core: core.into(), behind: behind.into(), kind });
        }
    }

    /// Finds these details in a text, but not inside a longer word or number. Symbols are found wherever they stand.
    pub fn find(&self, text: &str) -> Vec<(Span, Kind)> {
        static WORD: LazyLock<Regex> = LazyLock::new(|| regex(r"[\p{Alphabetic}\p{N}]+"));
        let find_at = |start: usize, detail: &Detail| {
            let rest = text[start..].strip_prefix(&*detail.core)?;
            if rest.starts_with(char::is_alphanumeric) {
                return None;
            }
            let before = if text[..start].ends_with(&detail.before) { detail.before.len() } else { 0 };
            let behind = if rest.starts_with(&detail.behind) { detail.behind.len() } else { 0 };
            Some((start - before..start + detail.core.len() + behind, detail.kind))
        };
        let words = WORD.find_iter(text).filter_map(|word| Some((word.start(), self.by_word.get(word.as_str())?)));
        let words = words.flat_map(|(start, details)| details.iter().filter_map(move |detail| find_at(start, detail)));
        let symbols = self.symbols.iter().flat_map(|(detail, kind)| {
            text.match_indices(detail).map(|(start, _)| (start..start + detail.len(), *kind))
        });
        words.chain(symbols).collect()
    }
}
