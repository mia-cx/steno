//! Turns what a model wrote into text that can go in at the cursor.

use crate::field::Kind;
use crate::prompt::{MARK, OWN_LINES, activity};
use crate::text::end_of_word;

/// The longest suggestion, in words.
pub const MAX_WORDS: usize = 8;

/// How many tokens to ask of a model: enough for [`MAX_WORDS`].
pub const MAX_TOKENS: u32 = 16;

/// How a model treats the space before its first word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Only continues text, so a missing space means that it goes on with the same word.
    Base,
    /// Answers a message, and leaves out the space.
    Chat,
}

/// Cleans everything the model wrote so far. Empty means there is nothing worth showing.
///
/// `words` are the dictionary's words that start with [`Question::half_word`](crate::Question::half_word). Small
/// models misspell the rest of a word, and put a space before it. The list tells that apart from a new word, but only
/// once the model `finished`, or went on after that word. Until then this gives nothing.
pub fn clean(raw: &str, finished: bool, before: &str, words: &[String], style: Style) -> String {
    let text = raw.trim_start_matches(['\n', '\r']);
    let text = text.strip_prefix(MARK).unwrap_or(text);
    if is_not_writing(text) {
        return String::new();
    }
    // "<|" starts the control tokens of most models.
    let end = ["\n", "\r", "<|", "<eos>", "<end_of_turn>"].iter().filter_map(|stop| text.find(stop)).min();
    let text = &text[..end.unwrap_or(text.len())];

    if let Some(half) = half_word(before).filter(|_| !words.is_empty()) {
        if !finished && end.is_none() && text.trim_start().chars().all(char::is_alphabetic) {
            return String::new();
        }
        if let Some(whole) = finish_word(half, text, words) {
            return first_words(&whole).to_string();
        }
    }
    let text = first_words(text);
    // A small model that doesn't know how to finish the word begins a new sentence right in it.
    if style == Style::Base && before.ends_with(char::is_lowercase) && text.starts_with(char::is_uppercase) {
        return String::new();
    }
    if before.ends_with(char::is_whitespace) {
        return text.trim_start().to_string();
    }
    let runs_on = before.ends_with(char::is_alphanumeric) && text.starts_with(char::is_alphanumeric);
    // With a list of words at hand, letters that finish none of them are a new word.
    let space = if runs_on && (style == Style::Chat || !words.is_empty()) { " " } else { "" };
    format!("{space}{text}")
}

fn first_words(text: &str) -> &str {
    text[..end_of_word(text, MAX_WORDS)].trim_end()
}

/// Whether the model repeats the prompt, or writes markup instead of text.
fn is_not_writing(text: &str) -> bool {
    let text = text.trim_start().to_lowercase();
    text.starts_with(['[', '<'])
        || text.starts_with("```")
        || OWN_LINES.iter().any(|line| text.starts_with(&line.to_lowercase()))
        || Kind::ALL.iter().any(|&kind| {
            let rest = text.strip_prefix(&activity(kind).to_lowercase());
            rest.is_some_and(|rest| rest.starts_with(" in ") || rest.starts_with(" on "))
        })
}

/// The letters right before the cursor, when they can be the start of a word. Names such as `@mia` can't.
pub(crate) fn half_word(before: &str) -> Option<&str> {
    let rest = before.trim_end_matches(char::is_alphabetic);
    let half = &before[rest.len()..];
    (half.chars().count() >= 2 && !rest.ends_with(['@', '#', '_'])).then_some(half)
}

/// Finishes `half` with the word from the list that fits what the model wrote, and keeps what the model wrote after
/// it. `None` when no word fits.
fn finish_word(half: &str, text: &str, words: &[String]) -> Option<String> {
    let text = text.trim_start();
    let after = text.trim_start_matches(char::is_alphabetic);
    let written = text[..text.len() - after.len()].to_lowercase();
    if written.is_empty() || written == half.to_lowercase() {
        return None;
    }
    let endings: Vec<String> = words
        .iter()
        .filter(|word| word.to_lowercase().starts_with(&half.to_lowercase()))
        .map(|word| word.chars().skip(half.chars().count()).collect())
        .filter(|ending: &String| !ending.is_empty())
        .collect();
    let find = |fits: &dyn Fn(&str) -> bool| endings.iter().find(|ending| fits(&ending.to_lowercase()));
    let ending = find(&|ending| ending == written)
        .or_else(|| find(&|ending| ending.starts_with(&written)))
        .or_else(|| find(&|ending| is_one_slip(&written, ending)))?;
    Some(format!("{ending}{after}"))
}

/// Whether two endings differ by one wrong, missing or extra letter, or by two neighbours that swapped places.
/// Endings under three letters are too short to tell.
fn is_one_slip(left: &str, right: &str) -> bool {
    let (left, right): (Vec<char>, Vec<char>) = (left.chars().collect(), right.chars().collect());
    if left.len().min(right.len()) < 3 {
        return false;
    }
    let same_start = left.iter().zip(&right).take_while(|(left, right)| left == right).count();
    let (left, right) = (&left[same_start..], &right[same_start..]);
    match (left, right) {
        ([a, b, left @ ..], [c, d, right @ ..]) if a == d && b == c && left == right => true,
        ([_, left @ ..], [_, right @ ..]) if left == right => true,
        ([_, left @ ..], right) | (right, [_, left @ ..]) if left == right => true,
        _ => false,
    }
}
