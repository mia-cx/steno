//! What Talk does with a key, a microphone, two models and a text field that this file plays.

use std::time::Duration;

use steno_core::{
    talk::{Action, Around, Bar, Cutter, Draft, Event, Id, Notice, Press, Said, Talk, Why, changes, fit},
    transcript::Token,
    word_lists::{Pair, WordLists},
};

const SECOND: usize = 16_000;

fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

/// Plays everything around Talk. Every part answers at once, unless a test takes that over.
struct World {
    talk: Talk,
    now: Duration,
    next_id: Id,
    /// What the sound says from each moment on, in seconds, for the live words and for the finished pieces.
    live: Vec<(f32, &'static str)>,
    finished: Vec<(f32, &'static str)>,
    /// Sound recorded so far, in samples.
    heard: u64,
    recording: Id,
    place: Option<Result<Around, Why>>,
    writes: Option<Result<(), Why>>,
    /// `None` leaves the question open.
    cleaner: Option<fn(&str) -> Option<String>>,
    done: Vec<Action>,
}

impl World {
    fn new() -> Self {
        Self {
            talk: Talk::default(),
            now: ms(1_000_000),
            next_id: 0,
            live: Vec::new(),
            finished: Vec::new(),
            heard: 0,
            recording: 0,
            place: Some(Ok(Around::default())),
            writes: Some(Ok(())),
            cleaner: Some(|piece| Some(piece.replace("uh ", ""))),
            done: Vec::new(),
        }
    }

    fn says(words: &'static str) -> Self {
        Self { live: vec![(0.2, "live")], finished: vec![(0.2, words)], ..Self::new() }
    }

    fn send(&mut self, event: Event) {
        let mut todo = self.talk.hear(event, self.now);
        while !todo.is_empty() {
            let action = todo.remove(0);
            self.done.push(action.clone());
            if let Some(answer) = self.answer(action) {
                todo.extend(self.talk.hear(answer, self.now));
            }
        }
    }

    fn answer(&mut self, action: Action) -> Option<Event<'static>> {
        match action {
            Action::Record { id } => {
                self.recording = id;
                None
            }
            Action::StopRecording => Some(Event::Stopped { id: self.recording }),
            Action::Transcribe { id, piece, from, until } => {
                let is_inside = |at: f32| (from..until).contains(&((at * SECOND as f32) as u64));
                let words = self.finished.iter().filter(|(at, _)| is_inside(*at)).map(|(_, words)| *words);
                Some(Event::Heard { id, piece, text: Some(words.collect::<Vec<_>>().join(" ")) })
            }
            Action::Clean { ask, piece } => Some(Event::Cleaned { ask, answer: self.cleaner?(&piece) }),
            Action::FinishLive { id } => Some(Event::LiveEnded { id }),
            Action::FindPlace { id } => Some(Event::Place { id, place: self.place.clone()? }),
            Action::Write { id, .. } => Some(Event::Written { id, result: self.writes? }),
            // Without an answer yet, the text still waits for its turn.
            Action::StopWriting { id } => Some(Event::NotWritten { id }),
            _ => None,
        }
    }

    fn press(&mut self) {
        self.next_id += 1;
        let lists = WordLists {
            replacements: vec![Pair { from: "my address".into(), to: "Voorbeeldstraat 12".into() }],
            ..WordLists::default()
        };
        self.send(Event::Pressed(Press { id: self.next_id, lists, cleans: true }));
    }

    fn release(&mut self) {
        self.send(Event::Released);
    }

    /// Time goes on, with a tick whenever Talk asked for one. While it records, there is sound.
    fn wait(&mut self, time: u64) {
        let until = self.now + ms(time);
        while let Some(wake) = self.talk.wake_at().filter(|wake| *wake <= until) {
            assert!(wake > self.now, "it asks for a moment that has passed");
            self.now = wake;
            self.send(Event::Tick);
        }
        self.now = until;
    }

    /// Somebody talks, and the live words come along.
    fn talk(&mut self, seconds: f32) {
        for _ in 0..(seconds * 10.) as usize {
            self.wait(100);
            let sound: Vec<f32> = (0..SECOND / 10).map(|i| (i as f32 / 5.).sin() * 0.1).collect();
            let from = self.heard;
            self.heard += sound.len() as u64;
            let id = self.recording;
            self.send(Event::Sound { id, samples: &sound });
            let at = |at: f32| (at * SECOND as f32) as u64;
            let now: Vec<Token> = self
                .live
                .iter()
                .filter(|(when, _)| (from..self.heard).contains(&at(*when)))
                .map(|(when, text)| Token { text: format!(" {text}"), start: at(*when), end: at(*when) + 100 })
                .collect();
            if !now.is_empty() {
                self.send(Event::Live { id, tokens: now });
            }
        }
    }

    fn dictate(&mut self, seconds: f32) {
        self.press();
        self.talk(seconds);
        self.release();
    }

    fn written(&self) -> Vec<&str> {
        self.done
            .iter()
            .filter_map(|did| if let Action::Write { text, .. } = did { Some(&text[..]) } else { None })
            .collect()
    }

    fn saved(&self) -> Vec<&str> {
        self.done
            .iter()
            .filter_map(|did| if let Action::Save { cleaned, .. } = did { Some(&cleaned[..]) } else { None })
            .collect()
    }

    fn did(&self, wanted: &Action) -> bool {
        self.done.contains(wanted)
    }

    fn count(&self, is_it: fn(&Action) -> bool) -> usize {
        self.done.iter().filter(|did| is_it(did)).count()
    }

    fn bar(&self) -> Option<&Bar> {
        self.done
            .iter()
            .rev()
            .find_map(|did| if let Action::Show(bar) = did { Some(bar.as_ref()) } else { None })
            .flatten()
    }
}

fn listening(settled: &str, loose: &str) -> Bar {
    let said = Said { settled: settled.into(), loose: loose.into() };
    Bar::Listening { said, is_deaf: false, is_hands_free: false }
}

#[test]
fn the_bar_shows_live_words_until_their_piece_is_cleaned() {
    let mut world = World::new();
    world.live = vec![(0.2, "uh we meet at my"), (2., "address"), (3.5, "around ten")];
    world.finished = vec![(0.2, "uh we meet at my address.")];
    world.cleaner = None;
    world.press();
    world.talk(1.);
    assert_eq!(world.bar(), Some(&listening("", "uh we meet at my")));
    world.talk(2.);
    world.send(Event::LiveAfresh { id: 1, at: 3 * SECOND as u64 });
    assert_eq!(world.bar(), Some(&listening("", "uh we meet at my address.")), "heard, and not cleaned yet");
    world.talk(1.);
    assert_eq!(world.bar(), Some(&listening("", "uh we meet at my address. around ten")));
    world.send(Event::Cleaned { ask: 1, answer: Some("We meet at my address.".into()) });
    let clean = "We meet at Voorbeeldstraat 12.";
    assert_eq!(world.bar(), Some(&listening(clean, "around ten")), "as it will be inserted");
    world.release();
    world.send(Event::Cleaned { ask: 2, answer: Some("around ten".into()) });
    let whole = "We meet at Voorbeeldstraat 12. around ten";
    assert_eq!((world.written(), world.bar()), (vec![whole], Some(&Bar::Done(whole.into()))));
}

#[test]
fn a_long_text_shows_its_end_and_seldom_starts_elsewhere() {
    let mut draft = Draft::new(WordLists::default(), false);
    let (mut starts, mut whole) = (std::collections::BTreeSet::new(), String::new());
    for number in 0..2_000 {
        let word = format!("w{number}");
        draft.add(&word);
        whole = draft.text();
        let shown = draft.settled();
        assert!(whole.ends_with(shown) && shown.len() >= whole.len().min(1_900) && shown.len() <= 4_000);
        starts.insert(shown.split(' ').next().unwrap().to_owned());
    }
    assert!(starts.len() <= whole.len() / 2_000 + 1, "{starts:?}");
}

#[test]
fn hands_free_can_end_without_the_key() {
    let mut world = World::says("hands free");
    world.press();
    world.send(Event::Ended);
    world.wait(100);
    world.release();
    world.press();
    world.release();
    world.talk(2.);
    assert!(
        matches!(world.bar(), Some(Bar::Listening { is_hands_free: true, .. })),
        "Ended says nothing while it is held"
    );
    world.send(Event::Ended);
    assert_eq!(world.written(), ["hands free"]);
}

#[test]
fn holding_the_key_records_at_once_and_writes_at_the_release() {
    let mut world = World::says("uh we meet at my address");
    world.press();
    let first = [Action::Load, Action::Record { id: 1 }, Action::FindPlace { id: 1 }];
    assert_eq!(world.done[..3], first, "nothing comes before the recording but the model");
    world.talk(2.);
    assert_eq!(world.bar(), Some(&listening("", "live")));
    world.release();
    assert_eq!(world.written(), ["we meet at Voorbeeldstraat 12"]);
    let raw = "uh we meet at my address".to_owned();
    let saved = Action::Save { id: 1, raw, cleaned: "we meet at Voorbeeldstraat 12".into(), is_whole: true };
    let place = |wanted: &Action| world.done.iter().position(|did| did == wanted).unwrap();
    let write = Action::Write { id: 1, text: "we meet at Voorbeeldstraat 12".into() };
    assert!(place(&saved) < place(&write), "it is kept before it is written");
    assert_eq!(world.bar(), Some(&Bar::Done("we meet at Voorbeeldstraat 12".into())));
    world.wait(2_000);
    assert_eq!(world.bar(), None);
}

#[test]
fn a_tap_does_nothing_and_two_go_on_until_the_next_press() {
    let mut world = World::says("hands free");
    world.press();
    world.wait(100);
    world.release();
    world.wait(1_000);
    assert!(world.did(&Action::Delete { id: 1 }) && world.written().is_empty());
    assert_eq!(world.count(|did| matches!(did, Action::Show(_))), 0, "the bar flashed");

    world.heard = 0;
    world.press();
    world.wait(100);
    world.release();
    world.wait(100);
    world.press();
    world.wait(100);
    world.release();
    world.talk(5.);
    assert!(world.written().is_empty());
    world.press();
    world.release();
    assert_eq!(world.written(), ["hands free"]);
    assert!(!world.talk.is_busy());
}

#[test]
fn a_press_with_another_key_is_never_a_dictation() {
    // Before and after the bar showed, and as the second press of two.
    for (taps, held) in [(0, 0.1), (0, 0.9), (1, 0.1), (1, 0.9)] {
        let mut world = World::says("secret");
        for _ in 0..taps {
            world.press();
            world.wait(100);
            world.release();
            world.wait(100);
        }
        world.press();
        world.talk(held);
        world.send(Event::Combined);
        assert!(world.did(&Action::Delete { id: 1 }) && !world.talk.is_busy(), "{taps} {held}");
        assert_eq!((world.bar(), world.saved().len(), world.written().len()), (None, 0, 0), "{taps} {held}");
        assert_eq!(world.done.last(), Some(&Action::Escape(false)));
    }
}

#[test]
fn another_key_takes_away_what_the_press_complained_about() {
    let mut world = World::new();
    world.press();
    world.send(Event::NoSound(Notice::NoMicrophonePermission));
    assert_eq!(world.bar(), Some(&Bar::Notice(Notice::NoMicrophonePermission)));
    world.send(Event::Combined);
    assert_eq!(world.bar(), None);
}

#[test]
fn hands_free_goes_on_when_the_press_was_for_another_key() {
    let mut world = World::says("hands free");
    for _ in 0..2 {
        world.press();
        world.wait(100);
        world.release();
    }
    world.talk(2.);
    world.press();
    world.send(Event::Combined);
    world.talk(2.);
    assert!(world.written().is_empty() && world.talk.is_busy());
    world.press();
    world.release();
    assert_eq!(world.written(), ["hands free"]);
}

#[test]
fn another_key_leaves_the_text_before_it_alone() {
    let mut world = World::says("first");
    world.cleaner = None;
    world.dictate(2.);
    world.press();
    world.send(Event::Combined);
    // Escape already took the one that was spoken.
    world.press();
    world.send(Event::Escaped);
    world.send(Event::Combined);
    world.send(Event::Cleaned { ask: 1, answer: Some("first".into()) });
    assert_eq!(world.written(), ["first"]);
}

#[test]
fn escape_throws_everything_away_at_any_moment() {
    for finishes in [false, true] {
        let mut world = World::says("secret");
        world.cleaner = None;
        world.press();
        world.talk(2.);
        if finishes {
            world.release();
        }
        world.send(Event::Escaped);
        assert!(world.did(&Action::Delete { id: 1 }) && !world.talk.is_busy());
        assert_eq!((world.bar(), world.saved().len(), world.written().len()), (None, 0, 0));
        assert!(!finishes || world.did(&Action::StopCleaning { ask: 1 }));
        // An answer that was on its way comes too late.
        world.send(Event::Cleaned { ask: 1, answer: Some("secret".into()) });
        assert!(world.written().is_empty());
    }
}

#[test]
fn escape_works_until_the_text_goes_out() {
    let mut world = World::says("secret");
    world.writes = None;
    world.dictate(2.);
    assert!(!world.did(&Action::Escape(false)), "the text still waits for the key to come up");
    world.send(Event::Escaped);
    assert!(world.did(&Action::StopWriting { id: 1 }) && world.did(&Action::Delete { id: 1 }));
    assert_eq!((world.bar(), world.talk.is_busy()), (None, false));
    assert_eq!(world.done.last(), Some(&Action::Escape(false)));
    // What the app says about it afterwards changes nothing.
    world.send(Event::Written { id: 1, result: Err(Why::KeysHeld) });
    assert_eq!(world.bar(), None);

    world.dictate(2.);
    world.send(Event::Writing { id: 2 });
    assert_eq!(world.done.last(), Some(&Action::Escape(false)), "Escape belongs to the app again");
    world.send(Event::Written { id: 2, result: Ok(()) });
    assert!(world.did(&Action::Landed { id: 2, text: "secret".into() }));
}

#[test]
fn pieces_are_finished_and_cleaned_while_somebody_still_talks() {
    let mut world = World::new();
    world.finished = vec![(0.5, "uh one"), (3., "uh two")];
    world.press();
    world.talk(2.);
    world.send(Event::LiveAfresh { id: 1, at: 2 * SECOND as u64 });
    assert!(world.did(&Action::Transcribe { id: 1, piece: 0, from: 0, until: 2 * SECOND as u64 }));
    assert!(world.did(&Action::Clean { ask: 1, piece: "uh one".into() }));
    world.talk(2.);
    world.release();
    assert!(world.did(&Action::Transcribe { id: 1, piece: 1, from: 2 * SECOND as u64, until: 4 * SECOND as u64 }));
    assert_eq!(world.written(), ["one two"]);
}

#[test]
fn live_words_help_out_where_a_finished_piece_has_none() {
    let mut world = World::new();
    world.live = vec![(0.5, "only"), (1., "live"), (3.5, "last")];
    world.press();
    world.talk(2.);
    world.send(Event::LiveAfresh { id: 1, at: 2 * SECOND as u64 });
    world.talk(2.);
    world.release();
    assert!(world.did(&Action::FinishLive { id: 1 }), "the last words can still be on their way");
    assert_eq!(world.written(), ["only live last"]);
}

#[test]
fn a_model_that_is_slow_or_gone_never_holds_the_text_back() {
    let mut slow = World::says("uh as heard at my address");
    slow.cleaner = None;
    slow.dictate(2.);
    assert!(slow.written().is_empty());
    slow.wait(2_600);
    assert!(slow.did(&Action::StopCleaning { ask: 1 }));
    assert_eq!(slow.written(), ["uh as heard at Voorbeeldstraat 12"]);

    let mut gone = World::says("uh as heard");
    gone.cleaner = Some(|_| None);
    gone.dictate(2.);
    assert_eq!(gone.written(), ["uh as heard"]);
}

#[test]
fn a_press_during_the_finish_has_its_own_place_and_waits_its_turn() {
    let mut world = World::new();
    world.finished = vec![(1., "one"), (3., "two")];
    world.cleaner = None;
    world.dictate(2.);
    (world.place, world.heard, world.finished) = (Some(Ok(Around::default())), 0, vec![(0.5, "two")]);
    world.press();
    assert!(world.did(&Action::FindPlace { id: 2 }));
    world.talk(1.);
    world.cleaner = Some(|piece| Some(piece.into()));
    world.release();
    assert!(world.written().is_empty(), "the first one goes first");
    world.send(Event::Cleaned { ask: 1, answer: Some("one".into()) });
    assert_eq!(world.written(), ["one", "two"]);
    let text = |id, text: &str| Action::Write { id, text: text.into() };
    assert!(world.did(&text(1, "one")) && world.did(&text(2, "two")));
}

#[test]
fn a_tap_during_the_finish_changes_nothing() {
    let mut world = World::says("one");
    world.cleaner = None;
    world.dictate(2.);
    world.press();
    world.wait(100);
    world.release();
    assert!(matches!(world.bar(), Some(Bar::Finishing(_))));
    world.cleaner = Some(|piece| Some(piece.into()));
    world.send(Event::Cleaned { ask: 1, answer: Some("one".into()) });
    world.wait(1_000);
    assert_eq!(world.written(), ["one"]);
    assert!(world.did(&Action::Delete { id: 2 }) && !world.talk.is_busy());
}

#[test]
fn escape_takes_the_newest_one_first() {
    let mut world = World::says("one");
    world.cleaner = None;
    world.dictate(2.);
    world.press();
    world.talk(1.);
    world.send(Event::Escaped);
    assert!(world.did(&Action::Delete { id: 2 }) && !world.did(&Action::Delete { id: 1 }));
    assert!(matches!(world.bar(), Some(Bar::Finishing(_))), "the first one is still on its way");
    world.send(Event::Escaped);
    assert!(world.did(&Action::Delete { id: 1 }) && !world.talk.is_busy());
    assert_eq!(world.bar(), None);
}

#[test]
fn a_text_that_couldnt_be_written_is_never_carried_into_the_next_one() {
    for why in [Why::KeysHeld, Why::Moved, Why::Unsure] {
        let mut world = World::says("one");
        world.writes = None;
        world.dictate(2.);
        (world.heard, world.finished) = (0, vec![(0.2, "two")]);
        world.press();
        world.talk(2.);
        world.send(Event::Written { id: 1, result: Err(why) });
        assert!(matches!(world.bar(), Some(Bar::Listening { .. })), "nothing gets in the way of the second one");
        world.writes = Some(Ok(()));
        world.release();
        assert_eq!(world.written(), ["one", "two"]);
        assert!(world.did(&Action::Landed { id: 2, text: "two".into() }));
        assert_eq!(world.bar(), Some(&Bar::NotWritten { why, text: "one".into() }));
    }

    // Who throws the second one away still gets the first, and with two of them the bar has the last.
    let mut world = World::says("one");
    world.writes = None;
    world.dictate(2.);
    world.press();
    world.talk(1.);
    world.send(Event::Written { id: 1, result: Err(Why::KeysHeld) });
    world.send(Event::Escaped);
    assert_eq!(world.bar(), Some(&Bar::NotWritten { why: Why::KeysHeld, text: "one".into() }));
    assert!(world.did(&Action::Delete { id: 2 }) && !world.did(&Action::Delete { id: 1 }));
}

#[test]
fn a_place_can_come_again_with_an_earlier_text_in_it() {
    let mut world = World::says("one");
    world.writes = None;
    world.dictate(2.);
    (world.heard, world.finished) = (0, vec![(0.2, "two")]);
    world.press();
    world.talk(2.);
    let behind = Around { before: "one".into(), ..Around::default() };
    world.send(Event::Place { id: 2, place: Ok(behind) });
    world.send(Event::Written { id: 1, result: Ok(()) });
    world.release();
    assert_eq!(world.written(), ["one", " two"]);
}

#[test]
fn a_text_without_a_place_is_offered_and_never_written_twice() {
    for why in [Why::NoField, Why::NoPermission, Why::Password] {
        let mut world = World::says("words");
        world.place = Some(Err(why));
        world.dictate(2.);
        assert_eq!((world.written().len(), world.saved()), (0, vec!["words"]));
        assert_eq!(world.bar(), Some(&Bar::NotWritten { why, text: "words".into() }));
    }
    for why in [Why::Moved, Why::Unsure, Why::Refused, Why::KeysHeld] {
        let mut world = World::says("words");
        world.writes = Some(Err(why));
        world.dictate(2.);
        world.wait(60_000);
        assert_eq!(world.written(), ["words"], "once, whatever came of it");
        assert!(world.did(&Action::Show(Some(Bar::NotWritten { why, text: "words".into() }))));
        assert_eq!(world.count(|did| matches!(did, Action::Landed { .. })), 0);
    }
}

#[test]
fn a_place_that_comes_late_is_waited_for() {
    let mut world = World::says("words");
    world.place = None;
    world.dictate(2.);
    assert_eq!((world.saved().len(), world.written().len()), (0, 0));
    world.send(Event::Place { id: 1, place: Ok(Around { before: "Hello.".into(), ..Around::default() }) });
    assert_eq!(world.written(), [" words"]);
}

#[test]
fn sound_that_becomes_no_text_is_kept_only_when_a_model_failed() {
    let mut silent = World::new();
    silent.dictate(2.);
    assert!(silent.did(&Action::Delete { id: 1 }));
    assert_eq!(silent.bar(), Some(&Bar::Notice(Notice::HeardNothing)));

    let mut talk = Talk::default();
    let sound = vec![0.1; SECOND * 2];
    let mut send = |event, now| talk.hear(event, ms(now));
    send(Event::Pressed(Press { id: 1, ..Press::default() }), 0);
    send(Event::Sound { id: 1, samples: &sound }, 1_000);
    send(Event::Released, 2_000);
    send(Event::Stopped { id: 1 }, 2_000);
    send(Event::Heard { id: 1, piece: 0, text: None }, 2_100);
    let done = send(Event::LiveEnded { id: 1 }, 2_200);
    assert!(done.contains(&Action::Show(Some(Bar::Notice(Notice::NoText)))));
    assert!(!done.contains(&Action::Delete { id: 1 }), "its sound still can become text");
    assert!(done.contains(&Action::Keep { id: 1 }));
}

#[test]
fn trouble_shows_where_the_owner_looks() {
    let mut world = World::says("words");
    world.press();
    world.send(Event::Trouble(Notice::DiskFull));
    world.talk(2.);
    assert!(matches!(world.bar(), Some(Bar::Listening { .. })));
    world.release();
    assert_eq!(world.written(), ["words"]);
    assert_eq!(world.bar(), Some(&Bar::Notice(Notice::DiskFull)));

    world.press();
    world.send(Event::NoSound(Notice::NoMicrophonePermission));
    assert_eq!(world.bar(), Some(&Bar::Notice(Notice::NoMicrophonePermission)));
    assert!(!world.talk.is_busy());
}

#[test]
fn the_model_leaves_memory_and_comes_back_while_the_recording_runs() {
    let mut world = World::says("words");
    world.dictate(2.);
    world.wait(299_000);
    assert!(!world.did(&Action::Unload));
    world.wait(2_000);
    assert!(world.did(&Action::Unload));
    assert_eq!(world.talk.wake_at(), None);
    world.done.clear();
    world.press();
    assert_eq!(world.done[..2], [Action::Load, Action::Record { id: 2 }]);
}

#[test]
fn a_question_about_a_correction_never_gets_in_the_way() {
    let noticed = || Event::Noticed { from: "Astor".into(), to: "Astra".into() };
    let mut world = World::says("words");
    world.press();
    world.send(noticed());
    assert_eq!(world.count(|did| matches!(did, Action::Show(Some(Bar::Ask { .. })))), 0);
    world.talk(1.);
    world.release();
    world.send(noticed());
    assert!(matches!(world.bar(), Some(Bar::Ask { .. })));
    world.press();
    world.talk(1.);
    assert!(matches!(world.bar(), Some(Bar::Listening { .. })));
}

#[test]
fn a_piece_without_a_pause_is_cut_at_its_quietest_moment() {
    let mut cutter = Cutter::default();
    let mut found = None;
    for step in 0..350 {
        let volume = if (250..253).contains(&step) { 0.001 } else { 0.1 };
        found = found.or(cutter.hear(&vec![volume; SECOND / 10]));
    }
    let cut = found.expect("35 seconds are too long for one piece");
    assert_eq!(cut.start, 0);
    assert!((25 * SECOND as u64..=25 * SECOND as u64 + 4_800).contains(&cut.end), "{}", cut.end);
    let rest = cutter.finish().unwrap();
    assert_eq!((rest.start, rest.end), (cut.end, 35 * SECOND as u64));
    assert_eq!(cutter.finish(), None);
    cutter.hear(&[0.1; 1_000]);
    assert_eq!(cutter.finish(), None, "a model refuses such a scrap");
}

#[test]
fn a_draft_is_cleaned_in_pieces_and_keeps_what_the_model_left() {
    let lists =
        WordLists { corrections: vec![Pair { from: "aster".into(), to: "Astra".into() }], ..WordLists::default() };
    let mut draft = Draft::new(lists, true);
    draft.add("uh ask aster");
    assert_eq!(draft.next_piece(), Some("uh ask Astra"));
    draft.add("and then uh");
    draft.add("aster again");
    assert_eq!(draft.next_piece(), None, "one at a time");
    draft.answer(Some("Ask Astra."));
    assert_eq!(draft.next_piece(), Some("and then uh Astra again"), "what waited goes together");
    assert!(draft.prompt(Some("English")).contains("Ask Astra."));
    draft.stop_cleaning();
    assert!(draft.is_clean());
    assert_eq!(draft.text(), "Ask Astra. and then uh Astra again");
}

#[test]
fn a_text_gets_a_space_where_the_field_has_a_word() {
    let cases = [
        ("", "Hello.", "", "Hello."),
        ("Hi", "there", "", " there"),
        ("Hi.", "There.", "", " There."),
        ("Hi. ", "There.", "Bye", "There. "),
        ("(", "there", ")", "there"),
        ("line\n", "Next.", "\n", "Next."),
        ("你好", "there", "", "there"),
        ("Hi", ", there", "", ", there"),
    ];
    for (before, text, after, expected) in cases {
        assert_eq!(fit(text, before, after), expected, "{before:?} {text:?} {after:?}");
    }
}

#[test]
fn a_change_in_the_field_is_found_among_everything_else() {
    let written = "Can you ask Astor about the text aisle on Tuesday?";
    let found = |now: &str| changes(written, now).into_iter().map(|Pair { from, to }| (from, to)).collect::<Vec<_>>();
    let pair = |from: &str, to: &str| (from.to_owned(), to.to_owned());
    let fixed = "Dear Noor, how are you? Can you ask Astra about the Textile on Tuesday? See you soon.";
    assert_eq!(found(fixed), [pair("Astor", "Astra"), pair("text aisle", "Textile")]);
    assert_eq!(found(&format!("Before. {written} After.")), []);
    assert_eq!(found("Something else entirely."), []);
    assert_eq!(found("Can you ask Astor about the text aisle on Tuesday, please?"), [], "punctuation is no change");
    assert_eq!(found("Can you please ask Astor about the text aisle on Tuesday?"), [], "neither is a new word");
    let names = changes("Astor called at 9. he left", "Astra called at 10. He left").into_iter().map(|pair| pair.from);
    assert_eq!(names.collect::<Vec<_>>(), ["Astor"], "a number or the start of a sentence isn't a misheard word");
}
