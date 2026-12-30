//! What a language model may do to a transcript. It may fix misheard words, punctuation and capitals, and drop
//! hesitations. The caller sends [`INSTRUCTIONS`] and a [`prompt`] to a model, and [`check`] undoes everything else that
//! the model changed.

use crate::{sound, word_lists::WordLists};

/// The system prompt for the model.
pub const INSTRUCTIONS: &str = "\
You correct a live transcript made by speech recognition. You get a dictionary, the conversation so far and one new piece.
- Fix words that were misheard: they sound like the right word but make no sense here. When something sounds like a term in the dictionary and that term fits, write the term.
- Fix punctuation and capitals. Remove stutters and hesitations such as \"uh\".
- Keep the speaker's own words, order, tone, language and swearing. Never translate, answer, explain, summarise or add anything.
- When you aren't sure, leave it as it is.
Return only the corrected piece.";

const HESITATIONS: [&str; 10] = ["uh", "uhm", "um", "uhh", "eh", "ehm", "euh", "euhm", "hm", "hmm"];
/// Words that turn a sentence around, in English, Dutch, German and French, without apostrophes. They often sound like
/// their opposite: "can" and "can't", or "ein" and "kein".
#[rustfmt::skip]
const NEGATIONS: &[&str] = &[
    "no", "not", "never", "none", "nothing", "nobody", "nowhere", "neither", "nor", "without", "cannot",
    "aint", "arent", "cant", "couldnt", "didnt", "doesnt", "dont", "hadnt", "hasnt", "havent", "isnt", "mustnt", "neednt",
    "shouldnt", "wasnt", "werent", "wont", "wouldnt",
    "nee", "niet", "niets", "niks", "geen", "nooit", "niemand", "nergens", "noch", "zonder",
    "nein", "nicht", "nichts", "nie", "niemals", "nirgends", "weder", "ohne",
    "kein", "keine", "keinen", "keinem", "keiner", "keines",
    "non", "ne", "ni", "pas", "jamais", "rien", "aucun", "aucune", "sans",
];
/// What turns a word around when it stands in front of it: "possible" and "impossible".
const OPPOSITES: [&str; 8] = ["un", "in", "im", "ir", "il", "dis", "non", "on"];
/// How alike two words have to be, from 0 to 1, to be the same word misheard.
const ALIKE: f64 = 0.7;
/// The part of the words that the model may want to change wrongly before the whole piece stays as it was. It then
/// translated or rewrote it.
const TRUST: f64 = 0.25;
/// Pieces are whole sentences, but not of too few or too many words.
const FEWEST_WORDS: usize = 25;
const MOST_WORDS: usize = 60;

/// One change that the model wanted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub from: String,
    pub to: String,
    /// False when the guard undid it.
    pub is_kept: bool,
}

/// A piece after the guard, and what the model wanted to change in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub text: String,
    pub changes: Vec<Change>,
}

/// Takes the next piece to clean from the part of a turn that isn't clean yet, so that cleaning can start while somebody
/// still talks. Returns the piece and what is left, or nothing when it's better to wait for more words.
pub fn next_piece(text: &str, is_finished: bool) -> Option<(&str, &str)> {
    let (mut end, mut end_of_sentence) = (0, None);
    for (count, word) in text.split_inclusive(' ').enumerate() {
        if count == MOST_WORDS {
            return Some(text.split_at(end_of_sentence.unwrap_or(end)));
        }
        end += word.len();
        if count + 1 >= FEWEST_WORDS && word.trim_end().ends_with(['.', '?', '!']) {
            end_of_sentence = Some(end);
        }
    }
    let end = if is_finished { end } else { end_of_sentence? };
    (end > 0).then(|| text.split_at(end))
}

/// Asks the model to clean one piece. `context` is the cleaned text just before it, with a line such as "Speaker 1: ..."
/// for each turn. `language` is the English name of the piece's language. It keeps the model from translating.
pub fn prompt(lists: &WordLists, context: &str, piece: &str, language: Option<&str>) -> String {
    let terms: Vec<&str> = lists.terms().collect();
    let dictionary = if terms.is_empty() { "empty".to_owned() } else { terms.join(", ") };
    let language = language.map(|name| format!(", in {name}. Answer in {name}")).unwrap_or_default();
    format!("Dictionary: {dictionary}\n\nConversation so far:\n{context}\n\nNew piece{language}:\n{piece}")
}

/// Takes over the changes in the model's answer that are allowed, and keeps the original for the rest.
pub fn check(lists: &WordLists, original: &str, answer: &str) -> Checked {
    let old: Vec<&str> = original.split_whitespace().collect();
    let new: Vec<&str> = answer.split_whitespace().collect();
    let compared = |words: &[&str]| words.iter().map(|word| (sound::key(word), exact(word))).collect::<Vec<_>>();
    let mut stays = matches(&compared(&old), &compared(&new));
    stays.push((old.len(), new.len()));

    let (mut result, mut changes) = (Vec::<&str>::new(), Vec::new());
    let (mut i, mut j, mut undone) = (0, 0, 0);
    for (next_old, next_new) in stays {
        let (from, to) = (&old[i..next_old], &new[j..next_new]);
        let is_changed = !from.is_empty() || !to.is_empty();
        let is_kept = !is_changed || allows(lists, &old[..i], from, to);
        if is_changed {
            changes.push(Change { from: from.join(" "), to: to.join(" "), is_kept });
        }
        if !is_kept {
            undone += from.len();
            // The words next to an undone change were written to go with it, so they stay as they were too.
            if let Some(before) = result.last_mut() {
                *before = old[i - 1];
            }
        }
        result.extend(if is_kept { to } else { from });
        if next_old < old.len() {
            result.push(if is_kept { new[next_new] } else { old[next_old] });
        }
        (i, j) = (next_old + 1, next_new + 1);
    }

    if undone as f64 > old.len() as f64 * TRUST {
        changes.iter_mut().for_each(|change| change.is_kept = false);
        return Checked { text: original.to_owned(), changes };
    }
    Checked { text: result.join(" "), changes }
}

fn keys(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| sound::key(word)).collect()
}

/// What has to stay the same about a word, because it would mean something else: its number, or that it is a negation.
fn exact(word: &str) -> Option<String> {
    sound::number(word).or_else(|| NEGATIONS.contains(&sound::key(word).as_str()).then(|| "not".to_owned()))
}

/// Whether one of these keys is the other with "un", "im" or the like in front.
fn is_opposite(a: &str, b: &str) -> bool {
    let is_around = |long: &str, short: &str| OPPOSITES.iter().any(|prefix| long.strip_prefix(prefix) == Some(short));
    is_around(a, b) || is_around(b, a)
}

/// Whether the last of these words is only a hesitation. "Like" is one between commas: "it was, like, big".
fn is_hesitation(words: &[&str]) -> bool {
    let Some((word, before)) = words.split_last() else { return false };
    let key = sound::key(word);
    let is_between_commas = || word.ends_with(',') && before.last().is_some_and(|word| word.ends_with(','));
    HESITATIONS.contains(&key.as_str()) || (key == "like" && is_between_commas())
}

/// Whether the model may write `to` for `from`, which came after the words `before`.
fn allows(lists: &WordLists, before: &[&str], from: &[&str], to: &[&str]) -> bool {
    let so_far = [before, from].concat();
    let is_hesitation = |i: usize| is_hesitation(&so_far[..=before.len() + i]);
    let (old, new) = (keys(from), keys(to));
    if to.is_empty() {
        // Digits aren't a stutter: "5 5" can be a code.
        let last = before.last().map(|word| sound::key(word)).filter(|key| !key.contains(char::is_numeric));
        return (0..old.len()).all(|i| is_hesitation(i) || Some(&old[i]) == last.as_ref());
    }
    if from.is_empty() || !from.iter().filter_map(|word| exact(word)).eq(to.iter().filter_map(|word| exact(word))) {
        return false;
    }
    let has_opposite = old.iter().any(|a| new.iter().any(|b| is_opposite(a, b)));
    let old: String = (0..old.len()).filter(|i| !is_hesitation(*i)).map(|i| old[i].as_str()).collect();
    let joined = new.concat();
    if old == joined {
        return true;
    }
    if has_opposite {
        return false;
    }
    // A term from the dictionary may sound a bit less like what was heard.
    let is_term = || {
        lists.terms().any(|term| {
            let term = keys(&term.split_whitespace().collect::<Vec<_>>());
            new.iter().all(|key| term.contains(key))
        })
    };
    sound::likeness(&old, &joined) >= ALIKE || (sound::is_alike(&old, &joined) && is_term())
}

/// The words that stay, as pairs of positions, so that as many as possible do.
pub(crate) fn matches<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    // How many words can stay from each pair of positions on.
    let mut best = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            best[i][j] = if a[i] == b[j] { best[i + 1][j + 1] + 1 } else { best[i + 1][j].max(best[i][j + 1]) };
        }
    }
    let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            pairs.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if best[i + 1][j] >= best[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}
