use steno_core::word_lists::{Pair, WordLists};

fn pairs(pairs: &[(&str, &str)]) -> Vec<Pair> {
    pairs.iter().map(|(from, to)| Pair { from: from.to_string(), to: to.to_string() }).collect()
}

#[test]
fn corrections_and_the_dictionary_fix_what_was_misheard() {
    let lists = WordLists {
        dictionary: ["Sonnet 4.5", "Café Zuñiga", "Steno", "Alex Smith", "Alyx Smith", "Visual C#"]
            .map(String::from)
            .to_vec(),
        corrections: pairs(&[("Ivy and Bob", "IBM Bob"), ("Ivy", "Ivie"), ("C++", "Rust")]),
        ..WordLists::default()
    };
    let cases = [
        (
            "As great as Sonic 4.5 is, and yes, Sonic 4.5 is the model used by Ivy and Bob",
            "As great as Sonnet 4.5 is, and yes, Sonnet 4.5 is the model used by IBM Bob",
        ),
        // Punctuation around a term stays.
        ("the best (\"sonic 4.5\"), really", "the best (\"Sonnet 4.5\"), really"),
        // Other digits are another thing, and so is a word that sounds different.
        ("Sonic 4.6 and Opus 4.5", "Sonic 4.6 and Opus 4.5"),
        ("Sonic 45 and Sonnet 45", "Sonic 45 and Sonnet 45"),
        // A name that was heard right doesn't become a similar one, whatever their order.
        ("alex smith and alyx smith", "Alex Smith and Alyx Smith"),
        // The end of a sentence keeps two words apart.
        ("I called Alex. Smith called back", "I called Alex. Smith called back"),
        // Punctuation that is part of the term doesn't come twice.
        ("in (visual C#), or visual C.", "in (Visual C#), or Visual C#."),
        // Accents don't matter for how a word sounds.
        ("at cafe Zuniga.", "at cafe Zuniga."),
        ("at café Zuniga.", "at Café Zuñiga."),
        // A term of one word has nothing to compare with.
        ("the stone app", "the stone app"),
        // The longest correction wins, capitals don't matter, and only whole words change.
        ("ivy AND bob's, ivy, Ivylike, poivy", "IBM Bob's, Ivie, Ivylike, poivy"),
        ("C++, not C++11", "Rust, not C++11"),
    ];
    for (heard, expected) in cases {
        assert_eq!(lists.correct(heard), expected);
    }
}

#[test]
fn text_replacements_are_not_replaced_again() {
    let lists = WordLists {
        replacements: pairs(&[("my address", "1 Example Street, see my site"), ("my site", "example.com")]),
        ..WordLists::default()
    };
    assert_eq!(lists.expand("My address or my site?"), "1 Example Street, see my site or example.com?");
    assert_eq!(lists.correct("my site"), "my site");
}
