//! What a Call does with sound, models and a disk that this file plays.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Range,
    time::Duration,
};

use steno_core::{
    SAMPLE_RATE,
    call::{Action, Call, Event, Lost, Noted, Phase, Plan, Recorded, Room, Status, Trouble},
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

fn new(source: SourceId) -> Recorded {
    Recorded { source, sound: Vec::new(), heard_until: 0 }
}

fn plan() -> Plan {
    Plan {
        mic: new(MIC),
        app: Some(new(APP)),
        is_stopped: false,
        app_mute: Some(false),
        was_muted: false,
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
    let (mut call, started) = Call::start(Plan { app: None, app_mute: None, ..plan() }, at(0));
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

    assert_eq!(call.hear(Event::Stop, at(4)), [Action::SaveStopped, Action::StopRecording]);
    // The last sound is still on its way.
    assert_eq!(call.hear(mic_sound(2..3), at(4)), [write(MIC, 2..3), hear(1, 2..3)]);
    assert_eq!(call.hear(Event::Stopped, at(4)), [Action::Finish { stream: 1 }]);
    assert_eq!(call.status().phase, Phase::Hearing);
    assert_eq!(call.hear(Event::Ended { stream: 1, is_whole: true }, at(5)), []);
    assert_eq!(call.status().phase, Phase::Tidying);
    // This answer is to a question from during the Call, so the last pass still has to begin.
    let noted = |ask, noted| Event::Noted { ask, noted };
    assert_eq!(call.hear(noted(2, Noted::Nothing), at(6)), [Action::Note { ask: 3, is_last: true }]);
    assert_eq!(call.hear(noted(3, Noted::Answered), at(7)), [Action::Note { ask: 4, is_last: true }]);
    assert_eq!(call.hear(noted(4, Noted::Nothing), at(8)), [Action::Complete]);
    assert_eq!((call.status().phase, call.wake_at()), (Phase::Complete, None));
}

#[test]
fn muted_sound_goes_nowhere_and_the_others_are_still_heard() {
    let (mut call, _) = Call::start(plan(), at(0));
    call.hear(mic_sound(0..1), at(1));
    call.hear(Event::AppMute(Some(true)), at(1));
    // What was said before the mute becomes text now.
    assert_eq!(call.hear(mic_sound(1..2), at(2)), [Action::Finish { stream: 1 }]);
    assert_eq!(call.hear(mic_sound(2..3), at(3)), []);
    let theirs = call.hear(Event::Sound { source: APP, sound: sound(0..3) }, at(3));
    assert_eq!(theirs[0], write(APP, 0..3));
    call.hear(Event::AppMute(Some(false)), at(3));
    let listen = Action::Listen { stream: 3, source: MIC, from: sound(3..4).start };
    assert_eq!(call.hear(mic_sound(3..4), at(4)), [write(MIC, 3..4), listen, hear(3, 3..4)]);
}

#[test]
fn a_mute_only_ends_when_somebody_ends_it() {
    let (mut call, _) = Call::start(plan(), at(0));
    let mut mutes = |event| {
        call.hear(event, at(1));
        let Status { is_muted, offers_mute, trouble, .. } = call.status();
        (is_muted, offers_mute, trouble.contains(&Trouble::MuteUnknown))
    };
    assert_eq!(mutes(Event::AppMute(None)), (false, true, true), "it goes on, says so and offers its own mute");
    assert_eq!(mutes(Event::Mute(true)), (true, true, true));
    assert_eq!(mutes(Event::AppMute(Some(false))), (true, true, false));
    assert_eq!(mutes(Event::Mute(false)), (false, false, false));
    assert_eq!(mutes(Event::AppMute(Some(true))), (true, false, false));
    assert_eq!(mutes(Event::AppMute(None)), (true, true, true), "nobody unmuted");
    assert_eq!(mutes(Event::AppMute(Some(true))), (true, false, false), "the app has it back");
    assert_eq!(mutes(Event::AppMute(Some(false))), (false, false, false));

    let (call, _) = Call::start(Plan { was_muted: true, app_mute: None, ..plan() }, at(0));
    assert!(call.status().is_muted, "a crash doesn't unmute");
}

#[test]
fn turns_are_cleaned_in_order_with_what_was_said_before() {
    let lists = WordLists {
        corrections: vec![Pair { from: "steno graph".into(), to: "Stenograph".into() }],
        ..WordLists::default()
    };
    let (mut call, _) = Call::start(Plan { lists, room: Room::Speech, ..plan() }, at(0));
    let long = "This sentence has exactly seven words here. ".repeat(12);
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
    assert_eq!(saved, [(2, "Stenograph works".into()), (5, long.trim().into()), (9, "yes".into())]);
    let (contexts, pieces): (Vec<_>, Vec<_>) = pieces.into_iter().unzip();
    assert_eq!((pieces[0].as_str(), pieces.len()), ("uh Stenograph works", 4), "the long one goes in two pieces");
    assert_eq!(contexts[1], "Speaker 1: Stenograph works\nSpeaker 2: ");
    assert!(contexts[3].ends_with("words here.\nSpeaker 1: ") && contexts[3].len() <= 500);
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
    assert_eq!(call.hear(failed(3), at(302)), [Action::Complete]);
    assert_eq!(call.status().trouble, [Trouble::NotesUnfinished]);
}

#[test]
fn after_a_crash_it_records_first_and_then_catches_up() {
    let mic = Recorded { source: MIC, sound: vec![sound(0..4), sound(6..10)], heard_until: sound(2..3).start };
    let plan = Plan { mic, reminds: false, uncleaned: vec![turn(MIC, 1, "hello")], ..plan() };
    let (mut call, started) = Call::start(plan, at(0));
    let listen = |stream, second| Action::Listen { stream, source: MIC, from: sound(second..second).start };
    let finish = |stream| Action::Finish { stream };
    let expected = [
        Action::Record { source: MIC },
        Action::Record { source: APP },
        listen(1, 2),
        hear(1, 2..4),
        finish(1),
        listen(2, 6),
        hear(2, 6..10),
    ];
    assert_eq!(started[..7], expected);
    assert!(matches!(started[7..], [Action::Clean { .. }, Action::Note { is_last: false, .. }]), "{started:?}");
    let goes_on = call.hear(mic_sound(25..26), at(1));
    let gap = Action::Missing { source: MIC, gap: sound(10..25) };
    assert_eq!(goes_on, [gap, write(MIC, 25..26), finish(2), listen(3, 25), hear(3, 25..26)]);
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
    assert_eq!(trouble(Event::Ended { stream: 1, is_whole: false }, 8), [Trouble::WordsMissing]);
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
    was_muted: bool,
    is_stopped: bool,
    is_complete: bool,
}

/// What the speech model has of a stream.
struct Stream {
    number: u32,
    source: SourceId,
    seconds: VecDeque<u64>,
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
    app_mute: Option<bool>,
    /// Seconds of the microphone that came during a mute.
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
        let (call, todo) = Call::start(Plan { room, ..plan() }, at(0));
        Self {
            random,
            disk: Disk::default(),
            call,
            todo: todo.into(),
            now: at(0),
            second: 0,
            room,
            app_mute: Some(false),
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
        (self.cleaning, self.noting, self.stops) = (None, None, false);
        self.app_mute = self.random.one_of(&[None, Some(false), Some(true)]);
        let recorded = |source| Recorded {
            source,
            sound: self
                .disk
                .sound
                .get(&source)
                .into_iter()
                .flatten()
                .map(|second| sound(*second..second + 1))
                .collect(),
            heard_until: self.disk.heard_until.get(&source).copied().unwrap_or(0),
        };
        let is_uncleaned = |turn: &&Turn| !self.disk.cleaned.contains_key(&turn.id);
        let plan = Plan {
            mic: recorded(MIC),
            app: Some(recorded(APP)),
            is_stopped: self.disk.is_stopped,
            app_mute: self.app_mute,
            was_muted: self.disk.was_muted,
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
                Action::Listen { .. } => assert!(self.room >= Room::Speech),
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
                _ => {}
            }
            self.todo.push_back(action);
        }
        let status = self.call.status();
        assert!(status.phase >= self.phase && status.trouble.len() <= 6);
        assert!(status.is_muted || self.app_mute != Some(true) || status.phase == Phase::Complete);
        (self.phase, self.disk.was_muted) = (status.phase, status.is_muted);
        assert!(self.call.wake_at().is_none_or(|wake| wake > self.now), "it asks for a moment that has passed");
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
                self.streams.push(Stream { number: stream, source, seconds: VecDeque::new(), is_finished: false });
            }
            Some(Action::Hear { stream, sound }) => {
                let stream = self.streams.iter_mut().find(|there| there.number == stream).unwrap();
                assert!(!stream.is_finished);
                for second in seconds(&sound) {
                    assert!(self.disk.sound[&stream.source].contains(&second), "not on the disk yet");
                    assert!(stream.seconds.back().is_none_or(|last| last + 1 == second), "a gap within a stream");
                    stream.seconds.push_back(second);
                }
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
            Some(Action::Complete) => {
                assert!(self.todo.is_empty() && self.is_last_pass_done);
                self.disk.is_complete = true;
            }
            _ => {}
        }
    }

    /// The first stream of a Source gives the turn of its next second, or ends.
    fn speak(&mut self) {
        let Some(source) = self.streams.first().map(|_| self.random.one_of(&[MIC, APP])) else { return };
        let Some(place) = self.streams.iter().position(|stream| stream.source == source) else { return };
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
            self.tell(Event::Ended { stream, is_whole: true });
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
        for source in [MIC, APP] {
            // Sometimes a device gives nothing.
            if self.random.below(12) > 0 && !self.disk.is_stopped {
                if source == MIC && self.call.status().is_muted {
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
                self.app_mute = self.random.one_of(&[None, Some(false), Some(true)]);
                self.tell(Event::AppMute(self.app_mute));
            }
            3 => {
                let is_muted = self.random.below(3) == 0;
                self.tell(Event::Mute(is_muted));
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
            7..12 => self.clean(),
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
