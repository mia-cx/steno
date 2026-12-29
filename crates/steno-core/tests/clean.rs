use steno_core::{
    clean::{Change, check, next_piece, prompt},
    word_lists::WordLists,
};

fn lists() -> WordLists {
    WordLists { dictionary: ["Sonnet 4.5", "Astra"].map(String::from).to_vec(), ..WordLists::default() }
}

#[test]
fn the_guard_keeps_small_fixes_and_undoes_the_rest() {
    let cases = [
        // Hesitations, stutters, punctuation and capitals.
        ("uh so we we paint it blue", "So we paint it blue.", "So we paint it blue."),
        // Misheard words, and terms from the dictionary that sound a bit less alike.
        (
            "i was edding the file with aster today",
            "I was editing the file with Astra today.",
            "I was editing the file with Astra today.",
        ),
        // "Esther" to "Astra" is only allowed because Astra is in the dictionary.
        (
            "we asked esther about the new plan",
            "We asked Astra about the new plan.",
            "We asked Astra about the new plan.",
        ),
        (
            "we asked esther about the new plan",
            "We asked Oster about the new plan.",
            "We asked esther about the new plan.",
        ),
        // Another word, with the words right beside it as they were.
        (
            "the wall is blue and the door is green",
            "The wall is red, and the door is green.",
            "The wall is blue and the door is green.",
        ),
        // Something left out, and something added.
        (
            "we never paint the door on a rainy day",
            "We paint the door on a rainy day.",
            "we never paint the door on a rainy day.",
        ),
        ("paint the door today", "Paint the door today. Sure, I can help!", "Paint the door today"),
        // Other digits.
        (
            "it costs 45 euros for the whole door",
            "It costs 46 euros for the whole door.",
            "It costs 45 euros for the whole door.",
        ),
    ];
    for (original, answer, expected) in cases {
        assert_eq!(check(&lists(), original, answer).text, expected, "{answer}");
    }
}

#[test]
fn the_guard_undoes_changes_that_turn_the_meaning_around() {
    // Every answer also has an innocent change, "blue" to "Blue", so that a case can't pass by keeping everything.
    let cases = [
        ("version 4.5", "version 45"),
        ("version 45", "version 4.5"),
        ("about 4,5", "about 4.5"),
        ("minus -5", "minus 5"),
        ("minus -5", "minus 5."),
        ("between 3-5", "between 35"),
        ("about 5%", "about 5"),
        ("code 5 5 2", "code 5 2"),
        ("we can", "we can't"),
        ("we can’t", "we can"),
        ("it is", "it isn't"),
        ("we never", "we ever"),
        ("dat is wel", "dat is niet"),
        ("dat is niet", "dat is wel"),
        ("het is geen", "het is een"),
        ("het is een", "het is geen"),
        ("das ist kein", "das ist ein"),
        ("mit einem", "mit keinem"),
        ("ce sera dans", "ce sera sans"),
        ("il dit bas", "il dit pas"),
        ("it is possible", "it is impossible"),
        ("it is uncommon", "it is common"),
        ("they all disagree", "they all agree"),
        ("dat is mogelijk", "dat is onmogelijk"),
        ("i like it", "i it"),
        ("looks like, well", "looks well"),
    ];
    for (heard, changed) in cases {
        let around =
            |part: &str, blue: &str| format!("the wall over there is {blue} now {part} so we paint the door too");
        let checked = check(&lists(), &around(heard, "blue"), &around(changed, "Blue"));
        assert_eq!(checked.text, around(heard, "Blue"), "{heard} -> {changed}");
    }
}

#[test]
fn the_guard_keeps_what_only_looks_like_another_meaning() {
    let cases = [
        // A lost apostrophe, and punctuation around a number.
        ("we cant paint the 4.5 metres (today)", "We can't paint the 4.5 metres, today."),
        ("it takes 5 days, don’t worry", "It takes 5 days. Don't worry!"),
        ("we use gpt-4 for that", "We use GPT 4 for that."),
        // Two forms of one negation, and a prefix that was heard as a word.
        ("wir haben keine blauen und keinen roten", "Wir haben keinen blauen und keinen roten."),
        ("we walk in to an un common house", "We walk into an uncommon house."),
        // "Like" that is only a hesitation, and a stutter.
        ("it was, like, really big and i i like it", "It was really big and I like it."),
        ("i like like the blue one", "I like the blue one."),
        ("we do not not paint it", "We do not paint it."),
    ];
    for (original, answer) in cases {
        assert_eq!(check(&lists(), original, answer).text, answer);
    }
}

#[test]
fn a_translated_or_rewritten_piece_stays_as_it_was() {
    let original = "we hebben de muur blauw geverfd, en morgen doen we de deur";
    for answer in ["We painted the wall blue, and tomorrow we do the door.", "Muur blauw, deur morgen.", ""] {
        let checked = check(&lists(), original, answer);
        assert_eq!(checked.text, original);
        assert!(checked.changes.iter().all(|change| !change.is_kept));
    }
}

#[test]
fn the_guard_tells_what_the_model_wanted() {
    let changes = check(&lists(), "um the wall is blue and dry", "The wall is red and dry").changes;
    let change = |from: &str, to: &str, is_kept| Change { from: from.into(), to: to.into(), is_kept };
    assert_eq!(changes, [change("um", "", true), change("blue", "red", false)]);
}

#[test]
fn the_prompt_holds_the_dictionary_the_context_and_the_language() {
    assert_eq!(
        prompt(&lists(), "Speaker 1: Hoi.", "alles goed", Some("Dutch")),
        "Dictionary: Sonnet 4.5, Astra\n\nConversation so far:\nSpeaker 1: Hoi.\n\nNew piece, in Dutch. Answer in Dutch:\nalles goed"
    );
    assert_eq!(
        prompt(&WordLists::default(), "", "hello", None),
        "Dictionary: empty\n\nConversation so far:\n\n\nNew piece:\nhello"
    );
}

#[test]
fn pieces_are_whole_sentences_of_a_good_length() {
    // `words(3)` is "a a a", and a full stop ends the sentence.
    let words = |count: usize| vec!["a"; count].join(" ");
    let cases = [
        // Too short to clean, until the turn is over.
        (format!("{}. a", words(24)), false, None),
        (format!("{}. a", words(24)), true, Some(25)),
        (String::new(), true, None),
        // The last sentence that fits.
        (format!("{}. {}. a", words(25), words(10)), false, Some(35)),
        (format!("{}. {}", words(25), words(50)), true, Some(25)),
        // No sentence ends in time.
        (words(60), false, None),
        (words(61), false, Some(60)),
    ];
    for (text, is_finished, expected) in cases {
        let piece = next_piece(&text, is_finished);
        assert_eq!(piece.map(|(piece, _)| piece.split_whitespace().count()), expected, "{text}");
        if let Some((piece, rest)) = piece {
            assert_eq!(format!("{piece}{rest}"), text);
        }
    }
}
