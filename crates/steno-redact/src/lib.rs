//! Hides private details before text goes to a cloud model, and puts them back in the answer.
//!
//! A [`Redactor`] knows what to look for. Each Call or request gets its own [`Session`], in which a detail always has
//! the same stand-in, such as `[person 1]`. The real details never leave the session.
//!
//! ```
//! use steno_redact::{Country, Kind, Redactor};
//!
//! let netherlands = Country::from_code("NL").unwrap();
//! let mut session = Redactor::new(&[Kind::Name, Kind::Phone], &[netherlands]).session();
//! let hidden = session.hide("Vraag Pieter Jansen, 06-12345678");
//! assert_eq!(hidden, "Vraag [person 1], [phone number 1]");
//! assert_eq!(session.restore("[person 1] is gebeld"), "Pieter Jansen is gebeld");
//! ```

mod addresses;
mod checks;
mod countries;
mod dates;
mod emails;
mod known;
mod languages;
mod names;
mod numbers;
mod secrets;
mod text;

use std::{
    cmp::Reverse,
    collections::{HashMap, hash_map::Entry},
    fmt,
    sync::{Arc, LazyLock},
};

use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};

pub use countries::Country;
use known::Known;
use names::People;
use numbers::Finder;
use text::{Readable, Span, regex};

/// A kind of private detail, which the owner can turn on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Password,
    /// Keys and other long codes.
    Key,
    /// Numbers of bank accounts, and of banks.
    Bank,
    /// The number, security code and expiry date of a payment card.
    Card,
    /// Numbers of people: social security, passports, patients and such.
    Id,
    Name,
    Date,
    /// Streets and postcodes, but not the town.
    Address,
    Phone,
    Email,
}

impl Kind {
    pub const ALL: [Kind; 10] = [
        Kind::Password,
        Kind::Key,
        Kind::Bank,
        Kind::Card,
        Kind::Id,
        Kind::Name,
        Kind::Date,
        Kind::Address,
        Kind::Phone,
        Kind::Email,
    ];
    /// What Steno hides until the owner chooses something else.
    pub const DEFAULT: [Kind; 5] = [Kind::Password, Kind::Key, Kind::Bank, Kind::Card, Kind::Id];

    /// What a stand-in says, so that a model knows what was there.
    fn label(self) -> &'static str {
        match self {
            Kind::Password => "password",
            Kind::Key => "key",
            Kind::Bank => "bank account",
            Kind::Card => "payment card",
            Kind::Id => "ID number",
            Kind::Name => "person",
            Kind::Date => "date",
            Kind::Address => "address",
            Kind::Phone => "phone number",
            Kind::Email => "email address",
        }
    }
}

/// Finds private details of the chosen kinds. Making one takes a while, so keep it until the settings change. A clone
/// is cheap.
#[derive(Clone)]
pub struct Redactor {
    /// Names have no finder here, because the session remembers those.
    finders: Arc<[(Kind, Option<Finder>)]>,
}

impl Redactor {
    /// Hides these kinds of details. Numbers, dates and addresses are found as people write them in these `countries`.
    /// IBANs, cards and phone numbers with a country code are found from everywhere.
    pub fn new(kinds: &[Kind], countries: &[Country]) -> Self {
        let finder = |kind: &Kind| -> (Kind, Option<Finder>) {
            let finder: Finder = match kind {
                Kind::Password => Box::new(secrets::passwords),
                Kind::Key => Box::new(secrets::keys),
                Kind::Bank => numbers::accounts(countries),
                Kind::Card => numbers::cards(countries),
                Kind::Id => numbers::ids(countries),
                Kind::Name => return (*kind, None),
                Kind::Date => dates::dates(countries),
                Kind::Address => addresses::addresses(countries),
                Kind::Phone => numbers::phones(countries),
                Kind::Email => Box::new(emails::emails),
            };
            (*kind, Some(finder))
        };
        Self { finders: kinds.iter().map(finder).collect() }
    }

    /// Starts a Call or a request, with stand-ins of its own.
    pub fn session(&self) -> Session {
        Session {
            redactor: self.clone(),
            people: People::default(),
            known: Known::default(),
            details: HashMap::new(),
            stand_ins: HashMap::new(),
            counts: HashMap::new(),
        }
    }
}

impl Default for Redactor {
    /// Hides [`Kind::DEFAULT`], for the Netherlands.
    fn default() -> Self {
        Self::new(&Kind::DEFAULT, &[Country::from_code("NL").expect("the Netherlands is in the list")])
    }
}

/// Everything that looks like a stand-in, also when it was in the text already. Models write them a little differently:
/// with other capitals, more spaces, or as `\[person 1\]` in Markdown. With only a backslash in front, that backslash is
/// a part of the text around it.
static STAND_IN: LazyLock<Regex> = LazyLock::new(|| {
    let labels = Kind::ALL.map(Kind::label).join("|").replace(' ', r"\s{1,3}");
    let inside = format!(r"\s{{0,3}}(?:{labels})\s{{1,3}}\d+\s{{0,3}}");
    regex(&format!(r"(?i)\\\[{inside}\\\]|\[{inside}\]"))
});

/// What's the same in every way to write a stand-in, or the start of one.
fn key(stand_in: &str) -> String {
    let counts = |character: &char| !character.is_whitespace() && *character != '\\';
    stand_in.chars().filter(counts).flat_map(char::to_lowercase).collect()
}

/// The stand-ins of one Call or one request. Only text that's exactly the same gets the same one, because otherwise it
/// isn't clear what to put back. So "Pieter" and "Pieter Jansen" have two.
///
/// A copy puts back what was hidden until it was made, whatever happens to the first one.
#[derive(Clone)]
pub struct Session {
    redactor: Redactor,
    people: People,
    known: Known,
    /// The real text for the [`key`] of each stand-in.
    details: HashMap<String, String>,
    /// The stand-in for each label and real text.
    stand_ins: HashMap<(&'static str, String), String>,
    /// The last number each label got.
    counts: HashMap<&'static str, usize>,
}

impl Session {
    /// Always hides this from now on wherever it stands alone, also when nothing around it says what it is. This is for
    /// what is known to be private already: somebody who is there, or what a model got to see as a stand-in before. A
    /// name also counts in parts, but only with its capitals, because "Will" is a word too. Kinds that aren't hidden stay
    /// as they are.
    pub fn insist(&mut self, detail: &str, kind: Kind) {
        if self.redactor.finders.iter().all(|(there, _)| *there != kind) {
            return;
        }
        self.known.insist(detail.trim(), kind);
        if kind == Kind::Name {
            let parts = detail.split_whitespace().filter(|part| part.starts_with(char::is_uppercase));
            parts.filter(|part| part.chars().count() > 1).for_each(|part| self.known.insist(part, kind));
        }
    }

    /// The details that [`restore`](Self::restore) puts in this answer, for [`insist`](Self::insist).
    pub fn details_in(&self, answer: &str) -> Vec<(Kind, String)> {
        let detail = |found: regex::Match| {
            let key = key(found.as_str());
            let kind = Kind::ALL.into_iter().find(|kind| key.starts_with(&self::key(&format!("[{}", kind.label()))))?;
            Some((kind, self.details.get(&key)?.clone()))
        };
        let mut found: Vec<_> = STAND_IN.find_iter(answer).filter_map(detail).collect();
        found.sort_by(|one, other| (one.0.label(), &one.1).cmp(&(other.0.label(), &other.1)));
        found.dedup();
        found
    }

    /// The text with a stand-in for each private detail. What was hidden before is found again where it stands alone,
    /// unless it can be an ordinary word. A name is also found without the rest of it, and without capitals.
    pub fn hide(&mut self, text: &str) -> String {
        let mut hidden = String::with_capacity(text.len());
        let mut done = 0;
        for (span, kind) in self.find(text) {
            self.keep(&text[done..span.start], &mut hidden);
            hidden += self.stand_in(kind.label(), &text[span.clone()]);
            done = span.end;
        }
        self.keep(&text[done..], &mut hidden);
        hidden
    }

    /// Puts the real details back in a whole answer. A stand-in that this session never made stays as it is.
    pub fn restore(&self, answer: &str) -> String {
        let real = |found: &Captures| self.details.get(&key(&found[0])).map_or(found[0].to_owned(), String::clone);
        STAND_IN.replace_all(answer, real).into_owned()
    }

    /// Where the private details are, in order and without overlap.
    fn find(&mut self, text: &str) -> Vec<(Span, Kind)> {
        // The digits in one of these can look like any number.
        static UUID: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)[\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12}"));
        let readable = Readable::new(text);
        let without_uuids = UUID.replace_all(&readable.text, |uuid: &Captures| "x".repeat(uuid[0].len()));
        let mut found = Vec::new();
        for (kind, finder) in &*self.redactor.finders {
            let spans = match (kind, finder) {
                (_, None) => self.people.find(&readable.text),
                (Kind::Password | Kind::Email, Some(find)) => find(&readable.text),
                (_, Some(find)) => find(&without_uuids),
            };
            found.extend(spans.into_iter().map(|span| (span, *kind)));
        }
        let found = merged(found);
        for (span, kind) in &found {
            self.known.learn(&readable.text[span.clone()], *kind);
        }
        // The known ones go first, because those have a stand-in already.
        let again = self.known.find(&readable.text);
        let all = merged(again.into_iter().chain(found).collect());
        all.into_iter().map(|(span, kind)| (readable.origin(span), kind)).collect()
    }

    /// Adds text without private details to `hidden`. Something in it can look like a stand-in. Then no detail gets
    /// that one anymore, or when one has it already, the text gets a stand-in itself.
    fn keep(&mut self, text: &str, hidden: &mut String) {
        let mut done = 0;
        for found in STAND_IN.find_iter(text) {
            let key = key(found.as_str());
            let kind = Kind::ALL.into_iter().find(|kind| key.starts_with(&self::key(&format!("[{}", kind.label()))));
            let real = self.details.entry(key).or_insert_with(|| found.as_str().to_owned());
            if let Some(kind) = kind.filter(|_| real != found.as_str()) {
                *hidden += &text[done..found.start()];
                *hidden += self.stand_in(kind.label(), found.as_str());
                done = found.end();
            }
        }
        *hidden += &text[done..];
    }

    fn stand_in(&mut self, label: &'static str, real: &str) -> &str {
        self.stand_ins.entry((label, real.to_owned())).or_insert_with(|| {
            let count = self.counts.entry(label).or_default();
            loop {
                *count += 1;
                let stand_in = format!("[{label} {count}]");
                if let Entry::Vacant(free) = self.details.entry(key(&stand_in)) {
                    free.insert(real.to_owned());
                    return stand_in;
                }
            }
        })
    }
}

/// Joins what overlaps. What starts first and is the longest says what it is, and the rest goes along, so that one kind
/// doesn't leave a piece of what another one found.
fn merged(mut found: Vec<(Span, Kind)>) -> Vec<(Span, Kind)> {
    found.sort_by_key(|(span, _)| (span.start, Reverse(span.end)));
    let mut merged: Vec<(Span, Kind)> = Vec::new();
    for (span, kind) in found {
        match merged.last_mut() {
            Some((last, _)) if span.start < last.end => last.end = last.end.max(span.end),
            _ => merged.push((span, kind)),
        }
    }
    merged
}

/// Leaves out the details, so that they don't end up in a log.
impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Session").field("stand_ins", &self.stand_ins.len()).finish_non_exhaustive()
    }
}

/// Puts the real details back in an answer that comes in pieces, also when a stand-in is split over two of them.
#[derive(Debug, Default)]
pub struct AnswerStream {
    /// The end of what came in, when that can be the start of a stand-in.
    held: String,
}

impl AnswerStream {
    /// Adds a piece of the answer, and returns what can be shown now.
    pub fn push(&mut self, session: &Session, piece: &str) -> String {
        self.held += piece;
        let can_go_on = |start: &str| {
            let start = key(start);
            session.details.keys().any(|key| key.len() > start.len() && key.starts_with(&start))
        };
        let open = self.held.rfind('[').filter(|&at| can_go_on(&self.held[at..])).unwrap_or(self.held.len());
        // A backslash in front can belong to it.
        let ready = open - usize::from(self.held[..open].ends_with('\\'));
        let rest = self.held.split_off(ready);
        session.restore(&std::mem::replace(&mut self.held, rest))
    }

    /// What's left when the answer ends.
    pub fn finish(self) -> String {
        self.held
    }
}
