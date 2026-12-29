mod common;

use common::{Keys, SECOND, day, turn};
use steno_core::{
    transcript::{SourceId, SpeakerId, Token, Transcript, TurnId},
    turns::Turns,
    word_lists::WordLists,
};
use steno_store::{CallId, Error, Hit, Store};

fn open(folder: &tempfile::TempDir) -> Store {
    Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap()
}

fn token(text: &str, second: u64) -> Token {
    Token { text: text.into(), start: second * SECOND as u64, end: (second * 2 + 1) * SECOND as u64 / 2 }
}

#[test]
fn a_call_goes_on_after_a_crash_with_the_turn_builder() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, "Mic").unwrap();
    let mut turns = Turns::one_person(mic);
    let tokens = [token(" We", 1), token(" start", 2), token(" now", 3)];
    let moment = 4 * SECOND as u64;
    let update = turns.hear_words(&tokens, moment);
    assert!(!update.changes.is_empty());
    let mut shown = Transcript::default();
    shown.apply(update.clone());
    store.save_heard(call, mic, &tokens, &update.changes, moment).unwrap();
    assert_eq!(store.transcript(call, mic).unwrap().growing, shown.growing);
    drop(store);

    let mut store = open(&folder);
    assert!(matches!(store.start_call("Another", day(1)), Err(Error::CallIsRunning)));
    let source = store.resume_call().unwrap().unwrap().sources.remove(0);
    assert_eq!((source.id, source.name.as_str(), source.resume_from), (mic, "Mic", moment));
    assert_eq!(store.tokens(call, mic).unwrap(), tokens);
    let mut transcript = store.transcript(call, mic).unwrap();
    let first = transcript.turns.clone();
    assert_eq!((first.len(), &transcript.growing), (1, &None));

    let mut turns = Turns::one_person(mic).resume(&transcript.turns, moment);
    let more = [token(" And", 20), token(" on", 21)];
    let mut changes = Vec::new();
    for update in [turns.hear_words(&more, 23 * SECOND as u64), turns.finish()] {
        changes.extend(update.changes.clone());
        transcript.apply(update);
    }
    store.save_heard(call, mic, &more, &changes, 23 * SECOND as u64).unwrap();
    assert_eq!(store.transcript(call, mic).unwrap(), transcript);
    assert_eq!(transcript.turns[0], first[0]);
    assert_eq!(transcript.turns[1].text, "And on");
}

#[test]
fn what_was_heard_is_saved_whole_or_not_at_all() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, "Mic").unwrap();
    let (token, changes) = turn(mic, 0, 0, 0, "hello");
    store.save_heard(call, mic, &[token], &changes, 100).unwrap();
    // The Raw Transcript is never rewritten, so a second turn with the same number is refused.
    let (token, changes) = turn(mic, 0, 0, 1, "other");
    assert!(store.save_heard(call, mic, &[token], &changes, 200).is_err());
    assert_eq!(store.call(call).unwrap().sources[0].resume_from, 100);
    assert_eq!(store.tokens(call, mic).unwrap().len(), 1);
    assert_eq!(store.transcript(call, mic).unwrap().turns[0].text, "hello");
}

#[test]
fn joined_speakers_share_a_name_and_the_turns_keep_their_own() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, "Mic").unwrap();
    let speaker = |number| SpeakerId { source: mic, number };
    for number in 0..3 {
        let (token, changes) = turn(mic, number, number, number.into(), "hi");
        store.save_heard(call, mic, &[token], &changes, 0).unwrap();
    }
    store.name_speaker(call, speaker(1), "Anna").unwrap();
    store.join_speakers(call, speaker(1), speaker(0)).unwrap();
    store.join_speakers(call, speaker(0), speaker(2)).unwrap();
    // The other way round says the same thing, and must not make a circle.
    store.join_speakers(call, speaker(2), speaker(1)).unwrap();
    let speakers = store.speakers(call).unwrap();
    for number in 0..3 {
        assert_eq!((speakers.name(speaker(number)), speakers.person(speaker(number))), (Some("Anna"), speaker(2)));
    }
    let numbers: Vec<u32> = store.transcript(call, mic).unwrap().turns.iter().map(|turn| turn.speaker.number).collect();
    assert_eq!(numbers, [0, 1, 2]);

    store.name_speaker(call, speaker(0), "Bob").unwrap();
    assert_eq!(store.speakers(call).unwrap().name(speaker(1)), Some("Bob"));
    store.split_speaker(call, speaker(1)).unwrap();
    let speakers = store.speakers(call).unwrap();
    assert_eq!([0, 1, 2].map(|number| speakers.name(speaker(number))), [Some("Bob"), Some("Anna"), Some("Bob")]);
}

#[test]
fn search_finds_dictations_and_turns_by_words() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let dictation = store.start_dictation("Mail", day(1)).unwrap();
    store.save_dictation(dictation, "um the café opens", "The café opens at 9.").unwrap();
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, "Mic").unwrap();
    let texts = ["The budget is \"fine\"", "明天我们开会讨论预算", "Morgen gibt es Käse im Café"];
    for (number, text) in (0..).zip(texts) {
        let (token, changes) = turn(mic, number, 0, number.into(), text);
        store.save_heard(call, mic, &[token], &changes, 0).unwrap();
    }
    let said = |number| Hit::Turn(call, TurnId { source: mic, number });
    let written = Hit::Dictation(dictation);
    store.save_cleaned(call, TurnId { source: mic, number: 0 }, "The budget is approved").unwrap();
    for (words, hits) in [
        ("cafe", vec![written, said(2)]),
        ("CAFÉ open", vec![written]),
        ("um", vec![written]),
        ("budg", vec![said(0)]),
        ("fine approved", vec![said(0)]),
        ("budget cheese", vec![]),
        ("开会", vec![said(1)]),
        ("会开", vec![]),
        ("\"fine\" OR", vec![]),
        ("budget* (is", vec![said(0)]),
        (" - \" ", vec![]),
    ] {
        assert_eq!(store.search(words, 10).unwrap(), hits, "{words}");
    }
    assert_eq!(store.search("cafe", 1).unwrap(), [written]);
}

#[test]
fn word_lists_and_settings_stay() {
    let folder = tempfile::tempdir().unwrap();
    let lists = WordLists { dictionary: vec!["Nemotron".into()], ..WordLists::default() };
    open(&folder).set_word_lists(&lists).unwrap();
    assert_eq!(open(&folder).word_lists().unwrap(), lists);
    assert_eq!(open(&folder).setting::<u32>("unknown").unwrap(), None);
}

#[test]
fn what_does_not_exist_is_not_found() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let gone: CallId = store.start_call("Plan", day(0)).unwrap();
    store.delete_call(gone).unwrap();
    assert!(matches!(store.call(gone), Err(Error::NotFound)));
    assert!(matches!(store.notes(gone), Err(Error::NotFound)));
    assert!(matches!(store.save_heard(gone, SourceId(0), &[], &[], 0), Err(Error::NotFound)));
}

#[test]
fn the_owner_can_delete_something_tab_learned() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(&folder);
    let [first, second] = [("typed", 1), ("taken", 2)].map(|learned| store.add_learned(&learned).unwrap());
    store.delete_learned(first).unwrap();
    assert_eq!(store.learned::<(String, u32)>().unwrap(), [(second, ("taken".into(), 2))]);
}
