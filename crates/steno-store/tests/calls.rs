mod common;

use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime},
};

use common::{Keys, SECOND, day, tone, turn};
use steno_core::{
    call::{Action, AppMute, MutedBy, Plan, Room},
    transcript::{Activity, Checkpoint, SourceId, SpeakerId, Token, Turn, TurnId, Update},
    turns::Turns,
    word_lists::WordLists,
};
use steno_store::{Artifact, Audio, CallId, CallState, Error, Hit, NewSource, NoteLine, NotesText, Store};

fn open(folder: &tempfile::TempDir) -> Store {
    Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap()
}

/// What the two speech models do in this order, with moments in tenths of a second.
enum Heard {
    /// Words or parts of them, and until when.
    Words(Vec<(&'static str, u64, u64)>, u64),
    /// The words model starts afresh.
    Restart(u64),
    /// Who talks when, and until when. The first number is the model's own for this person.
    Voices(Vec<(u32, u64, u64)>, u64),
}

use Heard::{Restart, Voices, Words};

/// Two people. The voices come behind the words, some words come in parts, a full stop comes late, and "a" overlaps "b".
fn example() -> Vec<Heard> {
    vec![
        Words(vec![(" We", 10, 12), (" st", 15, 17)], 18),
        Voices(vec![(0, 8, 20)], 20),
        Words(vec![("art", 17, 20), (" now", 22, 25), (" no", 27, 29)], 30),
        Restart(30),
        Words(vec![(" no", 30, 32), (" no", 33, 35)], 36),
        Voices(vec![(0, 20, 24), (1, 25, 36)], 36),
        Words(vec![(".", 39, 40)], 41),
        Voices(vec![], 50),
        Restart(60),
        Words(vec![(" Bob", 70, 74)], 75),
        Words(vec![(" a", 80, 84), (" b", 82, 85), (" talks", 88, 92)], 95),
        Voices(vec![(1, 68, 83)], 83),
        Voices(vec![(1, 83, 95)], 95),
        Restart(96),
        Words(vec![(" Ann", 100, 104)], 105),
        Words(vec![(" again", 106, 110)], 130),
        Voices(vec![(0, 98, 112)], 130),
    ]
}

/// Words that overlap as they like, two people, voices that come behind, and fresh starts now and then.
fn random(seed: u64) -> Vec<Heard> {
    let mut state = seed;
    // The generator that Knuth gives for MMIX. The upper bits are the random ones.
    let mut below = |most: u64| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % most
    };
    let (mut call, mut talks, mut person) = (Vec::new(), Vec::new(), 0);
    let (mut at, mut voices_until) = (10, 0);
    for round in 0..12 {
        let mut words = Vec::new();
        for number in 0..=below(4) {
            at += [0, 1, 2, 4, 9, 20][below(6) as usize];
            if below(4) == 0 {
                person = 1 - person;
            }
            let start = at;
            words.push((format!(" w{round}{number}").leak() as &str, at, at + 2 + below(7)));
            if below(3) == 0 {
                at += 1;
                words.push(("x", at, at + 2 + below(7)));
            }
            // Voices come a little before the moment that the words model gives.
            talks.push((person, start - 1, words.last().unwrap().2 - 1));
        }
        call.push(Words(words, at));
        if below(3) == 0 {
            at += 1 + below(5);
            call.push(Restart(at));
        }
        if below(3) > 0 {
            let until = voices_until.max(at.saturating_sub(below(15)));
            let new = talks.iter().map(|&(who, start, end)| (who, voices_until.max(start), until.min(end)));
            call.push(Voices(new.filter(|(_, start, end)| start < end).collect(), until));
            voices_until = until;
        }
    }
    let rest = talks.iter().map(|&(who, start, end)| (who, voices_until.max(start), end));
    call.push(Voices(rest.filter(|(_, start, end)| start < end).collect(), at + 10));
    call
}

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
                // Never quite equal, because a tie goes to the lowest number, and a crash changes those.
                level: 1.0 - *number as f32 / 10.0,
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

/// Runs a Call, with a crash after so many steps, and gives every word with its Speaker. After a crash a turn goes
/// on as a new one, so the words are what has to be the same. Also gives how many Speakers were stored at the crash.
fn words_with_crash(steps: &[Heard], after: Option<usize>, people: People) -> (Vec<(u32, String)>, u32) {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
    let new = || if people == People::One { Turns::one_person(mic) } else { Turns::new(mic) };
    let mut turns = new();
    let mut known = 0;
    for heard in &steps[..after.unwrap_or(steps.len())] {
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
        let from = source.resume_from.moment;
        let is_start = |heard: &Heard| matches!(heard, Restart(at) if at * TENTH == from);
        assert!(from == 0 || steps.iter().any(is_start), "the words model never started at {from}");

        // Both models hear the audio from there once more, and the voices get other numbers.
        let stored = store.transcript(call, mic).unwrap().turns;
        known = stored.iter().map(|turn| turn.speaker.number + 1).max().unwrap_or(0);
        turns = new().resume(&stored, source.resume_from);
        let voices_from = if people == People::SeveralWithoutEarlierVoices { from } else { 0 };
        turns.restart_voices(voices_from);
        for heard in steps {
            let is_new = match heard {
                Restart(at) => at * TENTH > from,
                Words(..) => true,
                Voices(_, until) => until * TENTH > voices_from,
            };
            if is_new {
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
    (transcript.turns.into_iter().flat_map(words).collect(), known)
}

fn only_words(words: &[(u32, String)]) -> Vec<&str> {
    words.iter().map(|(_, word)| word.as_str()).collect()
}

#[test]
fn a_crash_at_any_moment_loses_and_doubles_no_word() {
    let expected = [(0, "We start now"), (1, "no no no."), (1, "Bob a b talks"), (0, "Ann again")];
    let expected = expected.iter().flat_map(|(speaker, text)| text.split(' ').map(|word| (*speaker, word.to_owned())));
    let expected: Vec<(u32, String)> = expected.collect();
    let call = example();
    assert_eq!(words_with_crash(&call, None, People::Several).0, expected);
    for after in 0..=call.len() {
        assert_eq!(words_with_crash(&call, Some(after), People::Several).0, expected, "after {after} steps");
        for people in [People::One, People::SeveralWithoutEarlierVoices] {
            let (words, _) = words_with_crash(&call, Some(after), people);
            assert_eq!(only_words(&words), only_words(&expected), "after {after} steps, {people:?}");
        }
    }
}

#[test]
fn a_crash_loses_and_doubles_no_word_when_words_overlap() {
    for seed in 0..12 {
        let call = random(seed);
        for people in [People::One, People::Several, People::SeveralWithoutEarlierVoices] {
            let (expected, _) = words_with_crash(&call, None, people);
            for after in 0..=call.len() {
                let (words, known) = words_with_crash(&call, Some(after), people);
                let step = format!("seed {seed}, after {after} steps, {people:?}");
                assert_eq!(only_words(&words), only_words(&expected), "{step}");
                // Somebody who can't be recognised becomes a new Speaker. Nobody becomes somebody else.
                let mut new = BTreeMap::new();
                for ((speaker, word), (expected, _)) in words.iter().zip(&expected) {
                    let is_right = speaker == expected && *speaker < known;
                    assert!(
                        is_right || *speaker >= known && new.entry(speaker).or_insert(expected) == &expected,
                        "{step}: {word} is from {speaker} and not from {expected}"
                    );
                }
            }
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
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
    let update =
        |second, text| Update { resume_from: Checkpoint { moment: second, words: 1 }, ..turn(mic, 0, 0, second, text) };
    store.save_heard(call, mic, &update(1, "hello")).unwrap();
    // The Raw Transcript is never rewritten, so a second turn with the same number is refused.
    assert!(store.save_heard(call, mic, &update(2, "other")).is_err());
    assert_eq!(store.call(call).unwrap().sources[0].resume_from, Checkpoint { moment: 1, words: 1 });
    assert_eq!(store.transcript(call, mic).unwrap().turns[0].text, "hello");
}

#[test]
fn joined_speakers_share_a_name_and_the_turns_keep_their_own() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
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

/// An open window changes its own copy, and shows the same as the next time that somebody opens the Call.
#[test]
fn names_and_people_change_the_same_with_and_without_a_store() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
    let mut random = 1_u64;
    let mut below = |most: u64| {
        random = random.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (random >> 33) % most
    };
    let mut speakers = store.speakers(call).unwrap();
    let mut done = Vec::new();
    for _ in 0..150 {
        let [one, other] = [below(4), below(4)].map(|number| SpeakerId { source: mic, number: number as u32 });
        speakers = match below(4) {
            0 | 1 => {
                let name = ["Anna", "Bob", "Kim", ""][below(4) as usize];
                done.push(format!("{} is called {name:?}", one.number));
                store.name_speaker(call, one, name).unwrap();
                speakers.with_name(one, name)
            }
            2 => {
                done.push(format!("{} is {}", one.number, other.number));
                store.join_speakers(call, one, other).unwrap();
                speakers.with_person(one, Some(other))
            }
            _ => {
                done.push(format!("{} is on their own", one.number));
                // Nobody can split somebody who isn't joined.
                let _ = store.split_speaker(call, one);
                speakers.with_person(one, None)
            }
        };
        let last = &done[done.len().saturating_sub(6)..];
        assert_eq!(speakers, store.speakers(call).unwrap(), "after {last:#?}");
    }
}

#[test]
fn a_call_keeps_the_folder_for_its_drafts() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    assert_eq!(store.call(call).unwrap().project, None);
    let project = folder.path().join("mijn café");
    store.set_project(call, Some(&project)).unwrap();
    drop(store);
    let mut store = open(&folder);
    assert_eq!(store.call(call).unwrap().project, Some(project));
    store.set_project(call, None).unwrap();
    assert_eq!(store.call(call).unwrap().project, None);
    store.stop_call(call, day(0)).unwrap();
    store.delete_call(call).unwrap();
    assert!(matches!(store.set_project(call, None), Err(Error::NotFound)));
}

#[test]
fn search_finds_dictations_and_turns_by_words() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let dictation = store.start_dictation("Mail", day(1)).unwrap();
    store.save_dictation(dictation, "um the café opens", "The café opens at 9.").unwrap();
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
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
fn search_finds_the_notes_as_they_are_now() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
    store.save_heard(call, mic, &turn(mic, 0, 0, 0, "we need a zebra")).unwrap();
    let line = |text: &str| vec![NoteLine { text: text.into(), at: Some(1234) }];
    let save = |store: &Store, todo| {
        let text = NotesText {
            summary: "Um den Käse".into(),
            todos: line(todo),
            questions: line("预算"),
            ..Default::default()
        };
        store.save_notes(call, &"state", &text).unwrap();
    };
    save(&store, "Buy a zebra");
    let said = Hit::Turn(call, TurnId { source: mic, number: 0 });
    let hits = |store: &Store, words| store.search(words, 9).unwrap();
    assert_eq!(hits(&store, "zebra"), [said, Hit::Notes(call)]);
    assert_eq!(hits(&store, "kase bu"), [Hit::Notes(call)]);
    assert_eq!(hits(&store, "算"), [Hit::Notes(call)]);
    // The words of a phrase have to be in one line.
    let text = NotesText { decisions: line("下周"), todos: line("开会"), ..NotesText::default() };
    store.save_notes(call, &"state", &text).unwrap();
    assert_eq!((hits(&store, "下周开会"), hits(&store, "下周 开会")), (vec![], vec![Hit::Notes(call)]));
    save(&store, "Buy a zebra");
    for words in ["1234", "state", "todos"] {
        assert_eq!(hits(&store, words), [], "{words}");
    }
    save(&store, "Buy a giraffe");
    assert_eq!((hits(&store, "zebra"), hits(&store, "giraffe")), (vec![said], vec![Hit::Notes(call)]));
    store.stop_call(call, day(0)).unwrap();
    store.delete_call(call).unwrap();
    assert_eq!(hits(&store, "giraffe"), []);
}

#[test]
fn notes_and_drafts_go_on_where_they_were() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    assert_eq!(store.notes::<Vec<u32>>(call).unwrap(), None);
    store.save_notes(call, &[1, 2], &NotesText::default()).unwrap();
    let mail = |content: &str| Artifact { name: "mail.md".into(), content: content.into() };
    store.save_draft(call, &mail("Hi"), &("asked", 1), false).unwrap();
    store.save_draft(call, &mail("Hi Sam"), &("asked", 2), false).unwrap();
    drop(store);
    let store = open(&folder);
    assert_eq!(store.notes::<Vec<u32>>(call).unwrap(), Some(vec![1, 2]));
    assert_eq!(store.draft::<(String, u32)>(call, "mail.md").unwrap(), Some(("asked".into(), 2)));
    assert_eq!(store.artifacts(call).unwrap(), [mail("Hi Sam")]);
    assert!(matches!(store.draft::<()>(call, "spec.md"), Err(Error::NotFound)));

    store.save_artifact(call, &mail("Sent")).unwrap();
    assert_eq!(store.draft::<(String, u32)>(call, "mail.md").unwrap(), None);
    store.save_artifact(call, &Artifact { name: "spec.md".into(), content: Vec::new() }).unwrap();
    // The second time, it is gone already.
    (0..2).for_each(|_| store.delete_artifact(call, "mail.md").unwrap());
    assert_eq!(store.artifacts(call).unwrap().iter().map(|it| it.name.as_str()).collect::<Vec<_>>(), ["spec.md"]);
}

#[test]
fn a_stand_in_never_changes_its_meaning() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", SystemTime::now()).unwrap();
    let sam = ("[person1]", "Sam");
    store.save_stand_ins(call, [sam].into_iter()).unwrap();
    store.save_stand_ins(call, [sam, ("[person2]", "Pat")].into_iter()).unwrap();
    let is_other = store.save_stand_ins(call, [("[person3]", "Kim"), ("[person1]", "Kim")].into_iter());
    assert!(matches!(is_other, Err(Error::NotFound)));
    let own = |(stand_in, detail): (&str, &str)| (stand_in.to_owned(), detail.to_owned());
    assert_eq!(store.stand_ins(call).unwrap(), [own(sam), own(("[person2]", "Pat"))]);
    // It goes away with its Call.
    store.stop_call(call, SystemTime::now()).unwrap();
    store.complete_call(call).unwrap();
    store.delete_call(call).unwrap();
    assert_eq!(store.stand_ins(call).unwrap(), []);
    assert!(store.save_stand_ins(call, [sam].into_iter()).is_err());
}

/// Everything that a Call needs to go on.
#[test]
fn a_call_that_was_cut_off_knows_where_it_was() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let person = |key| NewSource { key, name: "Sam", is_owner: key == "2", is_steady: false };
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
    store.save_heard(call, mic, &turn(mic, 0, 0, 0, "hello")).unwrap();
    // Two people with the same name join while it runs.
    let [sam, other] = ["1", "2"].map(|key| store.add_source(call, person(key)).unwrap());
    let second = SECOND as u64;
    let mut recorder = store.record(Audio::Call(call, sam)).unwrap();
    recorder.append(&tone(SECOND * 3, 0.5)).unwrap();
    recorder.skip_to(9 * second).unwrap();
    recorder.append(&tone(SECOND * 2, 0.5)).unwrap();
    let resume_from = Checkpoint { moment: 2 * second, words: 1 };
    let heard = Update { resume_from, ..turn(sam, 0, 0, 1, "hi") };
    store.save_heard(call, sam, &heard).unwrap();
    store.save_cleaned(call, TurnId { source: sam, number: 0 }, "Hi.").unwrap();
    store.set_muted_by(call, Some(MutedBy::Steno)).unwrap();
    drop((recorder, store));

    let store = open(&folder);
    let found = store.resume_calls().unwrap().remove(0);
    assert_eq!(found.muted_by, Some(MutedBy::Steno));
    let sources: Vec<_> = found.sources.iter().map(|source| (source.id, source.is_owner, source.is_steady)).collect();
    assert_eq!(sources, [(mic, false, true), (sam, false, false), (other, true, false)]);
    assert_eq!(store.add_source(call, person("1")).unwrap(), sam, "he comes back as the same one");
    let uncleaned: Vec<_> = store.uncleaned(call).unwrap().into_iter().map(|turn| turn.text).collect();
    assert_eq!(uncleaned, ["hello"]);
    let (recorded, damaged) = store.recorded(call).unwrap();
    assert_eq!(damaged, []);
    let sound: Vec<_> = recorded.iter().map(|recorded| recorded.sound.clone()).collect();
    let end = 11 * second;
    assert_eq!(sound, [vec![], vec![2 * second..3 * second, 9 * second..end, end..end], vec![]]);
    assert_eq!(recorded[1].heard_until, 2 * second);
    // The Call goes on with exactly that.
    let plan = Plan {
        sources: recorded,
        from: 60 * second,
        is_stopped: false,
        app_mute: AppMute::NoApp,
        muted_by: found.muted_by,
        room: Room::Speech,
        reminds: false,
        cleans: true,
        lists: WordLists::default(),
        uncleaned: store.uncleaned(call).unwrap(),
    };
    let (_, todo) = steno_core::call::Call::start(plan, Duration::ZERO);
    assert!(todo.contains(&Action::Missing { source: None, gap: end..60 * second }));
    assert!(todo.contains(&Action::Listen { stream: 1, source: sam, from: 2 * second }));
    store.set_muted_by(call, None).unwrap();
    assert_eq!(store.call(call).unwrap().muted_by, None);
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
    assert!(matches!(store.notes::<String>(gone), Err(Error::NotFound)));
    assert!(matches!(store.save_heard(gone, SourceId(0), &Update::default()), Err(Error::NotFound)));
}

#[test]
fn the_owner_can_delete_something_tab_learned() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(&folder);
    let [first, second] =
        [("typed", 1), ("taken", 2)].map(|learned| store.add_learned(SystemTime::now(), &learned).unwrap());
    store.delete_learned(first).unwrap();
    assert_eq!(store.learned::<(String, u32)>().unwrap(), [(second, ("taken".into(), 2))]);
}

/// Only a state that is certain may open the microphone again after a crash.
#[test]
fn nobody_is_sure_of_a_call_whose_state_is_changing() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(&folder);
    let call = store.start_call("Plan", day(0)).unwrap();
    let sure = store.sure();
    assert!(!sure.is_sure(call));
    sure.vouch(call, || true).unwrap();
    assert!(open(&folder).sure().is_sure(call) && !sure.is_sure(CallId(call.0 + 1)));
    sure.doubt().unwrap();
    sure.doubt().unwrap();
    assert!(!sure.is_sure(call));
    // The owner clicked while it was written.
    sure.vouch(call, || false).unwrap();
    assert!(!sure.is_sure(call));
    let doubts = || sure.doubt().map(|()| true).unwrap();
    sure.vouch(call, doubts).unwrap();
    assert!(!sure.is_sure(call), "it comes back after a doubt");
    sure.vouch(call, || true).unwrap();
    assert!(sure.is_sure(call));
}

/// A Call that is over.
fn whole_call(store: &Store, title: &str) -> CallId {
    let call = store.start_call(title, SystemTime::now()).unwrap();
    store.stop_call(call, SystemTime::now()).unwrap();
    store.complete_call(call).unwrap();
    call
}

#[test]
fn an_image_is_kept_once_and_goes_with_its_call() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let [call, other] = ["Plan", "Other"].map(|title| whole_call(&store, title));
    for (call, name, content) in [(call, "a", "one"), (call, "a", "one"), (call, "b", "two"), (other, "a", "one")] {
        store.save_image(call, name, content).unwrap();
    }
    assert_eq!(store.image(call, "a").unwrap().as_deref(), Some("one"));
    store.keep_images(call, &["b".into()]).unwrap();
    assert_eq!((store.image(call, "a").unwrap(), store.image(call, "b").unwrap()), (None, Some("two".into())));
    assert!(store.image(other, "a").unwrap().is_some(), "each Call has its own");
    store.delete_call(call).unwrap();
    assert_eq!(store.image(call, "b").unwrap(), None);
}

#[test]
fn a_draft_that_the_owner_was_writing_in_is_found() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(&folder);
    let calls = ["Plan", "Other"].map(|title| whole_call(&store, title));
    let save = |call, name: &str, is_written_in| {
        let artifact = Artifact { name: name.into(), content: Vec::new() };
        store.save_draft(call, &artifact, &(), is_written_in).unwrap();
    };
    save(calls[0], "a.md", false);
    ["a.md", "b.md"].iter().for_each(|name| save(calls[1], name, true));
    assert_eq!(store.written_in().unwrap(), [calls[1]]);
    ["a.md", "b.md"].iter().for_each(|name| save(calls[1], name, false));
    assert_eq!(store.written_in().unwrap(), []);
}
