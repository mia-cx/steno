//! What a search shows of what it found, and how long that takes.
mod common;
use common::{Keys, day, turn};
use std::time::{Duration, Instant};
use steno_core::transcript::{SpeakerId, TurnId};
use steno_store::{CallId, Hit, NoteLine, NotesText, Store, find_words};

fn open(folder: &tempfile::TempDir) -> Store {
    Store::open(&folder.path().join("store"), &Keys(folder.path().join("keys"))).unwrap()
}

/// What stands out in each result.
fn marked(store: &Store, words: &str) -> Vec<(Hit, Vec<String>)> {
    let hits = store.search(words, 9).unwrap().into_iter();
    let marked = hits.map(|hit| {
        let found = store.found(hit, words).unwrap();
        (hit, found.words.into_iter().map(|place| found.text[place].to_owned()).collect())
    });
    marked.collect()
}

#[test]
fn a_result_has_the_words_the_moment_and_who_said_it() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let dictation = store.start_dictation("Mail", day(1)).unwrap();
    store.save_dictation(dictation, "um the café opens", "The café opens at 9.").unwrap();
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
    for (number, text) in (0..).zip(["the budget is \"fine\"", "明天我们开会，明天讨论", "Morgen gibt es Käse im Café"])
    {
        store.save_heard(call, mic, &turn(mic, number, number, 60 * u64::from(number), text)).unwrap();
    }
    store.save_cleaned(call, TurnId { source: mic, number: 0 }, "The budget is approved.").unwrap();
    let said = |number| Hit::Turn(call, TurnId { source: mic, number });
    let written = Hit::Dictation(dictation);
    for (words, hits) in [
        ("cafe", vec![(written, vec!["café"]), (said(2), vec!["Café"])]),
        // The cleaned text is what the owner reads, and the raw one when only that has the word.
        ("bud", vec![(said(0), vec!["budget"])]),
        ("fine", vec![(said(0), vec!["fine"])]),
        ("um", vec![(written, vec!["um"])]),
        // Two words that begin the same one, and a phrase without spaces.
        ("caf cafe opens", vec![(written, vec!["café", "opens"])]),
        ("明天", vec![(said(1), vec!["明天", "明天"])]),
        ("天我", vec![(said(1), vec!["天我"])]),
    ] {
        let hits: Vec<_> =
            hits.into_iter().map(|(hit, words)| (hit, words.into_iter().map(str::to_owned).collect())).collect();
        assert_eq!(marked(&store, words), hits, "{words}");
    }
    let found = store.found(said(2), "käse").unwrap();
    assert_eq!(found.at, day(0) + Duration::from_secs(120));
    assert_eq!(found.turn, Some((TurnId { source: mic, number: 2 }, SpeakerId { source: mic, number: 2 })));
    assert!(store.found(Hit::Notes(CallId(99)), "x").is_err());
}

#[test]
fn a_result_in_the_notes_is_the_line_with_its_moment() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
    store.save_heard(call, mic, &turn(mic, 0, 4, 60, "we need a zebra")).unwrap();
    let line = |text: &str, at| vec![NoteLine { text: text.into(), at }];
    let text = NotesText {
        summary: "They want a giraffe".into(),
        todos: line("Buy a zebra", Some(60 * common::SECOND as u64)),
        questions: line("Is a zebra or a giraffe for us?", None),
        ..NotesText::default()
    };
    store.save_notes(call, &"state", &text).unwrap();
    let find = |words| {
        let found = store.found(Hit::Notes(call), words).unwrap();
        (found.text, found.at, found.turn.map(|(turn, speaker)| (turn.number, speaker.number)))
    };
    assert_eq!(find("zebra"), ("Buy a zebra".into(), day(0) + Duration::from_secs(60), Some((0, 4))));
    assert_eq!(find("zebra giraffe"), ("Is a zebra or a giraffe for us?".into(), day(0), None));
    assert_eq!(find("want"), ("They want a giraffe".into(), day(0), None));
}

#[test]
fn names_are_found_in_the_same_way() {
    assert_eq!(find_words("Renée, Sam", "sam REN"), Some(vec![0..6, 8..11]));
    for words in ["", " - ", "sam noor", "am"] {
        assert_eq!(find_words("Renée, Sam", words), None, "{words:?}");
    }
}

/// Run it with `--ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn two_hundred_calls_of_an_hour() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    // Four thousand words out of a few syllables.
    let word = |n: u64| -> String {
        let syllable = |n: u64| [b"bcdfghklmnprstvw"[(n % 16) as usize], b"aeiou"[(n / 16 % 5) as usize]];
        let bytes = (0..2 + n % 4).flat_map(|at| syllable(n * 7_919 / 16_u64.pow(at as u32))).collect();
        String::from_utf8(bytes).unwrap()
    };
    let words: Vec<String> = (0..4_000).map(word).collect();
    let mut seed = 1_u64;
    let mut next = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    for number in 0..200 {
        let call = store.start_call("Plan", day(number)).unwrap();
        let mic = store.add_source(call, common::steady("Mic")).unwrap();
        for at in 0..600_u32 {
            // The first words come most often, as in speech.
            let mut word = || {
                let most = 1 + next(4_000);
                words[next(most) as usize].as_str()
            };
            let text: Vec<&str> = (0..15).map(|_| word()).collect();
            store.save_heard(call, mic, &turn(mic, at, 0, u64::from(at) * 6, &text.join(" "))).unwrap();
        }
        store.stop_call(call, day(number)).unwrap();
    }
    for words in ["b", "ba", &words[7], &words[3_000], "b k", "zzz"] {
        let began = Instant::now();
        let hits = store.search(words, 200).unwrap();
        let searched = began.elapsed();
        let found: Vec<_> = hits.into_iter().map(|hit| store.found(hit, words).unwrap()).collect();
        println!("{words}: {} in {searched:.1?}, and {:.1?} with their words", found.len(), began.elapsed());
    }
}
