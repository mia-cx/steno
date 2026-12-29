//! The owner's own words: three lists that each do something else with a text.

use serde::{Deserialize, Serialize};

use crate::sound;

/// What is heard, and what to write instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pair {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordLists {
    /// Names and terms to recognise.
    pub dictionary: Vec<String>,
    /// Words that Steno keeps getting wrong, with the right ones.
    pub corrections: Vec<Pair>,
    /// Short spoken phrases, with the longer texts to write.
    pub replacements: Vec<Pair>,
}

impl WordLists {
    /// Applies the corrections, and then the terms of several words in the dictionary. Do this before a model cleans the
    /// text.
    pub fn correct(&self, text: &str) -> String {
        self.spell_terms(&swap(&self.corrections, text))
    }

    /// Writes out the text replacements. Do this last, and only with text that the owner dictated.
    pub fn expand(&self, text: &str) -> String {
        swap(&self.replacements, text)
    }

    /// Everything that has to be spelled as the owner wrote it.
    pub(crate) fn terms(&self) -> impl Iterator<Item = &str> {
        self.dictionary.iter().chain(self.corrections.iter().map(|pair| &pair.to)).map(String::as_str)
    }

    /// Writes a term of several words as in the dictionary when one of them was heard right and the others sound like it:
    /// "Sonic 4.5" for "Sonnet 4.5". A term of one word has nothing to compare with, so that's up to the model.
    fn spell_terms(&self, text: &str) -> String {
        let mut words: Vec<String> = text.split(' ').filter(|word| !word.is_empty()).map(String::from).collect();
        for term in self.terms() {
            let parts: Vec<&str> = term.split_whitespace().collect();
            if parts.len() < 2 {
                continue;
            }
            let keys: Vec<String> = parts.iter().map(|part| sound::key(part)).collect();
            for start in 0..(words.len() + 1).saturating_sub(parts.len()) {
                let found = &mut words[start..start + parts.len()];
                let heard: Vec<String> = found.iter().map(|word| sound::key(word)).collect();
                let pairs = || heard.iter().zip(&keys);
                if pairs().any(|(a, b)| a == b) && pairs().all(|(a, b)| a == b || sound::is_alike(a, b)) {
                    let (before, after) = (opening(&found[0]).to_owned(), closing(&found[parts.len() - 1]).to_owned());
                    for (word, part) in found.iter_mut().zip(&parts) {
                        *word = part.to_string();
                    }
                    if !parts[0].starts_with(&before) {
                        found[0].insert_str(0, &before);
                    }
                    if !parts[parts.len() - 1].ends_with(&after) {
                        found[parts.len() - 1] += &after;
                    }
                }
            }
        }
        words.join(" ")
    }
}

/// The punctuation before a word.
fn opening(word: &str) -> &str {
    &word[..word.find(char::is_alphanumeric).unwrap_or(0)]
}

/// The punctuation after a word.
fn closing(word: &str) -> &str {
    word.rfind(char::is_alphanumeric).map_or("", |last| word[last..].trim_start_matches(char::is_alphanumeric))
}

/// Changes whole words only, whatever their capitals. Longer phrases go first, and nothing is changed twice.
fn swap(pairs: &[Pair], text: &str) -> String {
    let mut pairs: Vec<&Pair> = pairs.iter().filter(|pair| !pair.from.is_empty()).collect();
    pairs.sort_by_key(|pair| std::cmp::Reverse(pair.from.chars().count()));
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    let mut is_in_word = false;
    while let Some(next) = rest.chars().next() {
        let found = pairs.iter().filter(|_| !is_in_word).find_map(|pair| Some((pair, after_phrase(rest, &pair.from)?)));
        let after = if let Some((pair, after)) = found {
            result += &pair.to;
            after
        } else {
            result.push(next);
            &rest[next.len_utf8()..]
        };
        is_in_word = rest[..rest.len() - after.len()].ends_with(char::is_alphanumeric);
        rest = after;
    }
    result
}

/// What follows when `text` starts with this phrase, and the phrase doesn't stop halfway through a word.
fn after_phrase<'a>(text: &'a str, phrase: &str) -> Option<&'a str> {
    let mut rest = text.chars();
    for expected in phrase.chars() {
        if !rest.next()?.to_lowercase().eq(expected.to_lowercase()) {
            return None;
        }
    }
    let rest = rest.as_str();
    (!rest.starts_with(char::is_alphanumeric)).then_some(rest)
}
