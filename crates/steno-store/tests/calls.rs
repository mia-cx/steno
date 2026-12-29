mod common;

use common::{Keys, SECOND, day, turn};
use steno_core::{
    transcript::{Activity, SourceId, SpeakerId, Token, Turn, TurnId, Update},
    turns::Turns,
    word_lists::WordLists,
};
use steno_store::{CallId, CallState, Error, Hit, Store};

fn open(folder: &tempfile::TempDir) -> Store {
    Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap()
}

/// What the two speech models do in this order, with moments in tenths of a second.
enum Heard {
    /// Words or parts of them, and until when.
    Words(&'static [(&'static str, u64, u64)], u64),
    /// The words model starts afresh.
    Restart(u64),
    /// Who talks when, and until when. The first number is the model's own for this person.
    Voices(&'static [(u32, u64, u64)], u64),
}

use Heard::{Restart, Voices, Words};

/// Two people. The voices come behind the words, some words come in parts, a full stop comes late, and "a" overlaps "b".
const CALL: [Heard; 17] = [
    Words(&[(" We", 10, 12), (" st", 15, 17)], 18),
    Voices(&[(0, 8, 20)], 20),
    Words(&[("art", 17, 20), (" now", 22, 25), (" no", 27, 29)], 30),
    Restart(30),
    Words(&[(" no", 30, 32), (" no", 33, 35)], 36),
    Voices(&[(0, 20, 24), (1, 25, 36)], 36),
    Words(&[(".", 39, 40)], 41),
    Voices(&[], 50),
    Restart(60),
    Words(&[(" Bob", 70, 74)], 75),
    Words(&[(" a", 80, 84), (" b", 82, 86), (" talks", 88, 92)], 95),
    Voices(&[(1, 68, 83)], 83),
    Voices(&[(1, 83, 95)], 95),
    Restart(96),
    Words(&[(" Ann", 100, 104)], 105),
    Words(&[(" again", 106, 110)], 130),
    Voices(&[(0, 98, 112)], 130),
];

const TENTH: u64 = SECOND as u64 / 10;

fn hear(turns: &mut Turns, heard: &Heard, voices_from: u64, voice: impl Fn(u32) -> u32, words_from: u64) -> Update {
    match heard {
        Words(words, until) => {
            let words = words.iter().filter(|(_, start, _)| start * TENTH >= words_from);
            let token = |(text, start, end): &(&str, u64, u64)| Token {
                text: (*text).into(),
                start: start * TENTH,
                end: end * TENTH,
            };
            turns.hear_words(&words.map(token).collect::<Vec<_>>(), until * TENTH)
        }
        Restart(at) => turns.restart_words(at * TENTH),
        Voices(talks, until) => {
            let talks = talks.iter().filter(|(_, _, end)| end * TENTH > voices_from);
            let activity = |(number, start, end): &(u32, u64, u64)| Activity {
                voice: voice(*number),
                start: (start * TENTH).max(voices_from),
                end: end * TENTH,
                level: 1.0,
            };
            turns.hear_voices(&talks.map(activity).collect::<Vec<_>>(), until * TENTH)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum People {
    One,
    /// After a crash the voices model hears everything again.
    Several,
    /// After a crash the voices model hears no more than the words model.
    SeveralWithoutEarlierVoices,
}

/// Runs the Call above, with a crash after so many steps, and gives every word with its Speaker. After a crash a turn goes
/// on as a new one, so the words are what has to be the same.
fn words_with_crash(after: Option<usize>, people: People) -> Vec<(u32, String)> {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, "Mic").unwrap();
    let new = || if people == People::One { Turns::one_person(mic) } else { Turns::new(mic) };
    let mut turns = new();
    for heard in &CALL[..after.unwrap_or(CALL.len())] {
        let update = hear(&mut turns, heard, 0, |voice| voice, 0);
        store.save_heard(call, mic, &update).unwrap();
    }
    if after.is_some() {
        drop((store, turns));
        // It crashes once more before anything new was heard.
        open(&folder).resume_calls().unwrap();
        store = open(&folder);
        assert!(matches!(store.start_call("Another", day(1)), Err(Error::CallIsRunning)));
        let source = store.resume_calls().unwrap().remove(0).sources.remove(0);
        let from = source.resume_from;
        let is_start = |heard: &Heard| matches!(heard, Restart(at) if at * TENTH == from);
        assert!(from == 0 || CALL.iter().any(is_start), "the words model never started at {from}");

        // Both models hear the audio from there once more, and the voices get other numbers.
        turns = new().resume(&store.transcript(call, mic).unwrap().turns, from);
        let voices_from = if people == People::SeveralWithoutEarlierVoices { from } else { 0 };
        turns.restart_voices(voices_from);
        for heard in &CALL {
            let (is_voices, moment) = match heard {
                Restart(at) => (false, *at),
                Words(_, until) => (false, *until),
                Voices(_, until) => (true, *until),
            };
            if moment * TENTH > if is_voices { voices_from } else { from } {
                let update = hear(&mut turns, heard, voices_from, |voice| 1 - voice, from);
                store.save_heard(call, mic, &update).unwrap();
            }
        }
    }
    store.save_heard(call, mic, &turns.finish()).unwrap();
    let transcript = store.transcript(call, mic).unwrap();
    assert_eq!(transcript.growing, None);
    let words = |turn: Turn| -> Vec<(u32, String)> {
        turn.text.split(' ').map(|word| (turn.speaker.number, word.to_owned())).collect()
    };
    transcript.turns.into_iter().flat_map(words).collect()
}

#[test]
fn a_crash_at_any_moment_loses_and_doubles_no_word() {
    let expected = [(0, "We start now"), (1, "no no no."), (1, "Bob a b talks"), (0, "Ann again")];
    let expected = expected.iter().flat_map(|(speaker, text)| text.split(' ').map(|word| (*speaker, word.to_owned())));
    let expected: Vec<(u32, String)> = expected.collect();
    let only_words = |words: &[(u32, String)]| -> Vec<String> { words.iter().map(|(_, word)| word.clone()).collect() };
    assert_eq!(words_with_crash(None, People::Several), expected);
    for after in 0..=CALL.len() {
        assert_eq!(words_with_crash(Some(after), People::Several), expected, "after {after} steps");
        for people in [People::One, People::SeveralWithoutEarlierVoices] {
            let words = words_with_crash(Some(after), people);
            assert_eq!(only_words(&words), only_words(&expected), "after {after} steps, {people:?}");
        }
    }
}

#[test]
fn a_call_is_found_until_its_transcript_is_complete() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(&folder);
    let states = |store: &Store| -> Vec<CallState> {
        store.resume_calls().unwrap().into_iter().map(|call| call.state).collect()
    };
    let first = store.start_call("Plan", day(0)).unwrap();
    assert_eq!(states(&store), [CallState::Running]);
    assert!(matches!(store.complete_call(first), Err(Error::NotFound)), "it still records");
    store.stop_call(first, day(1)).unwrap();
    // The next Call can start while the first one still catches up.
    let second = store.start_call("Budget", day(2)).unwrap();
    drop(store);
    let store = open(&folder);
    assert_eq!(states(&store), [CallState::Running, CallState::Stopped(day(1))]);
    store.complete_call(first).unwrap();
    store.stop_call(second, day(3)).unwrap();
    store.complete_call(second).unwrap();
    assert_eq!(states(&store), []);
    assert_eq!(store.call(first).unwrap().state, CallState::Complete(day(1)));
}

#[test]
fn what_was_heard_is_saved_whole_or_not_at_all() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, "Mic").unwrap();
    let update = |second, text| Update { resume_from: second, ..turn(mic, 0, 0, second, text) };
    store.save_heard(call, mic, &update(1, "hello")).unwrap();
    // The Raw Transcript is never rewritten, so a second turn with the same number is refused.
    assert!(store.save_heard(call, mic, &update(2, "other")).is_err());
    assert_eq!(store.call(call).unwrap().sources[0].resume_from, 1);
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
        store.save_heard(call, mic, &turn(mic, number, number, number.into(), "hi")).unwrap();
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
        store.save_heard(call, mic, &turn(mic, number, 0, number.into(), text)).unwrap();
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
        ("cafe,opens", vec![written]),
        ("opens,cafe", vec![written]),
        ("bud-app", vec![said(0)]),
        ("开会，预算", vec![said(1)]),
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
    assert!(matches!(store.delete_call(gone), Err(Error::CallIsRunning)));
    store.stop_call(gone, day(0)).unwrap();
    store.delete_call(gone).unwrap();
    assert!(matches!(store.call(gone), Err(Error::NotFound)));
    assert!(matches!(store.notes(gone), Err(Error::NotFound)));
    assert!(matches!(store.save_heard(gone, SourceId(0), &Update::default()), Err(Error::NotFound)));
}

#[test]
fn the_owner_can_delete_something_tab_learned() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(&folder);
    let [first, second] = [("typed", 1), ("taken", 2)].map(|learned| store.add_learned(&learned).unwrap());
    store.delete_learned(first).unwrap();
    assert_eq!(store.learned::<(String, u32)>().unwrap(), [(second, ("taken".into(), 2))]);
}
