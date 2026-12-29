//! A description of how the owner writes.

/// Fewer texts than this say nothing about somebody's style.
const FEWEST_TEXTS: usize = 10;

/// Describes the owner's style in the first person for the prompt, or `None` when there is too little to go on.
/// It only counts things, so it is cheap enough to redo after each new text. The latest 200 texts are plenty.
pub fn describe_voice<'a>(texts: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let texts: Vec<&str> = texts.into_iter().map(str::trim).filter(|text| !text.is_empty()).collect();
    if texts.len() < FEWEST_TEXTS {
        return None;
    }
    let words: Vec<&str> = texts.iter().flat_map(|text| text.split_whitespace()).collect();
    let of_texts = |test: fn(&str) -> bool| share(&texts, test);
    let of_words = |test: fn(&str) -> bool| share(&words, test);

    let length = match words.len() as f64 / texts.len() as f64 {
        ..9.0 => "I usually write short, direct messages.",
        ..19.0 => "I usually write concise, medium-length text.",
        _ => "I often write longer, detailed passages.",
    };
    let traits = [
        (true, length),
        (of_texts(starts_in_lowercase) >= 0.4, "I often start casual writing in lowercase."),
        (of_words(|word| word.contains(['\'', '’'])) >= 0.08, "I use contractions frequently."),
        (of_texts(|text| text.ends_with('?')) >= 0.2, "I often ask direct questions."),
        (of_texts(|text| text.ends_with('!')) >= 0.15, "I sometimes use exclamation marks for emphasis."),
        (
            of_texts(|text| text.ends_with(['.', '!', '?'])) < 0.4,
            "I often omit terminal punctuation in casual messages.",
        ),
        (of_texts(|text| text.contains(|c| ('\u{1F300}'..='\u{1FAFF}').contains(&c))) >= 0.1, "I sometimes use emoji."),
        (of_words(is_technical) >= 0.03, "I use technical terms and identifier-style casing when they are relevant."),
    ];
    Some(traits.iter().filter(|(holds, _)| *holds).map(|(_, sentence)| *sentence).collect::<Vec<_>>().join(" "))
}

fn share(items: &[&str], test: fn(&str) -> bool) -> f64 {
    items.iter().filter(|item| test(item)).count() as f64 / items.len() as f64
}

fn starts_in_lowercase(text: &str) -> bool {
    text.chars().find(|character| character.is_alphabetic()).is_some_and(char::is_lowercase)
}

/// Whether a word looks like a name from code, such as `pullRequest`, `snake_case` or `src/main`.
fn is_technical(word: &str) -> bool {
    let letters: Vec<char> = word.chars().filter(|character| character.is_alphabetic()).collect();
    letters.len() >= 3
        && (letters[1..].iter().any(|letter| letter.is_uppercase()) || word.contains(['_', '/']) || word.contains("::"))
}
