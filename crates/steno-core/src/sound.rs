//! Compares how words sound, roughly, by their letters.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// How alike the consonants of two words have to be, from 0 to 1, to be the same word misheard.
const ENOUGH: f64 = 0.6;

/// A word without capitals and punctuation.
pub fn key(word: &str) -> String {
    word.nfc().flat_map(char::to_lowercase).filter(|c| c.is_alphanumeric()).collect()
}

/// The number in a word, with the signs that belong to it: "-4.5" and "45" have the same key, but aren't the same number.
pub fn number(word: &str) -> Option<String> {
    if !word.contains(char::is_numeric) {
        return None;
    }
    let letters: Vec<char> = word.chars().collect();
    let number = letters.iter().enumerate().filter_map(|(i, letter)| {
        let (before, after) = (i.checked_sub(1).map(|i| letters[i]), letters.get(i + 1));
        match letter {
            // The hyphen in "GPT-4" and "4-door" is no minus sign.
            '-' | '−' | '–' => (!before.is_some_and(char::is_alphabetic) && !after?.is_alphabetic()).then_some('-'),
            '.' | ',' | ':' | '/' | '+' => after?.is_numeric().then_some(*letter),
            '%' | '€' | '$' | '£' => Some(*letter),
            _ => letter.is_numeric().then_some(*letter),
        }
    });
    Some(number.collect())
}

/// Whether two keys can be the same word. Compare their numbers first, because those don't sound alike.
pub fn is_alike(a: &str, b: &str) -> bool {
    likeness(&consonants(a), &consonants(b)) >= ENOUGH
}

/// 1 for the same letters, and less for every letter that has to change.
pub fn likeness(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    // Levenshtein distance, one row at a time.
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let changed = corner + usize::from(x != y);
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    1.0 - row[b.len()] as f64 / a.len().max(b.len()) as f64
}

/// Vowels are what speech recognition mixes up most, so they don't count, and neither do accents and double letters.
fn consonants(key: &str) -> String {
    let mut letters: Vec<char> = key.nfd().filter(|c| !is_combining_mark(*c) && !"aeiouy".contains(*c)).collect();
    letters.dedup();
    letters.into_iter().collect()
}
