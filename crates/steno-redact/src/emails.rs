//! Finds e-mail addresses.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::char::is_combining_mark;

use crate::text::{Span, regex};

/// Finds e-mail addresses. It goes back from each @ over everything a name may have in it, also when that takes the
/// start of a link along. Addresses can follow each other directly.
pub fn emails(text: &str) -> Vec<Span> {
    static DOMAIN: LazyLock<Regex> = LazyLock::new(|| regex(r"@[\p{L}\p{M}\p{N}-]+(?:\.[\p{L}\p{M}\p{N}-]+)+"));
    // Anything can be between quotes, also an @ or a quote with a backslash.
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| regex(r#""(?:[^"\\\n]|\\.){1,64}"$"#));
    const LONGEST_QUOTED: usize = 260;
    let is_name = |character: char| {
        character.is_alphanumeric() || is_combining_mark(character) || ".!#$%&'*+/=?^_`{|}~-".contains(character)
    };
    let mut found: Vec<Span> = Vec::new();
    let mut previous = 0..0;
    for domain in DOMAIN.find_iter(text) {
        let at = domain.start();
        let window = text.floor_char_boundary(at.saturating_sub(LONGEST_QUOTED));
        let start = if let Some(quoted) = QUOTED.find(&text[window..at]) {
            window + quoted.start()
        } else {
            let from = |limit: usize| limit + text[limit..at].trim_end_matches(is_name).len();
            // What looked like the end of the previous domain can be this name. Or something else is right in front of
            // the @, such as a symbol, and then it's everything since the last space.
            let anything = |character: char| !character.is_whitespace() && !"<>".contains(character);
            let starts = [
                from(previous.end),
                from(previous.start),
                previous.end + text[previous.end..at].trim_end_matches(anything).len(),
            ];
            starts.into_iter().find(|start| *start < at).unwrap_or(at)
        };
        if start < at {
            found.push(start..domain.end());
        }
        previous = at + 1..domain.end();
    }
    found
}
