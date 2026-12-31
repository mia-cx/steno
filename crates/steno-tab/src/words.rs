//! The owner's own words, learned by counting. Fast enough to finish one before a model is asked.

use std::collections::{BTreeMap, HashMap};

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

use crate::Time;
use crate::field::Place;
use crate::history::{How, Passage};
use crate::text::tail;

/// How many words back count as the context of a word.
const CONTEXT: usize = 4;
/// Enough characters to hold [`CONTEXT`] words.
const CONTEXT_CHARACTERS: usize = 300;
/// A word has to be seen this often before it is suggested, so that one typo doesn't become a word.
const LEAST_EVIDENCE: f64 = 2.0;
/// How far the best word has to be ahead of the next one. Otherwise the model decides.
const LEAST_LEAD: f64 = 0.25;
/// So many letters of a name from the dictionary have to be there before it is likelier than any other word. With its own
/// capital one less is enough.
const NAME_LETTERS: usize = 4;
/// How often a phrase has to be seen, and how much of all that ever followed it has to be this word.
const PHRASE_EVIDENCE: f64 = 3.0;
const PHRASE_SHARE: f64 = 0.7;
const WEEK: Time = 7.0 * 24.0 * 60.0 * 60.0;

/// Learns which word the owner writes after which, to finish the one that is half typed, or a phrase that they repeat.
///
/// It keeps every learned word in the order it was written, and looks through all of them for each suggestion. Half a
/// million words take 40 MB, a quarter of a second to learn and 1 to 25 ms to look through, so there is nothing to
/// store: build it from the passages in the history at every start, and again after the owner deletes some.
#[derive(Debug, Default)]
pub struct WordModel {
    words: Vec<Word>,
    /// The place of each word in `words`, by its plain form.
    ids: HashMap<String, usize>,
    places: Vec<Place>,
    written: Vec<Written>,
    /// The plain form of each word that the owner removed, and when.
    removed: HashMap<String, Time>,
}

#[derive(Debug)]
struct Word {
    plain: String,
    /// The ways it was written, such as "StenoTab" and "stenotab", with the evidence for each.
    spellings: BTreeMap<String, f64>,
}

/// One word at one moment.
#[derive(Debug)]
struct Written {
    /// `None` separates two passages.
    word: Option<usize>,
    /// `None` when the word only stood before what was learned.
    how: Option<How>,
    place: usize,
    at: Time,
}

/// A word that the owner uses, for the list in settings.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownWord {
    pub text: String,
    /// How sure it is. Words that were suggested and undone go below zero.
    pub evidence: f64,
    pub last_seen: Time,
}

#[derive(Debug, Default)]
struct Evidence {
    total: f64,
    here: f64,
    bonus: f64,
    last_seen: Time,
}

impl How {
    /// Undoing one suggestion weighs more than taking one.
    fn weight(self) -> f64 {
        match self {
            Self::Typed => 1.0,
            Self::TypedAlong => 1.5,
            Self::Taken => 2.5,
            Self::Undone => -4.0,
        }
    }
}

impl WordModel {
    /// Learns nothing about these words from before the owner removed them. Whoever writes one again teaches it anew.
    pub fn without<'a>(removed: impl IntoIterator<Item = (&'a String, &'a Time)>) -> Self {
        let mut model = Self::default();
        for (word, at) in removed {
            // "Dahlia" and "dahlia" can both be in there, each with its own moment.
            let last = model.removed.entry(plain(word)).or_insert(*at);
            *last = last.max(*at);
        }
        model
    }

    /// Whether the owner removed a word that is in here. Then no model gets to read it either.
    pub fn is_removed(&self, passage: &Passage) -> bool {
        // A suggestion can finish a word that was half there.
        let text = || [passage.before.as_str(), &passage.text].concat();
        !self.removed.is_empty() && tokens(&text()).iter().any(|(_, token)| self.lacks(token, passage.at))
    }

    fn lacks(&self, token: &str, at: Time) -> bool {
        !self.removed.is_empty() && self.removed.get(&plain(token)).is_some_and(|removed| at <= *removed)
    }

    /// Learns the words in a passage. When it finishes a word that was there before, it learns the whole word.
    pub fn learn(&mut self, passage: &Passage) {
        let before = tail(&passage.before, CONTEXT_CHARACTERS);
        let text = [before, &passage.text].concat();
        let tokens = tokens(&text);
        let new = tokens.iter().position(|(end, _)| *end > before.len()).unwrap_or(tokens.len());
        if new == tokens.len() {
            return;
        }
        let place = self.places.iter().position(|place| *place == passage.place).unwrap_or_else(|| {
            self.places.push(passage.place.clone());
            self.places.len() - 1
        });
        self.written.push(Written { word: None, how: None, place, at: passage.at });
        for (index, (_, token)) in tokens.iter().enumerate().skip(new.saturating_sub(CONTEXT)) {
            let how = (index >= new).then_some(passage.how);
            let word = (!self.lacks(token, passage.at)).then(|| self.id(token));
            if let (Some(word), Some(how)) = (word, how.filter(|how| *how != How::Undone)) {
                *self.words[word].spellings.entry((*token).into()).or_default() += how.weight();
            }
            self.written.push(Written { word, how, place, at: passage.at });
        }
    }

    /// How the text goes on, when the owner's own writing leaves little doubt: the rest of a half-typed word, or the next
    /// word of a phrase that always goes the same way. Counting is good at that and bad at guessing any other next word, so
    /// the rest is for the model (`docs/research/training-on-the-mac.md`).
    pub fn complete(&self, before: &str, place: &Place, now: Time) -> Option<String> {
        let before = tail(before, CONTEXT_CHARACTERS);
        self.finish(before, place, now).or_else(|| self.next(before))
    }

    fn finish(&self, before: &str, place: &Place, now: Time) -> Option<String> {
        let half = Some(half(before)).filter(|half| !half.is_empty())?;
        let rest = &before[..before.len() - half.len()];
        let context: Vec<_> = tokens(rest).iter().map(|(_, token)| self.ids.get(&plain(token)).copied()).collect();
        let word = self.words[self.find(&context, &plain(half), place, now)?].spelling();
        let ending: String = word.graphemes(true).skip(half.graphemes(true).count()).collect();
        (!ending.is_empty()).then_some(ending)
    }

    /// The rest of a half-typed name that the owner put in the dictionary. Any word that they really wrote and that begins
    /// the same way counts more.
    pub fn finish_name<'a>(&self, before: &str, names: impl Iterator<Item = &'a str>) -> Option<String> {
        let half = half(before);
        let (length, start) = (half.chars().count(), plain(half));
        let has_capital = |name: &str| half.starts_with(char::is_uppercase) && name.starts_with(half);
        let fits =
            |name: &&str| plain(name).starts_with(&start) && length + usize::from(has_capital(name)) >= NAME_LETTERS;
        let endings = names.flat_map(str::split_whitespace).filter(fits);
        let endings = endings.map(|name| name.graphemes(true).skip(half.graphemes(true).count()).collect::<String>());
        let endings: Vec<_> = endings.collect();
        // Of "Noor" and "Noor's" the first one is certain, and then it can be all of it. Of "Noor" and "Noah" none is.
        let ending = endings.iter().min_by_key(|ending| ending.len()).filter(|ending| !ending.is_empty())?;
        let is_certain = endings.iter().all(|other| other.starts_with(ending)) && !self.has_written(&start);
        is_certain.then(|| ending.clone())
    }

    /// Whether the owner wrote a word that begins like this often enough to suggest it.
    fn has_written(&self, start: &str) -> bool {
        let mut evidence = HashMap::<usize, f64>::new();
        for written in &self.written {
            if let (Some(word), Some(how)) = (written.word, written.how)
                && self.words[word].plain.starts_with(start)
            {
                *evidence.entry(word).or_default() += how.weight();
            }
        }
        evidence.values().any(|evidence| *evidence >= LEAST_EVIDENCE)
    }

    /// The next word, when almost nothing else ever came after the last two, as in "kind regards". With less certainty the
    /// model guesses better.
    fn next(&self, before: &str) -> Option<String> {
        let tokens = tokens(before);
        let [.., (_, first), (_, second)] = tokens[..] else { return None };
        let id = |token| self.ids.get(&plain(token)).copied();
        let last = [Some(id(first)?), Some(id(second)?)];
        let mut candidates = BTreeMap::<usize, f64>::new();
        for written in self.written.windows(3) {
            if let (true, Some(word), Some(how)) =
                ([written[0].word, written[1].word] == last, written[2].word, written[2].how)
            {
                *candidates.entry(word).or_default() += how.weight();
            }
        }
        let total: f64 = candidates.values().map(|evidence| evidence.max(0.0)).sum();
        let (word, evidence) = candidates.into_iter().max_by(|left, right| left.1.total_cmp(&right.1))?;
        let word = self.words[word].spelling();
        let is_glued = is_punctuation(word) || before.ends_with(char::is_whitespace);
        let is_sure = evidence >= PHRASE_EVIDENCE && evidence >= PHRASE_SHARE * total;
        is_sure.then(|| if is_glued { word.into() } else { format!(" {word}") })
    }

    /// Every word that it would finish. The first ones save the most letters, so "the" doesn't stand before the names and the
    /// long words that are the owner's own.
    pub fn vocabulary(&self) -> Vec<KnownWord> {
        let mut evidence = BTreeMap::<usize, Evidence>::new();
        for written in &self.written {
            if let (Some(word), Some(how)) = (written.word, written.how) {
                evidence.entry(word).or_default().add(how, 0.0, written.at);
            }
        }
        let known = |(word, evidence): (usize, Evidence)| KnownWord {
            text: self.words[word].spelling().into(),
            evidence: evidence.total,
            last_seen: evidence.last_seen,
        };
        let is_sure = |word: &KnownWord| word.evidence >= LEAST_EVIDENCE && !is_punctuation(&word.text);
        let mut words: Vec<_> = evidence.into_iter().map(known).filter(is_sure).collect();
        let saves = |word: &KnownWord| word.evidence.ln_1p() * word.text.chars().count() as f64;
        words.sort_by(|left, right| {
            saves(right).total_cmp(&saves(left)).then(right.last_seen.total_cmp(&left.last_seen))
        });
        words
    }

    fn id(&mut self, token: &str) -> usize {
        let plain = plain(token);
        *self.ids.entry(plain.clone()).or_insert_with(|| {
            self.words.push(Word { plain, spellings: BTreeMap::new() });
            self.words.len() - 1
        })
    }

    /// The word with this start that follows the longest context that was seen before.
    fn find(&self, context: &[Option<usize>], half: &str, place: &Place, now: Time) -> Option<usize> {
        let fits: Vec<bool> = self.words.iter().map(|word| word.plain.starts_with(half)).collect();
        let likeness: Vec<f64> = self.places.iter().map(|other| place.likeness(other)).collect();
        let mut longest = 0;
        let mut candidates = BTreeMap::<usize, Evidence>::new();
        for (index, written) in self.written.iter().enumerate() {
            let (Some(word), Some(how)) = (written.word, written.how) else { continue };
            if !fits[word] {
                continue;
            }
            let earlier = self.written[..index].iter().rev().map(|written| written.word);
            let same = context.iter().rev().zip(earlier).take(CONTEXT);
            let length = same.take_while(|(left, right)| left.is_some() && *left == right).count();
            if length > longest {
                longest = length;
                candidates.clear();
            }
            if length == longest {
                candidates.entry(word).or_default().add(how, likeness[written.place], written.at);
            }
        }

        let mut scores: Vec<(f64, usize)> = candidates
            .iter()
            .filter(|(_, evidence)| evidence.total >= LEAST_EVIDENCE)
            .map(|(word, evidence)| (evidence.score(now), *word))
            .collect();
        scores.sort_by(|left, right| right.0.total_cmp(&left.0));
        match scores[..] {
            [] => None,
            [(first, _), (second, _), ..] if first - second < LEAST_LEAD => None,
            [(_, word), ..] => Some(word),
        }
    }
}

impl Word {
    /// The way it is written most.
    fn spelling(&self) -> &str {
        self.spellings.iter().max_by(|left, right| left.1.total_cmp(right.1)).map_or(&self.plain, |(text, _)| text)
    }
}

impl Evidence {
    fn add(&mut self, how: How, likeness: f64, at: Time) {
        self.total += how.weight();
        self.here += how.weight().max(0.0) * likeness;
        self.bonus += match how {
            How::Taken => 0.2,
            How::TypedAlong => 0.15,
            How::Typed | How::Undone => 0.0,
        };
        self.last_seen = self.last_seen.max(at);
    }

    fn score(&self, now: Time) -> f64 {
        let freshness = (-(now - self.last_seen).max(0.0) / WEEK).exp();
        self.total.ln_1p() + self.here.ln_1p() * 0.8 + self.bonus + freshness * 0.4
    }
}

/// The word that the text ends in, as far as it is there.
fn half(before: &str) -> &str {
    &before[before.trim_end_matches(|character| is_word(character) || is_joiner(character)).len()..]
}

/// The words and punctuation in a text, each with the place where it ends.
fn tokens(text: &str) -> Vec<(usize, &str)> {
    let mut tokens = Vec::new();
    let mut start = None;
    for (index, character) in text.char_indices() {
        if is_word(character) || (start.is_some() && is_joiner(character)) {
            start.get_or_insert(index);
            continue;
        }
        if let Some(start) = start.take() {
            tokens.push((index, &text[start..index]));
        }
        let end = index + character.len_utf8();
        if is_punctuation(&text[index..end]) {
            tokens.push((end, &text[index..end]));
        }
    }
    tokens.extend(start.map(|start| (text.len(), &text[start..])));
    tokens
}

fn is_word(character: char) -> bool {
    (character.is_alphanumeric() || character == '_' || is_combining_mark(character)) && !is_spaceless(character)
}

/// Letters of languages that put no spaces between words. A whole sentence would count as one word there, so those are
/// for the model.
fn is_spaceless(character: char) -> bool {
    matches!(character,
        // Thai and Lao, Burmese, and Khmer.
        '\u{e00}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}'
        // Japanese and Chinese.
        | '\u{3005}'..='\u{3007}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}' | '\u{ff66}'..='\u{ff9f}' | '\u{20000}'..='\u{3ffff}')
}

/// Belongs to a word when it comes after a letter, as in "don't" and "e-mail".
fn is_joiner(character: char) -> bool {
    matches!(character, '\'' | '’' | '-')
}

fn is_punctuation(token: &str) -> bool {
    matches!(token, "." | "," | "!" | "?" | ";" | ":")
}

/// Without capitals and accents, so that "één" and "Een" count as one word.
fn plain(token: &str) -> String {
    token.nfd().filter(|&character| !is_combining_mark(character)).flat_map(char::to_lowercase).collect()
}
