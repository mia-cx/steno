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

    /// Applies the corrections to text that is only suggested, right behind `before`. What stands there already stays as it
    /// is, so a suggestion ends where it can't be right any more. More can still come when it isn't `finished`, and then it
    /// ends before anything that can turn into words to correct, because what shows never changes.
    pub fn correct_ahead(&self, before: &str, text: &str, finished: bool) -> String {
        let pairs = longest_first(&self.corrections);
        let Some(longest) = pairs.first() else { return text.into() };
        let context =
            before.char_indices().rev().nth(longest.from.chars().count()).map_or(before, |(at, _)| &before[at..]);
        // The words to correct can begin in what stands there.
        let whole = [context, text].concat();
        let (mut result, mut at) = (String::new(), 0);
        let mut is_in_word = false;
        while let Some(next) = whole[at..].chars().next() {
            let rest = &whole[at..];
            // The part of it that is in the field already.
            let typed = &context[at.min(context.len())..];
            let can_come = |pair: &&&Pair| !finished && strip(&pair.from, rest).is_some();
            let mut found = pairs.iter().filter(|_| !is_in_word);
            let found = found.find_map(|pair| match after_phrase(rest, &pair.from) {
                _ if can_come(&pair) => Some(None),
                Some(after) if rest.len() - after.len() > typed.len() => Some(Some((pair, after))),
                _ => None,
            });
            let after = match found {
                Some(None) => return result,
                Some(Some((pair, after))) => {
                    let Some(right) = strip(&pair.to, typed) else { return result };
                    result += right;
                    after
                }
                None => {
                    if typed.is_empty() {
                        result.push(next);
                    }
                    &rest[next.len_utf8()..]
                }
            };
            is_in_word = rest[..rest.len() - after.len()].ends_with(char::is_alphanumeric);
            at = whole.len() - after.len();
        }
        result
    }

    /// Writes out the text replacements. Do this last, and only with text that the owner dictated.
    pub fn expand(&self, text: &str) -> String {
        swap(&self.replacements, text)
    }

    /// Everything that has to be spelled as the owner wrote it.
    pub fn terms(&self) -> impl Iterator<Item = &str> {
        self.dictionary.iter().chain(self.corrections.iter().map(|pair| &pair.to)).map(String::as_str)
    }

    /// Writes a term of several words as in the dictionary when one of them was heard right and the others sound like it:
    /// "Sonic 4.5" for "Sonnet 4.5". A term of one word has nothing to compare with, so that's up to the model.
    fn spell_terms(&self, text: &str) -> String {
        let mut terms: Vec<Vec<&str>> = self.terms().map(|term| term.split_whitespace().collect()).collect();
        terms.retain(|term| term.len() > 1);
        let words: Vec<&str> = text.split(' ').filter(|word| !word.is_empty()).collect();
        let mut result: Vec<String> = Vec::with_capacity(words.len());
        let mut rest = words.as_slice();
        while let Some(word) = rest.first() {
            // The longest term wins, then what was heard right, and then the first. `max_by_key` takes the last of equals.
            let found = terms
                .iter()
                .rev()
                .filter_map(|term| Some((term, fit(rest.get(..term.len())?, term)?)))
                .max_by_key(|(term, fit)| (term.len(), *fit == Fit::Same));
            let Some((term, _)) = found else {
                result.push(word.to_string());
                rest = &rest[1..];
                continue;
            };
            let (last, term_last) = (rest[term.len() - 1], term[term.len() - 1]);
            // Punctuation that is part of the term itself, as in "C++", doesn't come twice.
            let (before, after) = (opening(word), closing(last));
            let before = before.strip_suffix(opening(term[0])).unwrap_or(before);
            let after = after.strip_prefix(closing(term_last)).unwrap_or(after);
            result.push(format!("{before}{}{after}", term.join(" ")));
            rest = &rest[term.len()..];
        }
        result.join(" ")
    }
}

#[derive(PartialEq)]
enum Fit {
    Same,
    Alike,
}

/// Whether these words are the term, or can be the term misheard.
fn fit(words: &[&str], term: &[&str]) -> Option<Fit> {
    let is_same = |(word, part): (&&str, &&str)| sound::key(word) == sound::key(part);
    let pairs = || words.iter().zip(term);
    // Punctuation between the words, as in "I called John. Smith called back", means that they don't belong together.
    let is_joined = pairs().skip(1).all(|(word, part)| [opening(part), ""].contains(&opening(word)))
        && pairs().take(term.len() - 1).all(|(word, part)| [closing(part), ""].contains(&closing(word)));
    if !is_joined || pairs().any(|(word, part)| sound::number(word) != sound::number(part)) {
        return None;
    }
    if pairs().all(is_same) {
        return Some(Fit::Same);
    }
    let is_alike = |pair: (&&str, &&str)| is_same(pair) || sound::is_alike(&sound::key(pair.0), &sound::key(pair.1));
    (pairs().any(is_same) && pairs().all(is_alike)).then_some(Fit::Alike)
}

/// The punctuation before a word.
fn opening(word: &str) -> &str {
    &word[..word.find(char::is_alphanumeric).unwrap_or(0)]
}

/// The punctuation after a word.
fn closing(word: &str) -> &str {
    word.rfind(char::is_alphanumeric).map_or("", |last| word[last..].trim_start_matches(char::is_alphanumeric))
}

fn longest_first(pairs: &[Pair]) -> Vec<&Pair> {
    let mut pairs: Vec<&Pair> = pairs.iter().filter(|pair| !pair.from.is_empty()).collect();
    pairs.sort_by_key(|pair| std::cmp::Reverse(pair.from.chars().count()));
    pairs
}

/// Changes whole words only, whatever their capitals. Longer phrases go first, and nothing is changed twice.
fn swap(pairs: &[Pair], text: &str) -> String {
    let pairs = longest_first(pairs);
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
    strip(text, phrase).filter(|rest| !rest.starts_with(char::is_alphanumeric))
}

/// What follows when `text` starts with these letters, whatever their capitals.
fn strip<'a>(text: &'a str, start: &str) -> Option<&'a str> {
    let mut rest = text.chars();
    let is_same = |expected: char| rest.next().is_some_and(|next| next.to_lowercase().eq(expected.to_lowercase()));
    start.chars().all(is_same).then_some(rest.as_str())
}
