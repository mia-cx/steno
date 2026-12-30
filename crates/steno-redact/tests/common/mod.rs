use steno_redact::{Country, Kind, Redactor};

/// What a model sees of a text, with `[…]` for each stand-in. The answer has to turn back into the text.
pub fn hidden(kind: Kind, country: &str, text: &str) -> String {
    let country = Country::from_code(country).expect(country);
    let mut session = Redactor::new(&[kind], &[country]).session();
    let hidden = session.hide(text);
    // What is in an address stays out of it.
    assert!(hidden.contains("://") || session.restore(&hidden) == text, "{hidden}");
    hidden
        .split('[')
        .map(|part| {
            part.split_once(']')
                .filter(|(label, _)| is_label(label))
                .map_or(part.to_owned(), |(_, rest)| format!("…]{rest}"))
        })
        .collect::<Vec<_>>()
        .join("[")
}

/// Such as `person 1`.
fn is_label(text: &str) -> bool {
    text.rsplit_once(' ').is_some_and(|(_, number)| number.parse::<u32>().is_ok())
}
