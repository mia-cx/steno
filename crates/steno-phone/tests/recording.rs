mod common;

use std::sync::Arc;

use common::{Models, Phone, Room, sound};
use steno_phone::{Destination, Entry, Line, Pair, Recording, Steno, WordLists};

/// Answers for the model that cleans.
fn clean(recording: &Recording, answer: impl Fn(&str) -> Option<String>) -> Vec<Line> {
    let mut lines = Vec::new();
    while let Some(piece) = recording.next_piece() {
        lines.extend(recording.clean(answer(&piece)).unwrap().lines);
    }
    lines
}

/// The words and voices of steno-core's own test for turns. `apps/iphone` hears the same ones from Swift.
fn painters() -> Room {
    let words = vec![
        (" Shall", 0.6, 0.9),
        (" we", 0.9, 1.2),
        (" pa", 1.2, 1.5),
        ("int", 1.5, 1.7),
        (" it?", 2.05, 2.2),
        (" Blue", 2.3, 2.6),
        (",", 2.6, 2.7),
        (" please.", 2.7, 3.05),
        (" Fine", 5.0, 5.3),
        (" by", 6.2, 6.4),
        (" me", 6.4, 6.6),
        (".", 7.4, 7.5),
        (" So", 10.0, 12.1),
        (" that", 12.1, 12.3),
        (" is", 13.7, 13.9),
        (".", 16.0, 16.1),
        ("Good.", 18.5, 18.8),
    ];
    Room { words, talking: vec![(0, 0.5, 2.0), (1, 2.0, 3.5), (2, 6.0, 7.0)] }
}

#[test]
fn a_call_gets_the_turns_that_the_shared_core_makes() {
    for seconds_at_once in [1, 7, 20] {
        let phone = Phone::new();
        let steno = phone.open();
        let call = steno.clone().start_call().unwrap();
        call.start_hearing().unwrap();
        let mut models = Models::new(&painters());
        for start in (0..20).step_by(seconds_at_once) {
            call.append(sound(start as f64, (start + seconds_at_once).min(20) as f64)).unwrap();
            assert!(!models.hear(&call, 100));
        }
        call.stop().unwrap();
        assert!(models.hear(&call, 100));
        let turns: Vec<_> = models.lines.iter().map(|line| (line.speaker, line.start, line.raw.as_str())).collect();
        let expected = [
            (0, 0.6, "Shall we paint it?"),
            (1, 2.3, "Blue, please."),
            (2, 5.0, "Fine by me."),
            (2, 10.0, "So"),
            (2, 12.1, "that is"),
            (2, 18.5, "Good."),
        ];
        assert_eq!(turns, expected);
        clean(&call, |_| None);
        assert!(call.is_finished());
        assert_eq!(steno.call_lines(call.call_id().unwrap()).unwrap(), models.lines);
    }
}

/// Ann and Bob take turns of ten seconds for so many minutes, with a silence after each.
fn long_talk(minutes: usize) -> Room {
    let mut room = Room::default();
    for turn in 0..minutes * 6 {
        let (who, start) = (turn % 2, turn as f64 * 10.0);
        room.talking.push((who, start, start + 8.0));
        room.words.push(([" Ann", " Bob"][who], start + 0.2, start + 0.8));
        room.words.extend((1..8).map(|second| (" talks", start + second as f64, start + second as f64 + 0.6)));
    }
    room
}

#[test]
fn after_a_crash_a_call_is_finished_from_what_is_stored() {
    // The models had heard nothing, everything, or half when iOS ended the app. Only that last one is long enough to go on
    // from a later moment than the start.
    for (minutes, steps) in [(1, 0), (1, 1000), (6, 22)] {
        let room = long_talk(minutes);
        let phone = Phone::new();
        {
            let call = phone.open().start_call().unwrap();
            call.append(sound(0.0, minutes as f64 * 60.0)).unwrap();
            call.start_hearing().unwrap();
            Models::new(&room).hear(&call, steps);
        }
        let steno = phone.open();
        let left = steno.clone().unfinished();
        assert_eq!((left.len(), steno.clone().unfinished().len()), (1, 0));
        let mut models = Models::new(&room);
        models.take(left[0].start_hearing().unwrap());
        assert_eq!(models.lines.is_empty(), steps == 0);
        assert!(models.hear(&left[0], 1000));
        // The crash can split a turn in two, but no word is lost or comes twice, and everybody keeps their number.
        let mut said: Vec<(u32, String)> = Vec::new();
        for line in &models.lines {
            match said.last_mut() {
                Some((speaker, text)) if *speaker == line.speaker => *text += &format!(" {}", line.raw),
                _ => said.push((line.speaker, line.raw.clone())),
            }
        }
        let texts = ["Ann", "Bob"].map(|name| name.to_owned() + &" talks".repeat(7));
        let expected: Vec<_> = (0..minutes * 6).map(|turn| (turn as u32 % 2, texts[turn % 2].clone())).collect();
        assert_eq!(said, expected, "after {steps} steps");
        clean(&left[0], |_| None);
        assert!(phone_has_nothing_left(steno, left, &phone));
    }
}

fn phone_has_nothing_left(steno: Arc<Steno>, left: Vec<Arc<Recording>>, phone: &Phone) -> bool {
    drop((steno, left));
    phone.open().unfinished().is_empty()
}

#[test]
fn a_long_call_starts_the_words_model_afresh_and_loses_nothing() {
    let room = long_talk(6);
    let phone = Phone::new();
    let call = phone.open().start_call().unwrap();
    call.start_hearing().unwrap();
    call.append(sound(0.0, 360.0)).unwrap();
    call.stop().unwrap();
    let mut models = Models::new(&room);
    assert!(models.hear(&call, 1000));
    assert_eq!(models.restarts, 2);
    assert_eq!(models.lines.len(), 36);
}

#[test]
fn a_phone_call_leaves_a_gap_and_everybody_keeps_their_number() {
    let phone = Phone::new();
    let call = phone.open().start_call().unwrap();
    call.start_hearing().unwrap();
    // Nobody hears what is said between 10 and 70 seconds.
    let room = Room {
        words: vec![(" Before.", 8.0, 8.5), (" Unheard.", 40.0, 40.5), (" After.", 72.0, 72.5), (" Me.", 78.0, 78.5)],
        talking: vec![(0, 7.0, 9.0), (1, 71.0, 74.0), (0, 77.0, 80.0)],
    };
    let mut models = Models::new(&room);
    call.append(sound(0.0, 10.0)).unwrap();
    models.hear(&call, 100);
    call.pause(60.0).unwrap();
    call.append(sound(70.0, 85.0)).unwrap();
    call.stop().unwrap();
    assert!(models.hear(&call, 100));
    assert_eq!(models.texts(), [(0, "Before."), (1, "After."), (0, "Me.")]);
    assert_eq!(models.lines.iter().map(|line| line.start).collect::<Vec<_>>(), [8.0, 72.0, 78.0]);
}

#[test]
fn a_memo_starts_afresh_after_a_pause_and_is_cleaned_with_the_owners_words() {
    let phone = Phone::new();
    let steno = phone.open();
    let pair = |from: &str, to: &str| Pair { from: from.into(), to: to.into() };
    let lists = WordLists {
        dictionary: vec!["Obsidian".into()],
        corrections: vec![pair("text aisle", "Textile")],
        replacements: vec![pair("my address", "1 Example Street")],
    };
    steno.set_word_lists(lists).unwrap();
    let memo = steno.clone().start_memo("a1".into(), Destination::DailyNote).unwrap().unwrap();
    assert!(steno.clone().start_memo("a1".into(), Destination::DailyNote).unwrap().is_none());
    memo.start_hearing().unwrap();
    let room = Room {
        words: vec![
            (" uh", 1.0, 1.4),
            (" text", 1.4, 1.8),
            (" aisle", 1.8, 2.2),
            (" Naar", 8.0, 8.5),
            (" my", 8.5, 9.0),
            (" address", 9.0, 9.4),
        ],
        ..Room::default()
    };
    let mut models = Models::new(&room);
    for second in 0..12 {
        memo.append(sound(f64::from(second), f64::from(second) + 1.0)).unwrap();
        assert!(!models.hear(&memo, 100));
    }
    assert_eq!(models.texts(), [(0, "uh text aisle Naar my address")]);
    memo.append(sound(12.0, 12.5)).unwrap();
    memo.stop().unwrap();
    assert!(models.hear(&memo, 100));
    assert_eq!((models.restarts, models.texts()), (3, vec![(0, "uh text aisle Naar my address")]));
    // It is safe before it is clean.
    let saved = steno.memo("a1".into()).unwrap().unwrap();
    assert_eq!((saved.cleaned.as_str(), saved.is_finished), ("uh Textile Naar 1 Example Street", false));

    assert_eq!(memo.next_piece().unwrap(), "uh Textile Naar my address");
    assert!(memo.prompt(Some("Dutch".into())).contains("Dictionary: Obsidian, Textile"));
    // The model leaves out a word that it may leave out, and adds one that it may not add.
    let lines = clean(&memo, |_| Some("Textile, naar my address please.".into()));
    assert_eq!(lines[0].cleaned, "Textile, naar 1 Example Street");
    let saved = steno.memo("a1".into()).unwrap().unwrap();
    assert_eq!((saved.raw.as_str(), saved.is_finished), ("uh text aisle Naar my address", true));

    assert!(steno.memo("a2".into()).unwrap().is_none());
    steno.delete_memo("a1".into()).unwrap();
    assert_eq!(steno.history().unwrap(), []);
}

#[test]
fn a_memo_that_was_cut_off_is_heard_again_and_one_that_was_heard_is_only_cleaned() {
    let phone = Phone::new();
    let room = Room { words: vec![(" Buy", 1.0, 1.3), (" bread", 1.3, 1.8)], ..Room::default() };
    for was_heard in [false, true] {
        let id = format!("memo-{was_heard}");
        {
            let memo = phone.open().start_memo(id.clone(), Destination::NewNote).unwrap().unwrap();
            memo.append(sound(0.0, 4.0)).unwrap();
            memo.start_hearing().unwrap();
            if was_heard {
                memo.stop().unwrap();
                assert!(Models::new(&room).hear(&memo, 100));
            }
        }
        let steno = phone.open();
        let left = steno.clone().unfinished();
        assert_eq!(left.len(), 1);
        left[0].start_hearing().unwrap();
        let mut models = Models::new(&room);
        assert!(models.hear(&left[0], 100));
        assert_eq!(models.restarts > 0, !was_heard);
        clean(&left[0], |_| Some("Buy bread.".into()));
        let memo = steno.memo(id).unwrap().unwrap();
        assert_eq!((memo.cleaned.as_str(), memo.is_finished), ("Buy bread.", true));
    }
}

#[test]
fn the_history_shows_calls_with_the_names_of_their_speakers() {
    let phone = Phone::new();
    let steno = phone.open();
    let call = steno.clone().start_call().unwrap();
    assert!(steno.clone().start_call().is_err());
    call.append(sound(0.0, 20.0)).unwrap();
    call.stop().unwrap();
    call.start_hearing().unwrap();
    assert!(Models::new(&painters()).hear(&call, 100));
    let id = call.call_id().unwrap();
    steno.name_speaker(id, 1, " Noor ".into()).unwrap();
    let entries = steno.history().unwrap();
    let [Entry::Call { call }] = &entries[..] else { panic!("{entries:?}") };
    let first: Vec<_> = call.first_lines.iter().map(|line| (line.name.as_deref(), line.cleaned.as_str())).collect();
    assert_eq!(first, [(None, "Shall we paint it?"), (Some("Noor"), "Blue, please."), (None, "Fine by me.")]);
    steno.delete_call(id).unwrap();
    assert_eq!(steno.history().unwrap(), []);
}
