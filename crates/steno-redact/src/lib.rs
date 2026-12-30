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

    /// Goes on with the [stand-ins](Session::stand_ins) of an earlier session. They keep their meaning, also when their kind
    /// isn't hidden any more, and whatever is new gets another number.
    pub fn session_from(&self, kept: impl IntoIterator<Item = (String, String)>) -> Session {
        let mut session = self.session();
        for (stand_in, detail) in kept {
            // What looked like a stand-in in the text itself only keeps its number taken.
            if key(&detail) != stand_in
                && let Some((kind, number)) = parts(&stand_in)
            {
                if self.finders.iter().any(|(there, _)| *there == kind) && !STAND_IN.is_match(&detail) {
                    session.known.learn(&detail, kind);
                }
                session.stand_ins.insert((kind.label(), detail.clone()), format!("[{} {number}]", kind.label()));
            }
            session.details.insert(stand_in, detail);
        }
        session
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
static STAND_IN: LazyLock<Regex> = LazyLock::new(|| regex(&format!("(?i){}", stand_in_pattern())));

fn stand_in_pattern() -> String {
    let labels = Kind::ALL.map(Kind::label).join("|").replace(' ', r"\s{1,3}");
    let inside = format!(r"\s{{0,3}}(?:{labels})\s{{1,3}}\d+\s{{0,3}}");
    format!(r"\\\[{inside}\\\]|\[{inside}\]")
}

/// Every stand-in as `free`, unless it is in an address. Whoever opens an address tells its server all that is in there, so a
/// text that somebody else wrote could send a detail away with one click. An address also is what Markdown and HTML make one:
/// `https:x` is enough for that, and so is `&#104;ttps&colon;x` where a link has its target. Such a target ends at a space,
/// but not at one of the wider spaces.
static OUTSIDE_ADDRESSES: LazyLock<Regex> = LazyLock::new(|| {
    let stand_in = stand_in_pattern();
    let target = r"\](?:\(|:)\s*";
    let tag = r#"<[a-z][a-z\d+.-]*[\s/:](?:"[^"]*"|'[^']*'|[^<>"'])*>"#;
    let rest = format!(r"(?:{stand_in}|[^ \t\r\n\x0b\x0c])*");
    regex(&format!(r"(?i)(?P<free>{stand_in})|{target}<[^>\n]*|{tag}|(?:{target}|//|https?:|\bwww\.){rest}"))
});

/// What's the same in every way to write a stand-in, or the start of one.
fn key(stand_in: &str) -> String {
    let counts = |character: &char| !character.is_whitespace() && *character != '\\';
    stand_in.chars().filter(counts).flat_map(char::to_lowercase).collect()
}

/// The kind and the number in such a [`key`].
fn parts(key: &str) -> Option<(Kind, &str)> {
    Kind::ALL.into_iter().find_map(|kind| {
        let number = key.strip_prefix(&*self::key(&format!("[{}", kind.label())))?.strip_suffix(']')?;
        Some((kind, number))
    })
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
            let (kind, _) = parts(&key)?;
            Some((kind, self.details.get(&key)?.clone()))
        };
        let free = OUTSIDE_ADDRESSES.captures_iter(answer).filter_map(|found| found.name("free"));
        let mut found: Vec<_> = free.filter_map(detail).collect();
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

    /// Puts the real details back in a whole answer. A stand-in that this session never made stays as it is, and so does one
    /// in an address, because opening that would send the detail away.
    pub fn restore(&self, answer: &str) -> String {
        let real = |found: &Captures| {
            let detail = found.name("free").and_then(|free| self.details.get(&key(free.as_str())));
            detail.map_or(found[0].to_owned(), String::clone)
        };
        OUTSIDE_ADDRESSES.replace_all(answer, real).into_owned()
    }

    /// Everything to keep of this session, for [`Redactor::session_from`]: what stands in, and for what.
    pub fn stand_ins(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.details.iter().map(|(stand_in, detail)| (&**stand_in, &**detail))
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
            let kind = parts(&key).map(|(kind, _)| kind);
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
