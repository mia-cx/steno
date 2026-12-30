//! Sound in which every sample says when it was made, and an owner who does everything at any moment.
//!
//! Callbacks come late, the Engine is busy with something else, and Steno dies in between. Afterwards no sample from
//! outside of what the owner allowed is on the disk or was given to a model, and nothing that they allowed is missing
//! without a gap.
use super::{
    gate::Gate,
    live::EDGE,
    parts::{Parts, Pressure, Question, TextModel, Update, Wish},
    *,
};
use crate::made_up::Keys;
use core::prelude::v1::test;
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::UNIX_EPOCH,
};
use steno_core::transcript::SourceId;
use steno_mac::{
    call::{Event as Side, place},
    microphone::{Chunk, Event as Heard},
};
use steno_store::Audio;

/// Time goes on in steps of 10 milliseconds.
const STEP: u64 = 160;
const STEP_NS: u64 = 10_000_000;
/// After this many samples, the numbers in them begin again: about a second.
const ROUND: u64 = 1 << 14;
/// A shorter hole isn't worth showing, as in the rules.
const HOLE: u64 = SAMPLE_RATE as u64;
const SIDES: [SourceId; 2] = [SourceId(0), SourceId(1)];

/// The sample that was made at this moment, counted in samples. The disk rounds it a little, and it is still clear.
fn mark(moment: u64) -> f32 {
    (moment % ROUND + 1) as f32 / ROUND as f32
}

fn is_mark(sample: f32, moment: u64) -> bool {
    (sample * ROUND as f32 - (moment % ROUND + 1) as f32).abs() < 0.75
}

/// The generator that Knuth gives for MMIX. The upper bits are the random ones.
struct Random(u64);

impl Random {
    fn below(&mut self, most: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % most
    }
}

/// What a model got: whose sound it is, from which place on, and the samples.
type Given = Arc<Mutex<Vec<(CallId, SourceId, u64, Vec<f32>)>>>;

/// The number of the recording, when it began, and when somebody ended it. `None` once all of its sound came out.
type Recording = Arc<Mutex<Option<(u64, u64, Option<u64>)>>>;

/// A microphone and an app that are only numbers. It counts in samples since the beginning of time.
struct Numbers {
    clock: Arc<AtomicU64>,
    recording: Recording,
    given: Given,
    streams: BTreeMap<u64, usize>,
}

fn now(clock: &AtomicU64) -> u64 {
    clock.load(Ordering::Relaxed)
}

impl Parts for Numbers {
    fn time(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_780_000_000) + Duration::from_nanos(now(&self.clock))
    }

    fn record(&mut self, call: u64, _: Option<&str>) -> Result<u64, steno_mac::Error> {
        let began = now(&self.clock);
        let before = self.recording.lock().unwrap().replace((call, began, None));
        assert!(before.is_none(), "two recordings at once");
        Ok(began)
    }

    fn stop_recording(&mut self, at: u64) {
        let mut recording = self.recording.lock().unwrap();
        recording.as_mut().expect("a recording").2.get_or_insert(at);
    }

    fn is_open(&self, _: &str) -> bool {
        true
    }

    fn clear_again(&self, microphone: &[f32], _: &[f32]) -> Vec<f32> {
        microphone.into()
    }

    fn tells_people_apart(&self) -> bool {
        true
    }

    fn listen(&mut self, stream: u64, (call, source): (CallId, SourceId), _: bool, from: u64) {
        let mut given = self.given.lock().unwrap();
        self.streams.insert(stream, given.len());
        given.push((call, source, from, Vec::new()));
    }

    fn hear(&mut self, stream: u64, samples: &[f32]) {
        self.given.lock().unwrap()[self.streams[&stream]].3.extend(samples);
    }

    fn finish(&mut self, _: u64) {}
    fn forget(&mut self, _: u64) {}

    fn speech(&mut self, _: steno_speech::Event) -> Option<Input> {
        None
    }

    fn language(&mut self, _: &str) -> Option<String> {
        None
    }

    fn clean(&mut self, _: u64, _: String) {}
    fn ask(&mut self, _: u64, _: &TextModel, _: Question) {}
    fn stop(&mut self, _: u64) {}

    fn pressure(&self) -> Pressure {
        Pressure::None
    }

    fn show(&mut self, _: Update) {}
}

/// What the owner wanted, written down by the test itself: for each side, when it could be heard and in which Call.
#[derive(Default)]
struct Truth {
    allowed: [Vec<(CallId, Range<u64>)>; 2],
}

struct World {
    random: Random,
    clock: Arc<AtomicU64>,
    gate: Arc<Gate>,
    calls: Option<Calls<Numbers>>,
    recording: Recording,
    given: Given,
    /// Sound that was made and didn't come out yet: when it does, and what.
    late: VecDeque<(u64, Input)>,
    /// What the Engine of Calls didn't get to yet.
    inbox: VecDeque<Input>,
    truth: Truth,
    crashes: Vec<u64>,
    is_on: bool,
    is_muted: bool,
    dictates: bool,
    /// The recording that the owner ended last. What it still hears belongs to nobody, also when the next Call is asked for.
    over: Option<u64>,
    /// For how many steps a Call was wanted that didn't record.
    waits: u32,
    has_app: bool,
    folder: tempfile::TempDir,
    keys: Keys,
}

impl World {
    fn new(seed: u64) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let keys = Keys::new(folder.path().join("keys"));
        let mut world = Self {
            random: Random(seed),
            clock: Arc::new(AtomicU64::new(STEP_NS * 100)),
            gate: Arc::default(),
            calls: None,
            recording: Arc::default(),
            given: Given::default(),
            late: VecDeque::new(),
            inbox: VecDeque::new(),
            truth: Truth::default(),
            crashes: Vec::new(),
            is_on: false,
            is_muted: false,
            dictates: false,
            over: None,
            waits: 0,
            has_app: !seed.is_multiple_of(3),
            folder,
            keys,
        };
        world.start();
        world
    }

    fn store(&self) -> Store {
        Store::open(&self.folder.path().join("store"), &self.keys).unwrap()
    }

    fn since(&self) -> Duration {
        Duration::from_nanos(now(&self.clock))
    }

    fn start(&mut self) {
        let store = self.store();
        let is_free = (0..500).any(|_| {
            let is_free = store.resume_calls().is_ok();
            is_free || {
                std::thread::sleep(Duration::from_millis(10));
                false
            }
        });
        assert!(is_free, "the last Steno still runs");
        let clock = self.clock.clone();
        self.gate = Arc::new(Gate::new(move || now(&clock)));
        self.recording = Arc::default();
        let parts = Numbers {
            clock: self.clock.clone(),
            recording: self.recording.clone(),
            given: self.given.clone(),
            streams: BTreeMap::new(),
        };
        let log = Log::to(self.folder.path().join("steno.log"));
        let settings = Settings { memory: 16, ..Settings::default() };
        let mut calls = Calls::new(parts, store, settings, log, self.gate.clone());
        calls.start(self.since());
        self.calls = Some(calls);
    }

    /// Everything in memory is gone, and Steno is back after a while.
    fn crash(&mut self) {
        self.calls = None;
        self.crashes.push(now(&self.clock) / STEP_NS * STEP);
        self.late.clear();
        self.inbox.clear();
        (self.dictates, self.over) = (false, None);
        let gone = self.random.below(300);
        self.clock.fetch_add(gone * STEP_NS, Ordering::Relaxed);
        self.start();
        // Whether it goes on is up to Steno. It may stop too early, but it never goes on after the end.
        let goes_on = self.recording.lock().unwrap().is_some();
        assert!(self.is_on || !goes_on, "it records again after the owner ended it");
        self.is_on = goes_on;
        if goes_on {
            // An unmute that was only just clicked can get lost. A mute never does.
            let is_muted = self.gate.now().is_muted;
            assert!(is_muted || !self.is_muted, "a crash ended the mute");
            self.is_muted = is_muted;
        }
    }

    fn wish(&mut self, wish: Wish) {
        self.gate.hear(&wish);
        self.inbox.push_back(wish.into());
    }

    fn begin(&mut self) {
        let app = self.has_app.then(|| ("com.microsoft.teams2".to_owned(), "Teams".to_owned()));
        self.wish(Wish::Start(app));
        (self.is_on, self.is_muted) = (true, false);
    }

    fn act(&mut self) {
        match self.random.below(1_400) {
            0..12 if !self.is_on => self.begin(),
            12..15 => {
                self.over = self.recording.lock().unwrap().map(|(call, ..)| call);
                self.wish(Wish::Stop);
                self.is_on = false;
                match self.random.below(4) {
                    // Before anybody but the gate knows.
                    0 => self.crash(),
                    // Its last sound is still on its way.
                    1 => self.begin(),
                    _ => {}
                }
            }
            15..30 if self.is_on => {
                self.is_muted = !self.is_muted;
                self.wish(Wish::Mute(self.is_muted));
                if self.random.below(8) == 0 {
                    self.crash();
                }
            }
            30..32 => self.crash(),
            // The key to talk goes down or up. Talk is busy, and finds out later whether a dictation comes of it.
            32..40 if !self.dictates => {
                self.gate.key_down();
                let begins = self.random.below(4) > 0;
                self.dictates = begins;
                for _ in 0..self.random.below(30) {
                    self.step();
                }
                if begins {
                    self.gate.dictates(true);
                }
                self.gate.key_is_known();
            }
            32..50 if self.dictates => {
                self.gate.dictates(false);
                self.dictates = false;
            }
            _ => {}
        }
    }

    /// The next 10 milliseconds: both sides make sound, late sound comes out, and the Engine does something or not.
    fn step(&mut self) {
        let began = now(&self.clock);
        self.clock.fetch_add(STEP_NS, Ordering::Relaxed);
        let recording = *self.recording.lock().unwrap();
        if let Some((call, since, None)) = recording {
            let at = place(since, began);
            let marks = (0..STEP).map(|n| mark(began / STEP_NS * STEP + n)).collect::<Vec<_>>();
            let chunk = || Chunk { at, samples: marks.clone() };
            let mut comes = |event, delay: u64| {
                let last = self.late.iter().map(|(at, _)| *at).max().unwrap_or(0);
                self.late.push_back(((began + delay * STEP_NS).max(last), Input::Sound { call, event }));
            };
            // The echo canceller holds the copy for the models for a while.
            let delay = self.random.below(40) * u64::from(self.random.below(30) == 0);
            comes(Side::Microphone(Heard::Audio(chunk())), delay);
            if self.has_app {
                comes(Side::App(Heard::Audio(chunk())), 0);
            }
            comes(Side::Voice(chunk()), delay);
            let id = self.store_id(call);
            let mut allow = |side: usize| {
                let (all, now) = (&mut self.truth.allowed[side], began / STEP_NS * STEP);
                match all.last_mut().filter(|(of, last)| *of == id && last.end == now) {
                    Some((_, last)) => last.end = now + STEP,
                    None => all.push((id, now..now + STEP)),
                }
            };
            if self.is_on && self.over != Some(call) {
                // Nobody can read the mute of the app, so what the owner dictates meanwhile is private.
                if !self.is_muted && !(self.dictates && self.has_app) {
                    allow(0);
                }
                if self.has_app {
                    allow(1);
                }
            }
        }
        self.waits = if self.is_on && recording.is_none() { self.waits + 1 } else { 0 };
        assert!(self.waits < 500, "the owner started a Call, and nothing records it");
        // The recording ends once all of its sound came out.
        if let Some((call, _, Some(_))) = recording
            && self.late.is_empty()
        {
            *self.recording.lock().unwrap() = None;
            self.inbox.push_back(Input::Stopped(call));
        }
        while let Some((_, input)) = self.late.pop_front_if(|(at, _)| *at <= began) {
            self.inbox.push_back(input);
        }
        let is_busy = self.random.below(100) < 60;
        for _ in 0..if is_busy { 0 } else { self.random.below(20) } {
            self.work();
        }
    }

    /// The Engine does the next thing in its inbox, or looks at the time.
    fn work(&mut self) {
        let since = self.since();
        let calls = self.calls.as_mut().expect("it runs");
        let input = self.inbox.pop_front();
        let is_time = calls.wake_at().is_some_and(|wake_at| wake_at <= since);
        if let Some(input) = input.or(is_time.then_some(Input::Tick)) {
            calls.hear(input, since);
        }
    }

    /// The Call that this recording belongs to.
    fn store_id(&self, call: u64) -> CallId {
        let live = self.calls.as_ref().and_then(|calls| calls.live.as_ref()).expect("a Call records");
        assert_eq!(live.epoch(), call);
        live.id
    }

    /// Everything that is left comes out, and the Call ends.
    fn finish(&mut self) {
        self.gate.key_is_known();
        self.wish(Wish::Stop);
        self.is_on = false;
        for _ in 0..300 {
            self.clock.fetch_add(STEP_NS, Ordering::Relaxed);
            let recording = *self.recording.lock().unwrap();
            self.inbox.extend(self.late.drain(..).map(|(_, input)| input));
            if let Some((call, _, Some(_))) = recording {
                *self.recording.lock().unwrap() = None;
                self.inbox.push_back(Input::Stopped(call));
            }
            while !self.inbox.is_empty() {
                self.work();
            }
            self.work();
        }
        assert!(self.recording.lock().unwrap().is_none(), "the microphone is still on");
        assert!(self.calls.as_ref().unwrap().live.as_ref().is_none_or(|live| !live.is_recording()));
        self.calls = None;
    }

    /// Checks every sample, on the disk and at the models. Gives how many there are.
    fn check(&self) -> usize {
        let store = self.store();
        let mut count = 0;
        for call in store.calls().unwrap() {
            let began = call.started_at.duration_since(UNIX_EPOCH).unwrap() - Duration::from_secs(1_780_000_000);
            // The clock of the wall has milliseconds, and every recording began at a step of 10 of them.
            let began = began.as_nanos() as u64 / STEP_NS * STEP;
            for (side, source) in SIDES.into_iter().enumerate() {
                let allowed: Vec<_> = self.truth.allowed[side].iter().filter(|(of, _)| *of == call.id).collect();
                let is_allowed = |moment: u64| allowed.iter().any(|(_, range)| range.contains(&moment));
                let mut kept: Vec<Range<u64>> = Vec::new();
                let mut check = |place: u64, sample: f32, from: &str| {
                    let moment = began + place;
                    let what = || format!("Call {}, side {side}, {from}: {moment}", call.id.0);
                    assert!(is_mark(sample, moment), "{} holds sound from another moment: {sample}", what());
                    assert!(is_allowed(moment), "{} wasn't allowed", what());
                    count += 1;
                };
                let sound = store.listen(Audio::Call(call.id, source)).unwrap();
                for piece in sound.into_iter().flat_map(|mut sound| sound.pieces_from(0).collect::<Vec<_>>()) {
                    let piece = piece.unwrap();
                    let end = piece.start + piece.samples.len() as u64;
                    piece.samples.iter().zip(piece.start..).for_each(|(sample, place)| check(place, *sample, "disk"));
                    kept.push(began + piece.start..began + end);
                }
                let given = self.given.lock().unwrap();
                for (_, _, from, samples) in given.iter().filter(|(of, there, ..)| (*of, *there) == (call.id, source)) {
                    let heard = samples.iter().zip(*from..).filter(|(sample, _)| **sample != 0.);
                    heard.for_each(|(sample, place)| check(place, *sample, "model"));
                }
                // The other way around: what was allowed is there, or a gap says that it isn't.
                let gaps = store.gaps(call.id).unwrap();
                let gaps = gaps.iter().filter(|gap| gap.source.is_none_or(|of| of == source));
                kept.extend(gaps.map(|gap| began + gap.gap.start..began + gap.gap.end));
                kept.sort_by_key(|range| range.start);
                for (_, range) in &allowed {
                    let mut missing = range.start;
                    for there in kept.iter().filter(|there| there.end > range.start && there.start < range.end) {
                        let hole = missing..there.start;
                        assert!(
                            hole.end <= hole.start + HOLE + 2 * EDGE,
                            "Call {}, side {side}: nothing says that {hole:?} of {range:?} is missing",
                            call.id.0
                        );
                        missing = missing.max(there.end);
                    }
                    // When it died right around the end, the Call ends where its sound did. What was on its way is gone.
                    let is_crash = self.crashes.iter().any(|at| (range.end..range.end + HOLE).contains(at));
                    let most = if is_crash { 2 * HOLE } else { HOLE + 2 * EDGE };
                    assert!(range.end <= missing + most, "{:?}, side {side}: {missing}..{range:?}", call.id);
                }
            }
        }
        count
    }
}

fn play(seed: u64) -> usize {
    let mut world = World::new(seed);
    for _ in 0..4_000 {
        world.act();
        world.step();
    }
    world.finish();
    world.check()
}

#[test]
fn no_sample_from_outside_is_kept_or_heard_and_none_inside_is_missing() {
    // More of them take a minute, for whoever changes something here.
    let seeds = std::env::var("STENO_SEEDS").map_or(20, |seeds| seeds.parse().unwrap());
    // One of them alone, to look at it.
    if let Ok(seed) = std::env::var("STENO_SEED") {
        println!("{} samples", play(seed.parse().unwrap()));
        return;
    }
    let next = AtomicU64::new(0);
    let count: usize = std::thread::scope(|threads| {
        let run = || {
            let mut count = 0;
            loop {
                let seed = next.fetch_add(1, Ordering::Relaxed);
                if seed >= seeds {
                    return count;
                }
                count += std::panic::catch_unwind(|| play(seed)).unwrap_or_else(|_| panic!("seed {seed}"));
            }
        };
        let threads: Vec<_> = (0..6).map(|_| threads.spawn(run)).collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).sum()
    });
    assert!(count > seeds as usize * 10 * SAMPLE_RATE as usize, "{count} samples: this proves little");
    println!("{count} samples, each in its own place");
}
