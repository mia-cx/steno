//! Made-up models hear a recording the way the app's own do.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use steno_phone::{
    Delivery, Entry, Heard, KeyError, KeyStore, Line, Pair, Place, Recording, Steno, Step, Token, WordLists,
};

#[derive(Default)]
struct Keys(Mutex<HashMap<String, Vec<u8>>>);

impl KeyStore for Keys {
    fn read(&self, name: String) -> Result<Vec<u8>, KeyError> {
        self.0.lock().unwrap().get(&name).cloned().ok_or(KeyError::Missing)
    }

    fn write(&self, name: String, key: Vec<u8>) -> Result<(), KeyError> {
        self.0.lock().unwrap().insert(name, key);
        Ok(())
    }
}

struct Phone {
    folder: tempfile::TempDir,
    keys: Arc<Keys>,
}

impl Phone {
    fn new() -> Self {
        Self { folder: tempfile::tempdir().unwrap(), keys: Arc::default() }
    }

    fn open(&self) -> Arc<Steno> {
        Steno::open(self.folder.path().to_str().unwrap().into(), self.keys.clone()).unwrap()
    }
}

/// What people say at which moment, and who talks from when to when. In seconds.
#[derive(Clone, Default)]
struct Room {
    words: Vec<(&'static str, f64, f64)>,
    talking: Vec<(usize, f64, f64)>,
}

const RATE: f64 = 16_000.0;
/// Small enough to survive the 16 bits of a recording.
const CODES: u64 = 32_000;

fn at(seconds: f64) -> u64 {
    (seconds * RATE).round() as u64
}

/// Sound that says which moment it is: every two samples hold the low and the high part of their own place.
fn sound(from: f64, to: f64) -> Vec<f32> {
    let code = |place: u64| {
        if place.is_multiple_of(2) { (place / 2 % CODES) as f32 } else { -((place / 2 / CODES + 1) as f32) }
    };
    (at(from)..at(to)).map(|place| code(place) / 32_767.0).collect()
}

/// The moment of the first of these samples.
fn moment(samples: &[f32]) -> u64 {
    let code = |place: usize| (samples[place] * 32_767.0).round() as i64;
    let skipped = usize::from(code(0) < 0);
    2 * (code(skipped) as u64 + CODES * (-code(skipped + 1) - 1) as u64) - skipped as u64
}

/// Models that hear the room, and know nothing about the recording besides the sound they get.
struct Models {
    room: Room,
    lines: Vec<Line>,
    pending: String,
    /// When the words model started afresh, how much it heard since, and the moment until which it gave words.
    began: u64,
    heard: u64,
    given: u64,
    restarts: usize,
}

impl Models {
    fn new(room: &Room) -> Self {
        Self {
            room: room.clone(),
            lines: Vec::new(),
            pending: String::new(),
            began: 0,
            heard: 0,
            given: 0,
            restarts: 0,
        }
    }

    fn take(&mut self, heard: Heard) {
        for line in heard.lines {
            let place = line.number as usize;
            self.lines.resize(self.lines.len().max(place + 1), line.clone());
            self.lines[place] = line;
        }
        self.pending = heard.pending.unwrap_or(std::mem::take(&mut self.pending));
    }

    /// Does what the recording says, until it has to wait or is done.
    fn hear(&mut self, recording: &Recording, most_steps: usize) -> bool {
        for _ in 0..most_steps {
            match recording.next_step().unwrap() {
                Step::Words { samples, is_first, is_last } => {
                    if is_first {
                        (self.began, self.heard) = (if samples.is_empty() { 0 } else { moment(&samples) }, 0);
                        self.given = self.began;
                        self.restarts += 1;
                    }
                    self.heard += samples.len() as u64;
                    // The last two seconds can still change, until nothing follows.
                    let known = if is_last { self.heard } else { self.heard.saturating_sub(at(2.0)) };
                    let until = self.began + known;
                    let new = self.room.words.iter().filter(|(_, start, _)| (self.given..until).contains(&at(*start)));
                    let token = |(text, start, end): &(&str, f64, f64)| Token {
                        text: (*text).into(),
                        start: at(*start) - self.began,
                        end: at(*end) - self.began,
                    };
                    let tokens = new.map(token).collect();
                    self.given = until.max(self.given);
                    let heard = recording.hear_words(tokens, known).unwrap();
                    self.take(heard);
                }
                Step::Speakers { samples, .. } => {
                    let first = if samples.is_empty() { 0 } else { moment(&samples) };
                    let mut levels = vec![0.05; samples.len() / 160 * 8];
                    for (frame, levels) in levels.chunks_mut(8).enumerate() {
                        let now = first + frame as u64 * 160;
                        for (who, start, end) in &self.room.talking {
                            if (at(*start)..at(*end)).contains(&now) {
                                levels[*who] = 0.9;
                            }
                        }
                    }
                    let heard = recording.hear_speakers(levels).unwrap();
                    self.take(heard);
                }
                Step::Voice { samples, .. } => {
                    assert_eq!(samples.len() % 4096, 0);
                    let talks = |piece: &[f32]| {
                        let (start, mut words) = (moment(piece), self.room.words.iter());
                        if words.any(|(_, from, to)| at(*from) < start + 4096 && at(*to) > start) { 0.9 } else { 0.1 }
                    };
                    recording.hear_voice(samples.chunks(4096).map(talks).collect());
                }
                Step::Wait => return false,
                Step::Done { heard } => {
                    self.take(heard);
                    return true;
                }
            }
        }
        false
    }

    fn texts(&self) -> Vec<(u32, &str)> {
        self.lines.iter().map(|line| (line.speaker, line.raw.as_str())).collect()
    }
}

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
    let memo = steno.clone().start_memo("a1".into(), Place::DailyNote).unwrap().unwrap();
    assert!(steno.clone().start_memo("a1".into(), Place::DailyNote).unwrap().is_none());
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

    // An answer only counts after the Memo was sent.
    let delivery = || steno.memo("a1".into()).unwrap().unwrap().delivery;
    steno.delivered("a1".into()).unwrap();
    assert_eq!(delivery(), Delivery::Waiting);
    steno.sent("a1".into()).unwrap();
    assert_eq!(delivery(), Delivery::Sent);
    for _ in 0..2 {
        steno.delivered("a1".into()).unwrap();
        steno.sent("a1".into()).unwrap();
        assert_eq!(delivery(), Delivery::Done);
    }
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
            let memo = phone.open().start_memo(id.clone(), Place::NewNote).unwrap().unwrap();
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
