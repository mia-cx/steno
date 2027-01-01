//! What stands in the window around the field.

use std::collections::HashSet;

/// How much of it the model gets, in characters. It reads this much in half a second on a base M4, and more of it hardly
/// saves more keys (`docs/research/tab.md`).
const LONGEST: usize = 1_000;

/// The text around the field, from top to bottom. Each line comes with its distance to the field, and is 0 inside. When
/// there is too much, the nearest lines stay. What is in the field already is left out, or Tab would suggest it again.
pub fn around(lines: &[(String, f64)], field: &str) -> String {
    let field_lines: Vec<_> = field.lines().map(plain).collect();
    let field = plain(field);
    let is_echo = |line: &str| {
        let line = plain(line);
        // A field shows its lines broken, or with something beside them.
        let holds_one = |own: &String| own.len() * 2 > line.len() && line.contains(own.as_str());
        line.is_empty() || field.contains(&line) || field_lines.iter().any(holds_one)
    };
    let mut seen = HashSet::new();
    let mut kept: Vec<_> = lines
        .iter()
        .map(|(text, distance)| (text.split_whitespace().collect::<Vec<_>>().join(" "), *distance))
        .enumerate()
        .filter(|(_, (text, distance))| *distance > 0.0 && !is_echo(text) && seen.insert(plain(text)))
        .collect();
    kept.sort_by(|(_, one), (_, other)| one.1.total_cmp(&other.1));
    let mut length = 0;
    let fits = kept.iter().take_while(|(_, (text, _))| {
        length += text.chars().count() + 1;
        length <= LONGEST
    });
    let count = fits.count();
    kept.truncate(count);
    kept.sort_by_key(|(index, _)| *index);
    kept.into_iter().map(|(_, (text, _))| text).collect::<Vec<_>>().join("\n")
}

/// The words with a capital in a text, which are mostly names. They finish a half-typed one, and nothing learns them.
pub fn names(text: &str) -> Vec<String> {
    let words = text.split(|letter: char| !letter.is_alphanumeric() && !"'’-".contains(letter));
    let words = words.map(|word| word.trim_matches(|letter: char| !letter.is_alphanumeric()));
    words.filter(|word| word.starts_with(char::is_uppercase)).map(str::to_string).collect()
}

/// Only the letters and digits, because the text on a picture is read with small mistakes.
fn plain(text: &str) -> String {
    text.chars().filter(|letter| letter.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}
