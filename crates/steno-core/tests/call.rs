//! What a Call does with sound, models and a disk that this file plays.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Range,
    time::Duration,
};

use steno_core::{
    SAMPLE_RATE,
    call::{Action, AppMute, Call, Event, Lost, MutedBy, Noted, Phase, Plan, Recorded, Room, Status, Trouble},
    transcript::{SourceId, SpeakerId, Turn, TurnId},
    word_lists::{Pair, WordLists},
};

const MIC: SourceId = SourceId(0);
const APP: SourceId = SourceId(1);

fn at(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

/// Sound, in seconds.
fn sound(seconds: Range<u64>) -> Range<u64> {
    let rate = u64::from(SAMPLE_RATE);
    seconds.start * rate..seconds.end * rate
}

/// A microphone or an app, without anything on the disk.
fn steady(source: SourceId) -> Recorded {
    Recorded { source, is_owner: source == MIC, is_steady: true, sound: Vec::new(), heard_until: 0 }
}

fn plan() -> Plan {
    Plan {
        sources: vec![steady(MIC), steady(APP)],
        from: 0,
        is_stopped: false,
        app_mute: AppMute::Off,
        muted_by: None,
        room: Room::Everything,
        reminds: true,
        cleans: true,
        lists: WordLists::default(),
        uncleaned: Vec::new(),
    }
}

fn mic_sound(seconds: Range<u64>) -> Event {
    Event::Sound { source: MIC, sound: sound(seconds) }
}

fn turn(source: SourceId, second: u64, text: &str) -> Turn {
    let Range { start, end } = sound(second..second + 1);
    let id = TurnId { source, number: second as u32 };
    Turn { id, speaker: SpeakerId { source, number: 0 }, start, end, text: text.into() }
}

fn write(source: SourceId, seconds: Range<u64>) -> Action {
    Action::Write { source, sound: sound(seconds) }
}

fn hear(stream: u32, seconds: Range<u64>) -> Action {
    Action::Hear { stream, sound: sound(seconds) }
}

#[test]
fn a_call_goes_from_the_first_sound_to_its_notes() {
    let (mut call, started) =
        Call::start(Plan { sources: vec![steady(MIC)], app_mute: AppMute::NoApp, ..plan() }, at(0));
    assert_eq!(started, [Action::Record { source: MIC }]);
    let Status { reminds, offers_mute, trouble, .. } = call.status();
    assert!(reminds && offers_mute && trouble.is_empty());
    call.hear(Event::Reminded, at(0));
    assert!(!call.status().reminds);

    let listen = Action::Listen { stream: 1, source: MIC, from: 0 };
    assert_eq!(call.hear(mic_sound(0..1), at(1)), [write(MIC, 0..1), listen, hear(1, 0..1)]);
    assert_eq!(call.hear(mic_sound(1..2), at(2)), [write(MIC, 1..2), hear(1, 1..2)]);
    let clean = Action::Clean { ask: 1, context: "Speaker 1: ".into(), piece: "uh hello".into() };
    let note = Action::Note { ask: 2, is_last: false };
    assert_eq!(call.hear(Event::Turn(turn(MIC, 0, "uh hello")), at(3)), [clean, note]);
    let saved = Action::SaveCleaned { turn: turn(MIC, 0, "").id, text: "hello".into() };
    assert_eq!(call.hear(Event::Cleaned { ask: 1, answer: Some("hello".into()) }, at(3)), [saved]);

    assert_eq!(call.hear(Event::Stop, at(4)), [Action::StopRecording, Action::SaveStopped]);
    // The last sound is still on its way.
    assert_eq!(call.hear(mic_sound(2..3), at(4)), [write(MIC, 2..3), hear(1, 2..3)]);
    assert_eq!(call.hear(Event::Stopped, at(4)), [Action::Finish { stream: 1 }]);
    assert_eq!(call.status().phase, Phase::Hearing);
    assert_eq!(call.hear(Event::Ended { stream: 1, missing_from: None }, at(5)), []);
    assert_eq!(call.status().phase, Phase::Tidying);
    // This answer is to a question from during the Call, so the last pass still has to begin.
    let noted = |ask, noted| Event::Noted { ask, noted };
    assert_eq!(call.hear(noted(2, Noted::Nothing), at(6)), [Action::Note { ask: 3, is_last: true }]);
    assert_eq!(call.hear(noted(3, Noted::Answered), at(7)), [Action::Note { ask: 4, is_last: true }]);
    assert_eq!(call.hear(noted(4, Noted::Nothing), at(8)), [Action::Complete { is_whole: true }]);
    assert_eq!((call.status().phase, call.wake_at()), (Phase::Complete, None));
}

#[test]
fn muted_sound_goes_nowhere_and_the_others_are_still_heard() {
    let (mut call, _) = Call::start(plan(), at(0));
    call.hear(mic_sound(0..1), at(1));
    call.hear(Event::AppMute(AppMute::On), at(1));
    // What was said before the mute becomes text now.
    assert_eq!(call.hear(mic_sound(1..2), at(2)), [Action::Finish { stream: 1 }]);
    assert_eq!(call.hear(mic_sound(2..3), at(3)), []);
    let theirs = call.hear(Event::Sound { source: APP, sound: sound(0..3) }, at(3));
    assert_eq!(theirs[0], write(APP, 0..3));
    call.hear(Event::AppMute(AppMute::Off), at(3));
    let listen = Action::Listen { stream: 3, source: MIC, from: sound(3..4).start };
    assert_eq!(call.hear(mic_sound(3..4), at(4)), [write(MIC, 3..4), listen, hear(3, 3..4)]);
}

#[test]
fn a_mute_only_ends_when_somebody_ends_it() {
    use {AppMute::*, MutedBy::*};
    let (mut call, _) = Call::start(plan(), at(0));
    let mut mutes = |event| {
        call.hear(event, at(1));
        let Status { muted_by, offers_mute, trouble, .. } = call.status();
        (muted_by, offers_mute, trouble.contains(&Trouble::MuteUnknown))
    };
    assert_eq!(mutes(Event::AppMute(Unknown)), (None, true, true), "it goes on, says so and offers its own mute");
    assert_eq!(mutes(Event::Mute(true)), (Some(Steno), true, true));
    mutes(Event::AppMute(On));
    assert_eq!(mutes(Event::AppMute(Off)), (Some(Steno), true, false), "that was only the app's mute");
    assert_eq!(mutes(Event::Mute(false)), (None, false, false));
    assert_eq!(mutes(Event::AppMute(On)), (Some(App), false, false));
    assert_eq!(mutes(Event::AppMute(Unknown)), (Some(App), true, true), "nobody unmuted");
    assert_eq!(mutes(Event::AppMute(Off)), (None, false, false), "somebody did meanwhile");
    mutes(Event::AppMute(On));
    mutes(Event::AppMute(Unknown));
    assert_eq!(mutes(Event::Mute(false)), (None, true, true), "the owner says that it is over");

    for (muted_by, app_mute, expected) in
        [(App, Unknown, Some(App)), (App, Off, None), (Steno, Off, Some(Steno)), (Steno, On, Some(Steno))]
    {
        let (call, _) = Call::start(Plan { muted_by: Some(muted_by), app_mute, ..plan() }, at(0));
        assert_eq!(call.status().muted_by, expected, "after a crash");
    }
}

/// As on a Discord server: there is no microphone, and nobody gives sound while they are quiet.
#[test]
fn people_come_and_go_and_share_four_streams() {
    let (mut call, started) = Call::start(Plan { sources: Vec::new(), app_mute: AppMute::On, ..plan() }, at(0));
    assert_eq!((started, call.status().muted_by), (vec![], None), "nobody to mute yet");
    let person = |number| SourceId(number);
    let says = |source, seconds| Event::Sound { source, sound: sound(seconds) };
    for number in 0..6 {
        let joined = call.hear(Event::Joined { source: person(number), is_owner: number == 5 }, at(1));
        assert_eq!(joined, [Action::Record { source: person(number) }]);
    }
    assert_eq!(call.status().muted_by, Some(MutedBy::App));
    assert_eq!(call.hear(says(person(5), 1..2), at(2)), []);
    let listen = |stream, number, second: u64| {
        let from = sound(second..second).start;
        [Action::Listen { stream, source: person(number), from }, hear(stream, second..second + 1)]
    };
    for number in 0..4 {
        let [first, second] = listen(number + 1, number, 100);
        assert_eq!(
            call.hear(says(person(number), 100..101), at(100)),
            [write(person(number), 100..101), first, second]
        );
    }
    assert_eq!(call.hear(says(person(4), 101..102), at(101)), [write(person(4), 101..102)], "it waits");
    // A short pause belongs to what they say.
    let silence = Action::Silence { stream: 1, gap: sound(101..104) };
    assert_eq!(call.hear(says(person(0), 104..105), at(104)), [write(person(0), 104..105), silence, hear(1, 104..105)]);
    assert_eq!(call.hear(Event::Left { source: person(1) }, at(104)), [Action::Finish { stream: 2 }]);
    assert_eq!(call.hear(Event::Ended { stream: 2, missing_from: None }, at(104)), listen(5, 4, 101));
    assert_eq!(call.hear(Event::Tick, at(105)), [Action::Finish { stream: 3 }, Action::Finish { stream: 4 }]);
    // Being quiet or away is no trouble, and leaves no gap.
    call.hear(Event::Joined { source: person(1), is_owner: false }, at(200));
    for stream in [1, 3, 4, 5] {
        call.hear(Event::Ended { stream, missing_from: None }, at(200));
    }
    let [first, second] = listen(6, 1, 200);
    assert_eq!(call.hear(says(person(1), 200..201), at(200)), [write(person(1), 200..201), first, second]);
    assert_eq!(call.status().trouble, []);
}

/// The sound came while there was no memory for speech, and then its Source went quiet.
#[test]
fn the_last_words_of_a_source_that_went_quiet_come_at_once() {
    let (mut call, _) = Call::start(Plan { room: Room::Recording, ..plan() }, at(0));
    call.hear(mic_sound(0..1), at(1));
    call.hear(Event::Tick, at(10));
    let back = call.hear(Event::Room(Room::Speech), at(20));
    assert_eq!(back, [Action::Listen { stream: 1, source: MIC, from: 0 }, hear(1, 0..1), Action::Finish { stream: 1 }]);
}

#[test]
fn turns_are_cleaned_in_order_with_what_was_said_before() {
    let lists = WordLists {
        corrections: vec![Pair { from: "steno graph".into(), to: "Stenograph".into() }],
        ..WordLists::default()
    };
    let (mut call, _) = Call::start(Plan { lists, room: Room::Speech, ..plan() }, at(0));
    // The first piece ends after 60 words, in the middle of what has to be corrected.
    let long = format!("{}steno graph {}", "word ".repeat(59), "word ".repeat(59));
    let corrected = long.replace("steno graph", "Stenograph");
    for turn in [turn(APP, 5, &long), turn(MIC, 9, "yes"), turn(MIC, 2, "uh steno graph works")] {
        assert_eq!(call.hear(Event::Turn(turn), at(1)), []);
    }
    let mut todo = call.hear(Event::Room(Room::CleanUp), at(1));
    let (mut pieces, mut saved) = (Vec::new(), Vec::new());
    while let Some(action) = todo.pop() {
        match action {
            Action::Clean { ask, context, piece } => {
                let answer = Some(piece.replace("uh ", ""));
                pieces.push((context, piece));
                todo.extend(call.hear(Event::Cleaned { ask, answer }, at(1)));
            }
            Action::SaveCleaned { turn, text } => saved.push((turn.number, text)),
            _ => {}
        }
    }
    saved.sort();
    assert_eq!(saved, [(2, "Stenograph works".into()), (5, corrected.trim().into()), (9, "yes".into())]);
    let (contexts, pieces): (Vec<_>, Vec<_>) = pieces.into_iter().unzip();
    assert_eq!((pieces[0].as_str(), pieces.len()), ("uh Stenograph works", 4), "the long one goes in two pieces");
    assert_eq!(contexts[1], "Speaker 1: Stenograph works\nSpeaker 2: ");
    assert!(contexts[3].ends_with("word word\nSpeaker 1: ") && contexts[3].len() <= 500);
}

#[test]
fn a_turn_whose_clean_up_failed_gets_one_more_try_after_the_call() {
    let (mut call, _) = Call::start(Plan { room: Room::CleanUp, ..plan() }, at(0));
    let clean = |ask, piece: &str, context: &str| Action::Clean { ask, piece: piece.into(), context: context.into() };
    call.hear(Event::Turn(turn(MIC, 0, "one")), at(0));
    call.hear(Event::Turn(turn(MIC, 1, "two")), at(0));
    // One has no answer, and the other is late.
    assert_eq!(call.hear(Event::Cleaned { ask: 1, answer: None }, at(1)), [clean(2, "two", "Speaker 1: ")]);
    for source in [MIC, APP] {
        call.hear(Event::Lost { source, why: None }, at(1));
    }
    while call.wake_at().unwrap() < at(31) {
        call.hear(Event::Tick, call.wake_at().unwrap());
    }
    assert_eq!(call.hear(Event::Tick, at(31)), [Action::StopCleaning { ask: 2 }]);
    assert_eq!(call.hear(Event::Cleaned { ask: 2, answer: Some("late".into()) }, at(32)), []);
    call.hear(Event::Stop, at(33));
    assert_eq!(call.hear(Event::Stopped, at(33)), [clean(3, "one", "Speaker 1: ")]);
    let save = |second, text: &str| Action::SaveCleaned { turn: turn(MIC, second, "").id, text: text.into() };
    let next = call.hear(Event::Cleaned { ask: 3, answer: Some("One.".into()) }, at(34));
    assert_eq!(next, [save(0, "One."), clean(4, "two", "Speaker 1: One.\nSpeaker 1: ")]);
    // It stays as it was heard now, and nobody asks again.
    assert_eq!(call.hear(Event::Cleaned { ask: 4, answer: None }, at(35)), [save(1, "two")]);
}

/// The question went out during the Call, and its answer fails when the last pass has begun already.
#[test]
fn a_try_from_during_the_call_is_not_the_last_one() {
    let (mut call, _) = Call::start(Plan { room: Room::CleanUp, ..plan() }, at(0));
    for (second, text) in [(0, "one"), (1, "two"), (2, "three")] {
        call.hear(Event::Turn(turn(MIC, second, text)), at(0));
    }
    call.hear(Event::Cleaned { ask: 1, answer: None }, at(0));
    call.hear(Event::Stop, at(1));
    assert_eq!(call.hear(Event::Stopped, at(1)), []);
    assert_eq!(call.status().phase, Phase::Tidying);
    let mut pieces = Vec::new();
    let mut todo = call.hear(Event::Cleaned { ask: 2, answer: None }, at(1));
    while let Some(action) = todo.pop() {
        if let Action::Clean { ask, piece, .. } = action {
            todo.extend(call.hear(Event::Cleaned { ask, answer: Some(piece.clone()) }, at(1)));
            pieces.push(piece);
        }
    }
    assert_eq!(pieces, ["one", "two", "three"], "in the order in which they were said");
}

#[test]
fn what_matters_least_waits_first_and_everything_comes_back() {
    let (mut call, _) = Call::start(plan(), at(0));
    call.hear(mic_sound(0..1), at(1));
    let asked = call.hear(Event::Turn(turn(MIC, 0, "hello")), at(1));
    assert!(matches!(asked[..], [Action::Clean { ask: 1, .. }, Action::Note { ask: 2, .. }]), "{asked:?}");
    assert_eq!(call.hear(Event::Room(Room::CleanUp), at(1)), [Action::StopNoting { ask: 2 }]);
    assert_eq!(call.hear(Event::Room(Room::Speech), at(1)), [Action::StopCleaning { ask: 1 }]);
    assert_eq!(call.hear(Event::Room(Room::Recording), at(1)), [Action::Finish { stream: 1 }]);
    assert_eq!(call.hear(mic_sound(1..2), at(2)), [write(MIC, 1..2)]);
    assert_eq!(call.hear(mic_sound(2..3), at(3)), [write(MIC, 2..3)]);
    let back = call.hear(Event::Room(Room::Everything), at(3));
    let listen = Action::Listen { stream: 2, source: MIC, from: sound(1..2).start };
    assert_eq!(back[..2], [listen, hear(2, 1..3)]);
    assert!(matches!(back[2..], [Action::Clean { ask: 3, .. }, Action::Note { ask: 4, .. }]), "{back:?}");
}

#[test]
fn the_last_pass_waits_for_memory_and_ends_without_a_model() {
    let (mut call, started) = Call::start(Plan { is_stopped: true, room: Room::CleanUp, ..plan() }, at(0));
    assert_eq!((started, call.status().phase), (vec![], Phase::Tidying));
    let failed = |ask| Event::Noted { ask, noted: Noted::Failed };
    let note = |ask| Action::Note { ask, is_last: true };
    assert_eq!(call.hear(Event::Room(Room::Everything), at(1)), [note(1)]);
    assert_eq!(call.hear(failed(1), at(1)), [note(2)]);
    assert_eq!(call.wake_at(), Some(at(301)));
    assert_eq!(call.hear(Event::Tick, at(301)), [Action::StopNoting { ask: 2 }, note(3)]);
    assert_eq!(call.hear(failed(3), at(302)), [Action::Complete { is_whole: true }]);
    assert_eq!(call.status().trouble, [Trouble::NotesUnfinished]);
}

#[test]
fn after_a_crash_it_records_first_and_then_catches_up() {
    let heard_until = sound(2..3).start;
    let mic = Recorded { sound: vec![sound(0..4), sound(6..7), sound(16..20)], heard_until, ..steady(MIC) };
    let app = Recorded { sound: vec![sound(0..21)], heard_until: sound(21..22).start, ..steady(APP) };
    let from = sound(35..36).start;
    let uncleaned = vec![turn(MIC, 1, "hello")];
    let (mut call, started) = Call::start(Plan { sources: vec![mic, app], from, uncleaned, ..plan() }, at(0));
    let listen = |stream, second| Action::Listen { stream, source: MIC, from: sound(second..second).start };
    let finish = |stream| Action::Finish { stream };
    let expected = [
        Action::Record { source: MIC },
        Action::Record { source: APP },
        Action::Missing { source: None, gap: sound(21..35) },
        Action::Missing { source: Some(MIC), gap: sound(20..21) },
        listen(1, 2),
        hear(1, 2..4),
        Action::Silence { stream: 1, gap: sound(4..6) },
        hear(1, 6..7),
        finish(1),
        listen(2, 16),
        hear(2, 16..20),
    ];
    assert_eq!(started[..11], expected);
    assert!(matches!(started[11..], [Action::Clean { .. }, Action::Note { is_last: false, .. }]), "{started:?}");
    let goes_on = call.hear(mic_sound(35..36), at(1));
    assert_eq!(goes_on, [write(MIC, 35..36), finish(2), listen(3, 35), hear(3, 35..36)]);
    // The microphone itself had a hole here.
    let gap = Action::Missing { source: Some(MIC), gap: sound(36..38) };
    assert_eq!(call.hear(mic_sound(38..39), at(4))[0], gap);
}

/// Muted sound isn't on the disk, so its end there says nothing about when Steno stopped.
#[test]
fn a_mute_before_a_crash_is_no_gap() {
    let gap = |has_app: bool, muted_by| {
        let mic = Recorded { sound: vec![sound(0..10)], ..steady(MIC) };
        let app = Recorded { sound: vec![sound(0..60)], ..steady(APP) };
        let sources = [mic].into_iter().chain(has_app.then_some(app)).collect();
        let (_, started) = Call::start(Plan { sources, muted_by, from: sound(65..66).start, ..plan() }, at(0));
        let is_gap = |action| if let Action::Missing { gap, .. } = action { Some(gap) } else { None };
        started.into_iter().find_map(is_gap)
    };
    let mute = Some(MutedBy::Steno);
    assert_eq!(gap(false, mute), None);
    assert_eq!(gap(true, mute), Some(sound(60..65)), "the others were heard until the crash");
    assert_eq!(gap(false, None), Some(sound(10..65)));
}

#[test]
fn trouble_is_one_state_until_it_is_over() {
    let (mut call, _) = Call::start(plan(), at(0));
    let mut trouble = |event, time| {
        call.hear(event, at(time));
        call.status().trouble
    };
    let app = |why| Trouble::Lost(APP, why);
    let lost = |why| Event::Lost { source: APP, why };
    trouble(mic_sound(0..4), 4);
    assert_eq!(trouble(Event::Tick, 5), [app(Lost::NoSound)]);
    assert_eq!(trouble(mic_sound(4..5), 6), [app(Lost::NoSound)]);
    assert_eq!(trouble(lost(Some(Lost::AppQuit)), 6), [app(Lost::AppQuit)]);
    assert_eq!(trouble(Event::DiskFull(true), 7), [app(Lost::AppQuit), Trouble::DiskFull]);
    // The app came back, and macOS gives only silence without the permission.
    assert_eq!(trouble(lost(Some(Lost::NoPermission)), 7), [app(Lost::NoPermission), Trouble::DiskFull]);
    let silence = Event::Sound { source: APP, sound: sound(0..7) };
    assert_eq!(trouble(silence, 7), [app(Lost::NoPermission), Trouble::DiskFull]);
    assert_eq!(trouble(lost(None), 8), [Trouble::DiskFull]);
    assert_eq!(trouble(Event::DiskFull(false), 8), []);
    assert_eq!(trouble(Event::Ended { stream: 1, missing_from: Some(0) }, 8), [Trouble::WordsMissing]);
    assert_eq!(trouble(Event::Turn(turn(MIC, 0, "hello")), 9), [], "it was heard after all");
}

#[test]
fn what_a_broken_stream_missed_is_heard_again() {
    let (mut call, _) = Call::start(Plan { cleans: false, ..plan() }, at(0));
    let broke = |stream| Event::Ended { stream, missing_from: Some(sound(1..1).start) };
    let listen = |stream| Action::Listen { stream, source: MIC, from: sound(1..1).start };
    call.hear(mic_sound(0..4), at(4));
    assert_eq!(call.hear(broke(1), at(4)), []);
    assert_eq!(call.hear(mic_sound(4..5), at(5)), [write(MIC, 4..5)], "it waits a little");
    assert_eq!(call.wake_at(), Some(at(6)));
    assert_eq!(call.hear(Event::Tick, at(6)), [listen(2), hear(2, 1..5)]);
    // The one after a broken stream has to wait for it.
    let muted = [Event::Mute(true), mic_sound(5..6), Event::Mute(false), mic_sound(6..7)];
    let done: Vec<_> = muted.into_iter().flat_map(|event| call.hear(event, at(7))).collect();
    assert!(done.contains(&Action::Finish { stream: 2 }) && done.contains(&hear(3, 6..7)), "{done:?}");
    assert_eq!(call.hear(broke(2), at(7)), [Action::Forget { stream: 3 }]);
    let silence = Action::Silence { stream: 4, gap: sound(5..6) };
    assert_eq!(call.hear(Event::Tick, at(11)), [listen(4), hear(4, 1..5), silence, hear(4, 6..7)]);
    // It never works, and the Call still ends. The next start tries it again.
    call.hear(broke(4), at(11));
    call.hear(Event::Stop, at(12));
    call.hear(Event::Stopped, at(12));
    let mut now = 12;
    let mut stream = 5;
    let end = loop {
        now += 1;
        assert!(now < 100, "{:?}", call.status());
        let mut todo = call.hear(Event::Tick, at(now));
        if todo.contains(&listen(stream)) {
            todo = call.hear(broke(stream), at(now));
            stream += 1;
        }
        if let Some(Action::Note { ask, .. }) = todo.last() {
            break call.hear(Event::Noted { ask: *ask, noted: Noted::Nothing }, at(now));
        }
    };
    assert_eq!(end, [Action::Complete { is_whole: false }]);
    assert!(call.status().trouble.contains(&Trouble::WordsMissing));
}

/// The owner ends the Call while a stream that began after a broken one has all there is.
#[test]
fn a_call_that_ends_during_another_try_ends() {
    let (mut call, _) = Call::start(Plan { cleans: false, ..plan() }, at(0));
    call.hear(mic_sound(0..4), at(4));
    call.hear(Event::Ended { stream: 1, missing_from: Some(0) }, at(4));
    assert!(call.hear(Event::Tick, at(6)).contains(&hear(2, 0..4)));
    call.hear(Event::Stop, at(7));
    assert_eq!(call.hear(Event::Stopped, at(7)), [Action::Finish { stream: 2 }]);
    call.hear(Event::Ended { stream: 2, missing_from: None }, at(8));
    assert_eq!(call.status().phase, Phase::Tidying);
}

/// Nobody can say whether the owner is muted in the app, so what they dictate is theirs alone.
#[test]
fn a_dictation_stays_out_while_the_mute_of_the_app_is_unknown() {
    for (app_mute, muted_by) in [
        (AppMute::Unknown, Some(MutedBy::Dictation)),
        (AppMute::Off, None),
        (AppMute::On, Some(MutedBy::App)),
        (AppMute::NoApp, None),
    ] {
        let (mut call, _) = Call::start(Plan { app_mute, ..plan() }, at(0));
        call.hear(Event::Dictates(true), at(0));
        assert_eq!(call.status().muted_by, muted_by);
        let is_kept = call.hear(mic_sound(0..1), at(1)).contains(&write(MIC, 0..1));
        assert_eq!(is_kept, muted_by.is_none(), "{app_mute:?}");
        call.hear(Event::Dictates(false), at(1));
        assert!(app_mute == AppMute::On || call.status().muted_by.is_none());
    }
}

/// The generator that Knuth gives for MMIX. The upper bits are the random ones.
struct Random(u64);

impl Random {
    fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % most
    }

    fn one_of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }
}

/// What stays after a crash.
#[derive(Default)]
struct Disk {
    /// Seconds of sound, for each Source.
    sound: BTreeMap<SourceId, BTreeSet<u64>>,
    heard_until: BTreeMap<SourceId, u64>,
    turns: BTreeMap<TurnId, Turn>,
    cleaned: BTreeMap<TurnId, String>,
    muted_by: Option<MutedBy>,
    is_stopped: bool,
    is_complete: bool,
    /// Everybody who was ever there.
    sources: BTreeSet<SourceId>,
}

/// What the speech model has of a stream.
struct Stream {
    number: u32,
    source: SourceId,
    seconds: VecDeque<u64>,
    /// Where its sound ends.
    until: u64,
    is_finished: bool,
}

/// Everything around a Call, which does everything at random moments. Each second of sound becomes one turn.
struct World {
    random: Random,
    disk: Disk,
    call: Call,
    /// Actions that aren't done yet. A crash loses them.
    todo: VecDeque<Action>,
    now: Duration,
    /// The second of the recording. It goes on during a crash.
    second: u64,
    room: Room,
    app_mute: AppMute,
    /// The owner muted in Steno, and didn't end that yet. A crash doesn't change it.
    has_own_mute: bool,
    /// Whether it is on a server, where people come and go, or a call with a microphone and an app.
    is_server: bool,
    /// The streams that the Call started and that didn't end.
    open: BTreeSet<u32>,
    /// Seconds of the owner's voice that came during a mute.
    muted: BTreeSet<u64>,
    streams: Vec<Stream>,
    cleaning: Option<(u64, String)>,
    noting: Option<(u64, bool)>,
    is_last_pass_done: bool,
    stops: bool,
    phase: Phase,
}

impl World {
    fn new(seed: u64) -> Self {
        let mut random = Random(seed);
        let room = random.one_of(&[Room::CleanUp, Room::Everything]);
        let is_server = seed % 2 == 1;
        let sources = if is_server { Vec::new() } else { plan().sources };
        let disk = Disk { sources: sources.iter().map(|has| has.source).collect(), ..Disk::default() };
        let (call, todo) = Call::start(Plan { sources, room, ..plan() }, at(0));
        Self {
            random,
            disk,
            call,
            todo: todo.into(),
            now: at(0),
            second: 0,
            room,
            app_mute: AppMute::Off,
            has_own_mute: false,
            is_server,
            open: BTreeSet::new(),
            muted: BTreeSet::new(),
            streams: Vec::new(),
            cleaning: None,
            noting: None,
            is_last_pass_done: false,
            stops: false,
            phase: Phase::Recording,
        }
    }

    /// The app dies between any two actions, and starts again a moment later.
    fn crash(&mut self) {
        self.second += self.random.below(5) as u64;
        self.streams.clear();
        self.open.clear();
        (self.cleaning, self.noting, self.stops) = (None, None, false);
        self.app_mute = self.random.one_of(&[AppMute::Unknown, AppMute::Off, AppMute::On]);
        let recorded = |source: &SourceId| Recorded {
            is_steady: !self.is_server,
            sound: self.disk.sound.get(source).into_iter().flatten().map(|second| sound(*second..second + 1)).collect(),
            heard_until: self.disk.heard_until.get(source).copied().unwrap_or(0),
            ..steady(*source)
        };
        let is_uncleaned = |turn: &&Turn| !self.disk.cleaned.contains_key(&turn.id);
        let plan = Plan {
            sources: self.disk.sources.iter().map(recorded).collect(),
            from: sound(self.second..self.second).start,
            is_stopped: self.disk.is_stopped,
            app_mute: self.app_mute,
            muted_by: self.disk.muted_by,
            room: self.room,
            uncleaned: self.disk.turns.values().filter(is_uncleaned).cloned().collect(),
            ..plan()
        };
        let (call, todo) = Call::start(plan, self.now);
        self.call = call;
        self.phase = self.call.status().phase;
        self.todo.clear();
        self.take(todo);
    }

    fn tell(&mut self, event: Event) {
        let todo = self.call.hear(event, self.now);
        self.take(todo);
    }

    /// Checks what may be asked now, and keeps it for later.
    fn take(&mut self, todo: Vec<Action>) {
        for action in todo {
            match &action {
                Action::Listen { stream, .. } => {
                    self.open.insert(*stream);
                    assert!(self.room >= Room::Speech && self.open.len() <= 4, "too many streams");
                }
                Action::Clean { ask, piece, .. } => {
                    assert!(self.cleaning.is_none() && self.room >= Room::CleanUp);
                    self.cleaning = Some((*ask, piece.clone()));
                }
                Action::StopCleaning { ask } => assert_eq!(self.cleaning.take().unwrap().0, *ask),
                Action::Note { ask, is_last } => {
                    assert!(self.noting.is_none() && self.room == Room::Everything, "one at a time");
                    self.noting = Some((*ask, *is_last));
                }
                Action::StopNoting { ask } => assert_eq!(self.noting.take().unwrap().0, *ask),
                Action::Forget { stream } => {
                    self.drop_stream(*stream);
                    continue;
                }
                _ => {}
            }
            self.todo.push_back(action);
        }
        let status = self.call.status();
        assert!(status.phase >= self.phase && status.trouble.len() <= 4 + 2);
        let is_muted = status.muted_by.is_some() || !self.disk.sources.contains(&MIC);
        assert!(is_muted || self.app_mute != AppMute::On || status.phase == Phase::Complete);
        (self.phase, self.disk.muted_by) = (status.phase, status.muted_by);
        assert!(self.call.wake_at().is_none_or(|wake| wake > self.now), "it asks for a moment that has passed");
    }

    fn drop_stream(&mut self, stream: u32) {
        self.open.remove(&stream);
        self.streams.retain(|there| there.number != stream);
        self.todo.retain(|action| match action {
            Action::Listen { stream: of, .. }
            | Action::Hear { stream: of, .. }
            | Action::Silence { stream: of, .. }
            | Action::Finish { stream: of } => *of != stream,
            _ => true,
        });
    }

    /// Does the next thing that the Call wants.
    fn work(&mut self) {
        let seconds = |sound: &Range<u64>| {
            let rate = u64::from(SAMPLE_RATE);
            sound.start / rate..sound.end / rate
        };
        match self.todo.pop_front() {
            Some(Action::Write { source, sound }) => {
                for second in seconds(&sound) {
                    assert!(source != MIC || !self.muted.contains(&second), "muted sound on the disk");
                    assert!(self.disk.sound.entry(source).or_default().insert(second), "written twice");
                }
            }
            Some(Action::Listen { stream, source, from }) => {
                assert!(self.disk.sound[&source].contains(&(from / u64::from(SAMPLE_RATE))));
                self.streams.push(Stream {
                    number: stream,
                    source,
                    seconds: VecDeque::new(),
                    until: from,
                    is_finished: false,
                });
            }
            Some(Action::Hear { stream, sound }) => {
                let stream = self.streams.iter_mut().find(|there| there.number == stream).unwrap();
                assert!(!stream.is_finished);
                for second in seconds(&sound) {
                    assert!(self.disk.sound[&stream.source].contains(&second), "not on the disk yet");
                    stream.seconds.push_back(second);
                }
                assert_eq!(stream.until, sound.start, "a gap within a stream");
                stream.until = sound.end;
            }
            Some(Action::Silence { stream, gap }) => {
                let stream = self.streams.iter_mut().find(|there| there.number == stream).unwrap();
                let is_recorded = |second| self.disk.sound[&stream.source].contains(&second);
                assert!(!seconds(&gap).any(is_recorded), "silence in place of sound");
                assert_eq!(stream.until, gap.start);
                stream.until = gap.end;
            }
            Some(Action::Finish { stream }) => {
                self.streams.iter_mut().find(|there| there.number == stream).unwrap().is_finished = true;
            }
            Some(Action::SaveCleaned { turn, text }) => {
                assert!(self.disk.turns[&turn].text.ends_with(&text));
                assert_eq!(self.disk.cleaned.insert(turn, text), None, "cleaned twice");
            }
            Some(Action::StopRecording) => self.stops = true,
            Some(Action::SaveStopped) => self.disk.is_stopped = true,
            Some(Action::Complete { is_whole }) => {
                assert!(self.todo.is_empty() && self.is_last_pass_done);
                if is_whole {
                    self.disk.is_complete = true;
                } else {
                    // The next start.
                    self.crash();
                }
            }
            _ => {}
        }
    }

    /// The first stream of a Source gives the turn of its next second, or ends.
    fn speak(&mut self) {
        if self.streams.is_empty() {
            return;
        }
        let source = self.streams[self.random.below(self.streams.len())].source;
        let place = self.streams.iter().position(|stream| stream.source == source).unwrap();
        if self.random.below(25) == 0 {
            let stream = self.streams[place].number;
            self.drop_stream(stream);
            let missing_from = Some(self.disk.heard_until.get(&source).copied().unwrap_or(0));
            self.tell(Event::Ended { stream, missing_from });
            return;
        }
        if let Some(second) = self.streams[place].seconds.pop_front() {
            let turn = turn(source, second, &format!("uh word{second}"));
            self.disk.heard_until.insert(source, turn.end);
            assert_eq!(self.disk.turns.insert(turn.id, turn.clone()), None, "heard twice");
            // Dead before the Call knew.
            if self.random.below(20) > 0 {
                self.tell(Event::Turn(turn));
            } else {
                self.crash();
            }
        } else if self.streams[place].is_finished {
            let stream = self.streams.remove(place).number;
            self.open.remove(&stream);
            self.tell(Event::Ended { stream, missing_from: None });
        }
    }

    fn clean(&mut self) {
        let Some((ask, piece)) = self.cleaning.take() else { return };
        let answer = (self.random.below(3) > 0).then(|| piece.replace("uh ", ""));
        self.tell(Event::Cleaned { ask, answer });
    }

    fn note(&mut self) {
        let Some((ask, is_last)) = self.noting.take() else { return };
        let noted = self.random.one_of(&[Noted::Answered, Noted::Nothing, Noted::Nothing, Noted::Failed]);
        self.is_last_pass_done |= is_last && noted != Noted::Answered;
        self.tell(Event::Noted { ask, noted });
    }

    fn make_sound(&mut self) {
        self.second += 1;
        self.now += at(1);
        self.tell(Event::Tick);
        for source in self.disk.sources.clone() {
            // Sometimes a device gives nothing, and people are quiet most of the time.
            let is_quiet = if self.is_server { self.random.below(3) > 0 } else { self.random.below(12) == 0 };
            if !is_quiet && !self.disk.is_stopped {
                let is_muted = self.has_own_mute || self.call.status().muted_by.is_some();
                if source == MIC && is_muted {
                    self.muted.insert(self.second);
                }
                self.tell(Event::Sound { source, sound: sound(self.second..self.second + 1) });
            }
        }
    }

    fn anything(&mut self) {
        match self.random.below(40) {
            0 => self.crash(),
            1 => {
                self.room = self.random.one_of(&[Room::Recording, Room::Speech, Room::CleanUp, Room::Everything]);
                self.tell(Event::Room(self.room));
            }
            2 => {
                self.app_mute = self.random.one_of(&[AppMute::Unknown, AppMute::Off, AppMute::On]);
                self.tell(Event::AppMute(self.app_mute));
            }
            3 => {
                if self.disk.sources.contains(&MIC) && self.phase != Phase::Complete {
                    self.has_own_mute = self.random.below(3) > 0;
                    self.tell(Event::Mute(self.has_own_mute));
                }
            }
            4 => {
                let why = self.random.one_of(&[None, Some(Lost::AppQuit), Some(Lost::NoPermission)]);
                self.tell(Event::Lost { source: APP, why });
            }
            5 => {
                // A model hangs.
                self.now += at([1, 40, 400][self.random.below(3)]);
                self.tell(Event::Tick);
            }
            6 => self.note(),
            7 if self.is_server && self.phase == Phase::Recording => {
                let source = SourceId(self.random.below(8) as u32);
                if self.random.below(3) > 0 {
                    self.disk.sources.insert(source);
                    self.tell(Event::Joined { source, is_owner: source == MIC });
                } else {
                    self.tell(Event::Left { source });
                }
            }
            8..12 => self.clean(),
            12..20 => self.make_sound(),
            20..30 => self.speak(),
            _ => self.work(),
        }
        self.end_recording();
    }

    fn end_recording(&mut self) {
        // The last sound is written before this is known.
        if self.stops && self.todo.is_empty() {
            self.stops = false;
            self.tell(Event::Stopped);
        }
    }
}

/// Everything happens in random order, with crashes between any two actions. Muted sound, order, and what may run at once
/// are checked along the way.
#[test]
fn a_call_always_ends_complete_whatever_happens() {
    let (mut crashes_after_stop, mut turns) = (0, 0);
    for seed in 0..500 {
        let mut world = World::new(seed);
        for step in 0..600 {
            if step == 400 {
                world.tell(Event::Stop);
            }
            if world.disk.is_complete {
                break;
            }
            crashes_after_stop += usize::from(world.disk.is_stopped && world.streams.is_empty());
            world.anything();
        }
        // From here on, nothing goes wrong any more.
        world.room = Room::Everything;
        world.tell(Event::Room(Room::Everything));
        for _ in 0..5_000 {
            if world.disk.is_complete {
                break;
            }
            // Also once more when it died before the first time was stored.
            if world.phase == Phase::Recording {
                world.tell(Event::Stop);
            }
            // Only time brings the next try of a broken stream.
            world.now += at(1);
            world.tell(Event::Tick);
            world.work();
            world.end_recording();
            world.speak();
            world.clean();
            world.note();
        }
        let World { disk, call, .. } = &world;
        assert!(disk.is_complete, "seed {seed} hangs in {:?}", call.status());
        for (source, seconds) in &disk.sound {
            let is_heard = |second: &u64| {
                let id = TurnId { source: *source, number: *second as u32 };
                disk.turns.contains_key(&id) && disk.cleaned.contains_key(&id)
            };
            assert!(seconds.iter().all(is_heard), "seed {seed} forgot something");
        }
        assert_eq!(disk.turns.len(), disk.sound.values().map(BTreeSet::len).sum::<usize>());
        turns += disk.turns.len();
    }
    assert!(crashes_after_stop > 500 && turns > 10_000, "{crashes_after_stop}, {turns}: this proves little");
}
