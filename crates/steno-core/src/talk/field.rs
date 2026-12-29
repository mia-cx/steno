//! What a dictation needs to know about the text field that it goes to, and what the owner changes there afterwards.

use crate::{clean::matches, sound, word_lists::Pair};

/// The most words on either side of one change.
const MOST_WORDS: usize = 3;
/// How much of the dictated words has to be there still before a change counts. Below it, the owner wrote something else.
const STILL_THERE: f64 = 0.6;
/// How alike the first or last word of the text has to be to the word in its place, because there is no neighbour on the
/// other side to tell that they belong together.
const ALIKE: f64 = 0.4;

/// Puts a space around the text where the field has a word right against the cursor.
pub fn fit(text: &str, before: &str, after: &str) -> String {
    let is_word = |letter: char| letter.is_alphanumeric() && !is_unspaced(letter);
    let ends_a_word = |letter: char| is_word(letter) || ".,;:!?…)]}»”’%".contains(letter);
    let starts = text.starts_with(|letter: char| is_word(letter) || "“‘(\"".contains(letter));
    let space = |is_needed: bool| if is_needed { " " } else { "" };
    let first = space(starts && before.ends_with(ends_a_word));
    let last = space(text.ends_with(ends_a_word) && after.starts_with(is_word));
    format!("{first}{text}{last}")
}

/// Chinese and Japanese don't put spaces between words.
fn is_unspaced(letter: char) -> bool {
    matches!(letter, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{ff9f}')
}

/// The words of a dictated text that the owner changed in the field since, each with what it was. `now` is the text around
/// the cursor, and can hold a lot more than the dictated text.
pub fn changes(written: &str, now: &str) -> Vec<Pair> {
    let (old, new): (Vec<&str>, Vec<&str>) = (written.split_whitespace().collect(), now.split_whitespace().collect());
    let keys = |words: &[&str]| words.iter().map(|word| sound::key(word)).collect::<Vec<_>>();
    let stays = matches(&keys(&old), &keys(&new));
    if (stays.len() as f64) < old.len() as f64 * STILL_THERE {
        return Vec::new();
    }
    let mut found = Vec::new();
    // Around every word that stayed there can be a change, and the word itself can have got other capitals.
    let mut last = None;
    for &(i, j) in &stays {
        let is_first_of_sentence = i == 0 || old[i - 1].ends_with(['.', '?', '!']);
        if !is_first_of_sentence {
            found.extend(change(&old[i..=i], &new[j..=j]));
        }
        match last {
            Some((before_i, before_j)) => found.extend(change(&old[before_i + 1..i], &new[before_j + 1..j])),
            None => found.extend(edge(&old[..i], &new[j.saturating_sub(i)..j])),
        }
        last = Some((i, j));
    }
    if let Some((i, j)) = last {
        let rest = &old[i + 1..];
        found.extend(edge(rest, &new[j + 1..(j + 1 + rest.len()).min(new.len())]));
    }
    found
}

fn edge(from: &[&str], to: &[&str]) -> Option<Pair> {
    let joined = |words: &[&str]| words.iter().map(|word| sound::key(word)).collect::<String>();
    (sound::likeness(&joined(from), &joined(to)) >= ALIKE).then(|| change(from, to)).flatten()
}

fn change(from: &[&str], to: &[&str]) -> Option<Pair> {
    let is_short = |words: &[&str]| (1..=MOST_WORDS).contains(&words.len());
    // Another number is another fact, and not a word that was misheard.
    let has_number = from.iter().chain(to).any(|word| sound::number(word).is_some());
    if !is_short(from) || !is_short(to) || has_number {
        return None;
    }
    let bare = |words: &[&str]| words.join(" ").trim_matches(|letter: char| !letter.is_alphanumeric()).to_owned();
    let (from, to) = (bare(from), bare(to));
    (from != to && !from.is_empty() && !to.is_empty()).then_some(Pair { from, to })
}
