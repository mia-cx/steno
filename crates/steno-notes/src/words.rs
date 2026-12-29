//! Whether two texts say the same, by their words alone.

/// Endings differ between "send" and "sends", so words of this many letters may go on. Numbers may not.
const STEM: usize = 4;

/// Whether every word of one text is in the other: "Launch on Friday" and "The launch is on Friday".
pub fn says_the_same(a: &str, b: &str) -> bool {
    let (a, b) = (words(a), words(b));
    !a.is_empty() && !b.is_empty() && (is_within(&a, &b) || is_within(&b, &a))
}

/// Whether two texts share at least half of the words of the shorter one.
pub fn is_about_the_same(a: &str, b: &str) -> bool {
    let (a, b) = (words(a), words(b));
    shared(&a, &b) * 2 >= a.len().min(b.len())
}

/// For finding the most alike of several texts: whether the words are equal, and else how many two texts share.
pub fn likeness(a: &str, b: &str) -> (bool, usize) {
    let (a, b) = (words(a), words(b));
    (a == b, shared(&a, &b))
}

fn shared(a: &[String], b: &[String]) -> usize {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short.iter().filter(|word| long.iter().any(|other| is_alike(word, other))).count()
}

pub fn words(text: &str) -> Vec<String> {
    let words = text.split(|char: char| !char.is_alphanumeric()).filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}

fn is_within(a: &[String], b: &[String]) -> bool {
    a.iter().all(|word| b.iter().any(|other| is_alike(word, other)))
}

fn is_alike(a: &str, b: &str) -> bool {
    let is_long = |word: &str| word.chars().count() >= STEM && word.chars().all(char::is_alphabetic);
    let goes_on = |short: &str, long: &str| is_long(short) && long.starts_with(short);
    a == b || goes_on(a, b) || goes_on(b, a)
}

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
