//! Finds how people write addresses: a street with its house number, and the postcode. Most postcodes are plain
//! numbers, so those only count behind a street. The town stays, because that says little about a person.

use std::{collections::BTreeSet, sync::LazyLock};

use regex::{Captures, Regex};

use crate::{
    countries::{Country, format},
    dates::languages,
    languages::Language,
    numbers::Finder,
    text::{END, START, Span, end_of, find_all, last_group, matches, regex},
};

/// English has the number first. The loose ones are ordinary words too, so those need a postcode somewhere behind them.
const ENGLISH: &str =
    "street|st|road|rd|avenue|ave|lane|ln|boulevard|blvd|crescent|cres|terrace|parkway|pkwy|highway|hwy|mews|gardens";
const LOOSE_ENGLISH: &str =
    "drive|dr|court|ct|way|square|sq|place|pl|close|row|hill|grove|park|walk|green|loop|circle|cir|trail|marg|nagar";
/// These end like a street.
#[rustfmt::skip]
const NOT_STREETS: [&str; 14] = [
    "onderweg", "unterweg", "overweg", "oorweg", "beweg", "linksweg", "rechtsweg",
    "arbeitsplatz", "parkplatz", "speicherplatz", "steckplatz", "stellplatz", "vorring", "storing",
];
/// With four digits in front these look like a Dutch postcode. The last three are never in one.
const UNITS: [&str; 10] = ["KB", "MB", "GB", "TB", "HZ", "KW", "PK", "SA", "SD", "SS"];
const PO_BOX: &str = r"postbus|p\.? ?o\.? ?box|postfach|boîte postale|apartado(?: de correos)?|caixa postal|casella postale|skrytka pocztowa|postboks|postbox|posta kutusu|pf\.|τ\.θ\.|а/я";

const PARTICLE: &str = "(?i:van|von|vom|zum|zur|de|den|der|des|du|da|do|dos|das|di|del|dei|della|delle|dello|het|'t|ten|ter|la|le|les|los|las|el|y|e|en|op|aan|sur|of|the|und|i|a|al)";
const NAME: &str = r"(?:\p{Lu}|[dlDL]['’])[\p{L}\p{M}'’.-]*";
/// What can be inside the name of a street without a capital. It can't be the first word, because in "a fault in de
/// Dorpsstraat" that's a part of the sentence.
const INSIDE: &str = "(?:van|von|vom|de|den|der|des|het|'t|ten|ter|la|le)";

/// The words that these patterns have together, whatever their capitals.
fn either(words: impl Iterator<Item = &'static str>) -> Option<String> {
    let words: BTreeSet<_> = words.filter(|words| !words.is_empty()).collect();
    (!words.is_empty()).then(|| format!("(?i:{})", words.into_iter().collect::<Vec<_>>().join("|")))
}

/// What has to be behind a street and its house number.
#[derive(Clone, Copy, PartialEq)]
enum Behind {
    Anything,
    Postcode,
    /// Any street can be a name alone, but then only with a comma and a postcode that isn't a year.
    CommaAndPostcode,
}

/// Finds postal addresses as people write them in these countries.
pub fn addresses(countries: &[Country]) -> Finder {
    let languages: Vec<_> = languages(countries).collect();
    let mut finders = Vec::<Finder>::new();
    let mut add = |pattern: &str| {
        let pattern = regex(pattern);
        finders.push(Box::new(move |text| find_all(&pattern, text).collect()));
    };

    // Postcodes that count without a street.
    let clear = |postcode: fn(&Country) -> &'static str| {
        let clear: Vec<_> = countries.iter().map(postcode).filter(|postcode| !postcode.is_empty()).collect();
        (!clear.is_empty()).then(|| clear.join("|"))
    };
    let own = clear(|country| country.clear_postcode);
    let behind_town = clear(|country| country.town_postcode);
    own.iter().for_each(|own| add(&format!("{START}({own}){END}")));
    behind_town.iter().for_each(|postcode| add(&format!(r"\p{{L}},? ({postcode}){END}")));
    clear(|country| country.coded_postcode).iter().for_each(|coded| add(&format!(r"{START}({coded}) \p{{Lu}}")));
    languages.iter().filter(|language| !language.addresses.is_empty()).for_each(|language| add(language.addresses));

    let plain = countries.iter().filter(|country| !country.postcode.is_empty());
    let plain = plain.map(|country| format!("(?:{}?[- ])?{}", country.code, format(country.postcode)));
    // Without any, this finds nothing.
    let plain = plain.reduce(|one, other| one + "|" + &other).unwrap_or(r"[^\s\S]".to_owned());
    // A town comes after it, or before it in some countries.
    let postcode = regex(&format!(r"^((?:,|;)?\s{{1,3}}(?:{plain}))(?:,? \p{{Lu}}|\s*$|\s*[\n.)])"));
    // Here the number is behind the street. Ordinals and years are part of names too: Rue du 11 Novembre.
    let names = format!(r"(?: (?:\d{{1,2}}(?:[\p{{L}}ºª]|\.)? )?(?:{PARTICLE}|{NAME})){{1,6}}");
    let before = format!(r"(?:(?:{NAME}|van|von|'[ts]|\d{{1,2}}(?:e|de|ste|\.)) (?:(?:{INSIDE}|{NAME}) ){{0,2}})?");
    let words = |part: fn(&Language) -> &'static str| either(languages.iter().map(|language| part(language)));
    let streets = [
        (words(|l| l.ends).map(|ends| format!(r"{before}[\p{{L}}\p{{M}}'’-]*{ends}")), Behind::Anything),
        (
            words(|l| l.capital_ends).map(|ends| format!(r"{before}\p{{Lu}}[\p{{L}}\p{{M}}'’-]+{ends}")),
            Behind::Anything,
        ),
        (words(|l| l.starts).map(|starts| format!("{starts}{names}")), Behind::Anything),
        (words(|l| l.last).map(|last| format!("(?:{NAME} ){{1,3}}{last}")), Behind::Anything),
        (words(|l| l.loose).map(|loose| format!("{loose}{names}")), Behind::Postcode),
        (Some(format!("{NAME}(?: (?:{INSIDE}|{NAME})){{0,3}}")), Behind::CommaAndPostcode),
    ];
    for (street, behind) in streets {
        let Some(street) = street else { continue };
        let pattern = regex(&format!(r"{START}({street}),? (?:(?i:nr|no|n[°º]|num|д|буд|№)[.:]? ?)?(\d)"));
        let postcode = postcode.clone();
        finders.push(Box::new(move |text| {
            let address = |captures: Captures| {
                let (street, number) = (captures.get(1)?, captures.get(2)?);
                let end = house_number(text, number.start())?;
                let whole = end_with(&postcode, text, end);
                let counts = match behind {
                    Behind::Anything => true,
                    Behind::Postcode => whole > end,
                    Behind::CommaAndPostcode => {
                        whole > end && text[end..].starts_with(',') && !is_year(&text[end + 1..])
                    }
                };
                let street_name = street.as_str().to_lowercase();
                (counts && !NOT_STREETS.iter().any(|word| street_name.ends_with(word))).then_some(street.start()..whole)
            };
            matches(&pattern, text).filter_map(address).collect()
        }));
    }

    // Here the number is in front. French people often leave out the capitals.
    let french = languages.iter().filter(|language| ["fr", "vi"].contains(&language.code));
    let french = either(french.flat_map(|language| [language.starts, language.loose])).map(|kinds| {
        let name = format!(r"(?: {PARTICLE}){{0,4}} (?:[dl]['’])?[\p{{L}}\p{{M}}'’-]{{2,}}");
        format!(r"{START}(\d{{1,5}}(?: ?(?:bis|ter|[a-zA-Z]))?,? {kinds}(?:{name}(?:{names})?|{names})){END}")
    });
    let english = |kinds: &str| {
        let apartment = r"(?:,? (?:(?i:apt|apartment|flat|suite|ste|unit)\.? ?|#)[a-zA-Z\d]{1,5})?";
        format!(
            r"{START}(\d{{1,5}}[a-zA-Z]?,?(?: (?:{NAME}|\d{{1,3}}(?:st|nd|rd|th))){{1,3}} (?i:{kinds})\.?(?: (?:[NS]?[EW]|[NS]))?{apartment}){END}"
        )
    };
    let speaks_english = languages.iter().any(|language| language.code == "en");
    let anywhere: Vec<_> = [own, behind_town].into_iter().flatten().collect();
    if speaks_english {
        // In some countries a town is in between.
        let behind_town = regex(&format!(r" (?i:{ENGLISH})\.?, \p{{Lu}}[^\d\n]{{1,40}} ({plain}){END}"));
        finders.push(Box::new(move |text| find_all(&behind_town, text).collect()));
    }
    if speaks_english {
        let street = regex(&english(LOOSE_ENGLISH));
        let clear = (!anywhere.is_empty())
            .then(|| regex(&format!(r"^[^\d]{{0,60}}?[^\p{{L}}\p{{N}}](?:{}){END}", anywhere.join("|"))));
        // A plain postcode can be any number, so that needs a comma and a town in front.
        let plain = regex(&format!(r"^, \p{{Lu}}[^\d\n]{{1,40}} ({plain}){END}"));
        finders.push(Box::new(move |text| {
            let address = |street: Span| {
                let rest = &text[street.end..];
                if clear.as_ref().is_some_and(|clear| clear.is_match(rest)) {
                    return vec![street];
                }
                let Some(postcode) = plain.captures(rest).map(|captures| last_group(&captures)) else { return vec![] };
                let postcode = street.end + postcode.start..street.end + postcode.end;
                vec![street, postcode]
            };
            find_all(&street, text).flat_map(address).collect()
        }));
    }
    let po_box = format!(r"{START}((?i:{PO_BOX})[: ]{{1,2}}\d{{1,6}}){END}");
    for pattern in [french, speaks_english.then(|| english(ENGLISH)), Some(po_box)].into_iter().flatten() {
        let (pattern, postcode) = (regex(&pattern), postcode.clone());
        finders.push(Box::new(move |text| {
            find_all(&pattern, text).map(|found| found.start..end_with(&postcode, text, found.end)).collect()
        }));
    }
    if countries.iter().any(|country| country.code == "NL") {
        finders.push(Box::new(dutch_postcodes));
    }
    Box::new(move |text| finders.iter().flat_map(|find| find(text)).collect())
}

/// The end of the postcode behind something that ends at `end`, or else `end` itself.
fn end_with(postcode: &Regex, text: &str, end: usize) -> usize {
    let is_postcode = |whole: &usize| !UNITS.iter().any(|unit| text[end..*whole].ends_with(unit));
    end_of(postcode, text, end).filter(is_postcode).unwrap_or(end)
}

fn is_year(text: &str) -> bool {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*20[1-4]\d "));
    YEAR.is_match(text)
}

/// The end of the house number at `at`, if there's one.
fn house_number(text: &str, at: usize) -> Option<usize> {
    // With a colon after it, it's a time, and with a percent sign a share.
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"^(\d{1,5}(?:[ -]?[a-zA-ZА-Яа-я]|[-/]\d{1,4}[a-zA-Z]?)?)(?:$|[^\p{L}\p{N}:., %]|[:.,](?:$|[^\d])| (?:$|[^%]))",
        )
    });
    static BOX: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r"^( (?i:bus|bte|box) ?[a-zA-Z\d]{{1,4}}){END}")));
    let end = end_of(&NUMBER, text, at)?;
    Some(end_of(&BOX, text, end).unwrap_or(end))
}

/// Finds Dutch postcodes, with the house number in front or behind. In lower case it needs one, and so does something
/// that's also an amount: "1024 MB".
fn dutch_postcodes(text: &str) -> Vec<Span> {
    static POSTCODE: LazyLock<Regex> = LazyLock::new(|| {
        regex(&format!(
            r"{START}(?P<house>\d{{1,5}}(?:[ -]?[a-zA-Z]|-\d{{1,4}})?,?\s{{1,3}})?(?P<postcode>[1-9]\d{{3}}(?: ?[A-Z]{{2}}|[a-z]{{2}})){END}"
        ))
    });
    let address = |captures: Captures| {
        let postcode = captures.name("postcode")?;
        let start = captures.name("house").map_or(postcode.start(), |house| house.start());
        let number = text[postcode.end()..].strip_prefix(' ').and_then(|_| house_number(text, postcode.end() + 1));
        let letters = &postcode.as_str()[postcode.len() - 2..];
        let is_lower = letters.starts_with(|letter: char| letter.is_ascii_lowercase());
        let is_unit = UNITS.contains(&letters.to_uppercase().as_str());
        let is_never = is_unit && (is_lower || letters.starts_with('S'));
        let has_number = start < postcode.start() || number.is_some();
        (!is_never && (has_number || !(is_lower || is_unit))).then_some(start..number.unwrap_or(postcode.end()))
    };
    matches(&POSTCODE, text).filter_map(address).collect()
}
