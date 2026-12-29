//! What every finder uses: patterns, and text without the characters that hide a detail from them.

use std::{ops::Range, sync::LazyLock};

use regex::{Captures, Regex};

pub type Span = Range<usize>;

/// No letter or digit in front. The regex crate can't look around, so a pattern takes these along, outside its group.
pub const START: &str = r"(?:^|[^\p{L}\p{N}])";
/// No letter or digit behind.
pub const END: &str = r"(?:[^\p{L}\p{N}]|$)";

/// Compiles a pattern, in which `\d` and `\w` are only ASCII.
pub fn regex(pattern: &str) -> Regex {
    Regex::new(&pattern.replace(r"\d", "[0-9]").replace(r"\w", "[0-9A-Za-z_]")).expect("a pattern of our own")
}

/// Every match of a pattern. The next one can start right behind the last group, because what's behind one detail can
/// also be in front of the next.
pub fn matches<'a>(pattern: &'a Regex, text: &'a str) -> impl Iterator<Item = Captures<'a>> {
    let mut from = 0;
    std::iter::from_fn(move || {
        let captures = pattern.captures_at(text, from)?;
        from = last_group(&captures).end;
        Some(captures)
    })
}

/// The last group that takes part in a match: the detail, without what has to be around it.
pub fn last_group(captures: &Captures) -> Span {
    captures.iter().flatten().last().expect("a match has at least itself").range()
}

/// Every detail that a pattern finds.
pub fn find_all<'a>(pattern: &'a Regex, text: &'a str) -> impl Iterator<Item = Span> {
    matches(pattern, text).map(|captures| last_group(&captures))
}

/// The end of what an anchored pattern finds right at `at`, if it finds something.
pub fn end_of(pattern: &Regex, text: &str, at: usize) -> Option<usize> {
    Some(at + last_group(&pattern.captures(&text[at..])?).end)
}

/// A text as people read it: any dash is a hyphen, any space a normal one, and soft hyphens and direction marks are
/// gone. Numbers copied from a website have those.
pub struct Readable<'a> {
    source: &'a str,
    pub text: String,
    /// Where each byte of `text` comes from in `source`.
    origins: Vec<usize>,
}

impl<'a> Readable<'a> {
    pub fn new(source: &'a str) -> Self {
        // One space or line end is fine as it is.
        static UNUSUAL: LazyLock<Regex> = LazyLock::new(|| regex(r"(\s{2,}|[\s&&[^ \n]])|([\p{Pd}&&[^-]])|\p{Cf}"));
        let mut readable = Self { source, text: String::with_capacity(source.len()), origins: Vec::new() };
        let mut done = 0;
        for captures in UNUSUAL.captures_iter(source) {
            let unusual = captures.get_match();
            readable.keep(done..unusual.start());
            done = unusual.end();
            let plain = if captures.get(1).is_some() {
                if unusual.as_str().contains(['\n', '\r', '\u{2028}', '\u{2029}']) { '\n' } else { ' ' }
            } else if captures.get(2).is_some() {
                // A long dash between two words isn't a hyphen, because that would join them.
                let is_letter = |character: Option<char>| character.is_some_and(char::is_alphabetic);
                let is_between =
                    is_letter(readable.text.chars().next_back()) && is_letter(source[done..].chars().next());
                if is_between && matches!(unusual.as_str(), "—" | "―") {
                    readable.keep(unusual.range());
                    continue;
                }
                '-'
            } else {
                continue;
            };
            readable.text.push(plain);
            readable.origins.push(unusual.start());
        }
        readable.keep(done..source.len());
        readable
    }

    fn keep(&mut self, part: Span) {
        self.text.push_str(&self.source[part.clone()]);
        self.origins.extend(part);
    }

    /// Where a part of the readable text is in the source.
    pub fn origin(&self, span: Span) -> Span {
        let last = self.text[span.clone()].chars().next_back().map_or(1, char::len_utf8);
        let last = self.origins[span.end - last];
        self.origins[span.start]..last + self.source[last..].chars().next().map_or(0, char::len_utf8)
    }
}
