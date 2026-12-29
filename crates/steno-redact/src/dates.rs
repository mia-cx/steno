//! Finds dates as people write them.

use crate::{
    countries::Country,
    languages::{LANGUAGES, Language},
    numbers::Finder,
    text::{find_all, regex},
};

/// The languages of these countries.
pub fn languages<'a>(countries: &'a [Country]) -> impl Iterator<Item = &'static Language> + 'a {
    LANGUAGES.iter().filter(|language| countries.iter().any(|country| country.languages.contains(&language.code)))
}

/// Short names of months that are ordinary words in another language, so those need a year.
const ORDINARY: [&str; 5] = ["out", "set", "des", "ago", "pro"];

/// Finds dates in the languages of these countries, and in English.
pub fn dates(countries: &[Country]) -> Finder {
    let english = LANGUAGES.iter().filter(|language| language.code == "en");
    let mut months: Vec<&str> =
        languages(countries).chain(english).flat_map(|language| language.months.split('|')).collect();
    months.extend(["mrt", "sept"]);
    months.retain(|month| !month.is_empty());
    // The first that fits counts, so "march" goes before "mar".
    months.sort_by_key(|month| std::cmp::Reverse(month.len()));
    let any = format!(r"(?:{})\.?", months.join("|"));
    months.retain(|month| !ORDINARY.contains(month));
    let clear = format!("(?:{})", months.join("|"));

    const DAY: &str = r"(?:0?[1-9]|[12]\d|3[01])";
    const MONTH: &str = "(?:0?[1-9]|1[0-2])";
    const YEAR: &str = r"(?:19|20)\d{2}";
    const OF: &str = "(?:[ -]|,? (?:of|de|del|di) )";
    let day_of = format!("{DAY}(?:\\.|e|er|st|nd|rd|th|º|°|년)?{OF}");
    let (before, after) = (r"(?:^|[^\d])", r"(?:[^\d]|$)");
    let word_ends = r"(?:[^\p{L}\p{M}\d]|$)";
    let mut patterns = vec![
        // A year in front, also as Hungarians and Koreans write it.
        format!(r"{before}({YEAR}(?:-{MONTH}-{DAY}|/{MONTH}/{DAY}|\.{MONTH}\.{DAY}|\. ?{MONTH}\. ?{DAY}\.?)){after}"),
        // With dots only a full year, because 10.0.12 is more often a version or an address.
        format!(
            r"(?:^|[^\d.])({DAY}(?:-{MONTH}-(?:\d{{4}}|\d{{2}})|/{MONTH}/(?:\d{{4}}|\d{{2}})|\. ?{MONTH}\. ?\d{{4}})){after}"
        ),
        format!(r"{before}({day_of}{any}{OF}\d{{4}}){after}"),
        format!(r"{before}(?:({day_of}{clear}\.?,?[ -]\d{{4}}){after}|({day_of}{clear}\.?){word_ends})"),
        format!(
            r"(?:^|[^\p{{L}}\p{{N}}])(?:({clear}\.? {DAY}(?:st|nd|rd|th)?,? \d{{4}}){after}|({clear}\.? {DAY}(?:st|nd|rd|th)?){word_ends})"
        ),
        format!(r"{before}({YEAR}\.? {any} {DAY}\.?){after}"),
        r"((?:\d{4}|\d{2}) ?[年년] ?\d{1,2} ?[月월] ?\d{1,2} ?[日일号號])".to_owned(),
    ];
    if countries.iter().any(|country| country.month_first) {
        patterns
            .push(format!(r"(?:^|[^\d.])({MONTH}(?:-{DAY}-(?:\d{{4}}|\d{{2}})|/{DAY}/(?:\d{{4}}|\d{{2}}))){after}"));
    }
    let patterns: Vec<_> = patterns.iter().map(|pattern| regex(&format!("(?i){pattern}"))).collect();
    Box::new(move |text| patterns.iter().flat_map(|pattern| find_all(pattern, text)).collect())
}
