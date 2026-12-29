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
mod languages;
mod names;
mod numbers;
mod secrets;
mod text;

use std::{
    cmp::Reverse,
    collections::HashMap,
    fmt,
    sync::{Arc, LazyLock},
};

use regex::{Captures, Regex};

pub use countries::Country;
use names::People;
use numbers::Finder;
use text::{Readable, Span, regex};

/// A kind of private detail, which the owner can turn on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

/// Everything that looks like a stand-in, also when it was in the text already.
static STAND_IN: LazyLock<Regex> = LazyLock::new(|| {
    let labels = Kind::ALL.map(Kind::label).join("|");
    regex(&format!(r"\[({labels}) \d+\]"))
});

/// The stand-ins of one Call or one request. Only text that's exactly the same gets the same one, because otherwise it
/// isn't clear what to put back. So "Pieter" and "Pieter Jansen" have two.
pub struct Session {
    redactor: Redactor,
    people: People,
    /// The real text for each stand-in.
    details: HashMap<String, String>,
    /// The stand-in for each label and real text.
    stand_ins: HashMap<(&'static str, String), String>,
    /// The last number each label got.
    counts: HashMap<&'static str, usize>,
}

impl Session {
    /// The text with a stand-in for each private detail. A name from an earlier text is found again without the rest
    /// of it, and without capitals.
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
        let real = |found: &Captures| self.details.get(&found[0]).map_or(found[0].to_owned(), String::clone);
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
        // What starts first and is the longest says what it is. The rest of what overlaps goes along, so that one
        // kind doesn't leave a piece of what another one found.
        found.sort_by_key(|(span, _)| (span.start, Reverse(span.end)));
        let mut merged: Vec<(Span, Kind)> = Vec::new();
        for (span, kind) in found {
            match merged.last_mut() {
                Some((last, _)) if span.start < last.end => last.end = last.end.max(span.end),
                _ => merged.push((span, kind)),
            }
        }
        merged.into_iter().map(|(span, kind)| (readable.origin(span), kind)).collect()
    }

    /// Adds text without private details to `hidden`. Something in it can look like a stand-in. Then no detail gets
    /// that one anymore, or when one has it already, the text gets a stand-in itself.
    fn keep(&mut self, text: &str, hidden: &mut String) {
        let mut done = 0;
        for captures in STAND_IN.captures_iter(text) {
            let found = captures.get_match();
            let real = self.details.entry(found.as_str().to_owned()).or_insert_with(|| found.as_str().to_owned());
            if real != found.as_str() {
                let kind = Kind::ALL.into_iter().find(|kind| kind.label() == &captures[1]);
                *hidden += &text[done..found.start()];
                *hidden += self.stand_in(kind.expect("the pattern has the labels").label(), found.as_str());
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
                if !self.details.contains_key(&stand_in) {
                    self.details.insert(stand_in.clone(), real.to_owned());
                    return stand_in;
                }
            }
        })
    }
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
        let can_go_on =
            |start: &str| session.details.keys().any(|key| key.len() > start.len() && key.starts_with(start));
        let ready = self.held.rfind('[').filter(|&at| can_go_on(&self.held[at..])).unwrap_or(self.held.len());
        let rest = self.held.split_off(ready);
        session.restore(&std::mem::replace(&mut self.held, rest))
    }

    /// What's left when the answer ends.
    pub fn finish(self) -> String {
        self.held
    }
}
