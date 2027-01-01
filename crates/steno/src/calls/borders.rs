//! Sound in which every sample says when it was made, and an owner who does everything at any moment.
//!
//! Callbacks come late, the Engine is busy with something else, the disk is slow, keys go down before the last ones were
//! heard, and Steno dies in between. Afterwards no sample from outside of what the owner allowed is on the disk or was
//! given to a model, and nothing that they allowed is missing without a gap.
//!
//! The owner has a diary of their own, with their own numbers for Calls. What Steno thinks is never asked.
use super::{
    gate::{Gate, Mark},
    live::EDGE,
    parts::{Parts, Pressure, Question, TextModel, Update, Wish},
    *,
};
use crate::made_up::Keys;
use core::prelude::v1::test;
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
        mpsc::channel,
    },
    thread::JoinHandle,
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
/// A sample holds one digit of its moment, and the disk still keeps this many apart.
const DIGITS: u64 = 1 << 14;
/// A shorter hole isn't worth showing, as in the rules.
const HOLE: u64 = SAMPLE_RATE as u64;
const SIDES: [SourceId; 2] = [SourceId(0), SourceId(1)];

/// The sample that this side made at this moment, counted in samples. Two of them in a row hold the whole moment, and the
/// sides have another sign, so sound from elsewhere never looks right.
fn mark(side: usize, moment: u64) -> f32 {
    let pair = moment / 2;
    let digit = if moment.is_multiple_of(2) { pair / DIGITS } else { pair % DIGITS };
    let level = (digit + 1) as f32 / DIGITS as f32;
    if side == 0 { level } else { -level }
}

fn is_mark(sample: f32, side: usize, moment: u64) -> bool {
    ((sample - mark(side, moment)) * DIGITS as f32).abs() < 0.75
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

/// The number of the recording, when it began, and when Steno ended it. `None` once all of its sound came out.
type Recording = Arc<Mutex<Option<(u64, u64, Option<u64>)>>>;

/// A microphone and an app that are only numbers. It counts in samples since the beginning of time.
struct Numbers {
    clock: Arc<AtomicU64>,
    recording: Recording,
    given: Given,
    streams: BTreeMap<u64, usize>,
    /// What the owner does while Steno goes on with a Call after a start.
    gate: Weak<Gate>,
    busy: Arc<Mutex<Busy>>,
}

fn now(clock: &AtomicU64) -> u64 {
    clock.load(Ordering::SeqCst)
}

impl Parts for Numbers {
    fn time(&self) -> SystemTime {
        let restores = self.busy.lock().unwrap().restores.take();
        match restores {
            Some((0, act)) => {
                tell_gate(&self.gate.upgrade().unwrap(), &act);
                self.busy.lock().unwrap().done = Some((now(&self.clock), act, None));
            }
            Some((left, act)) => self.busy.lock().unwrap().restores = Some((left - 1, act)),
            None => {}
        }
        UNIX_EPOCH + Duration::from_secs(1_780_000_000) + Duration::from_nanos(now(&self.clock))
    }

    fn record(&mut self, call: u64, _: Option<&str>) -> Result<u64, steno_mac::Error> {
        let began = now(&self.clock);
        let before = self.recording.lock().unwrap().replace((call, began, None));
        assert!(before.is_none(), "two recordings at once");
        Ok(began)
    }

    fn stop_recording(&mut self, _: u64) {
        let mut recording = self.recording.lock().unwrap();
        recording.as_mut().expect("a recording").2.get_or_insert(now(&self.clock));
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

    fn use_servers(&mut self, _: Vec<String>) {}
    fn use_speech(&mut self, _: PathBuf) {}

    fn pressure(&self) -> Pressure {
        Pressure::None
    }

    fn show(&mut self, _: Update) {}
}

/// What a key press is for.
#[derive(Clone, Copy, PartialEq)]
enum Press {
    Begins,
    /// Talk goes on without holding the key, until the next press.
    Ends,
    Nothing,
    /// Another key comes right after it. Talk records until then, and nobody dictated.
    Combined,
}

/// What Talk still has to hear.
enum Key {
    Down(Press),
    Up,
}

/// Something that the owner does while the disk is busy.
#[derive(Clone)]
enum Act {
    Wish(Wish),
    Press(Press),
    Quit,
}

/// What the owner did, in their own words: from when until when. A Call has its place here as its number.
#[derive(Default)]
struct Diary {
    calls: Vec<Range<u64>>,
    mutes: Vec<Range<u64>>,
    dictations: Vec<Range<u64>>,
}

fn begins(there: &mut Vec<Range<u64>>, at: u64) {
    there.push(at..u64::MAX);
}

fn ends(there: &mut [Range<u64>], at: u64) {
    if let Some(last) = there.last_mut().filter(|last| last.end == u64::MAX) {
        last.end = at;
    }
}

fn is_in(there: &[Range<u64>], at: u64) -> bool {
    there.iter().any(|range| range.contains(&at))
}

impl Diary {
    fn write(&mut self, act: &Act, at: u64) {
        match act {
            Act::Wish(Wish::Start(_)) => begins(&mut self.calls, at),
            Act::Wish(Wish::Stop) | Act::Quit => {
                ends(&mut self.calls, at);
                ends(&mut self.mutes, at);
            }
            Act::Wish(Wish::Mute(true)) => begins(&mut self.mutes, at),
            Act::Wish(Wish::Mute(false)) => ends(&mut self.mutes, at),
            Act::Press(Press::Begins) => begins(&mut self.dictations, at),
            Act::Press(Press::Ends) => ends(&mut self.dictations, at),
            Act::Wish(_) | Act::Press(Press::Nothing | Press::Combined) => {}
        }
    }

    fn call(&self, at: u64) -> Option<usize> {
        self.calls.iter().position(|call| call.contains(&at))
    }

    /// The Call that may hear this side now. Nobody can read the mute of the app, so what the owner dictates meanwhile is
    /// private.
    fn allows(&self, side: usize, at: u64, has_app: bool) -> Option<usize> {
        let is_private = is_in(&self.mutes, at) || has_app && is_in(&self.dictations, at);
        self.call(at).filter(|_| side == 1 || !is_private)
    }
}

/// The mark on a disk that takes its time. Meanwhile the clock goes on, and the owner does something.
struct Slow {
    mark: Sure,
    clock: Arc<AtomicU64>,
    gate: Weak<Gate>,
    busy: Arc<Mutex<Busy>>,
}

#[derive(Default)]
struct Busy {
    /// For how many steps the next write takes before and after something happens, and what.
    next: Option<(u64, u64, Option<Act>)>,
    /// It is the next time that the mark is made, and else the next time that it goes.
    is_vouch: bool,
    /// The same for a Call that goes on after a start. It happens when Steno looks at the time for this many times more.
    restores: Option<(u64, Act)>,
    /// When it happened.
    done: Option<(u64, Act, Option<JoinHandle<()>>)>,
}

impl Slow {
    fn wait(&self, is_vouch: bool) {
        let mut busy = self.busy.lock().unwrap();
        let next = if busy.is_vouch == is_vouch { busy.next.take() } else { None };
        drop(busy);
        let Some((before, after, act)) = next else { return };
        self.clock.fetch_add(before * STEP_NS, Ordering::SeqCst);
        if let Some(act) = act {
            let (at, gate, act_now) = (now(&self.clock), self.gate.upgrade().unwrap(), act.clone());
            let (tell, is_done) = channel();
            let owner = std::thread::spawn(move || {
                tell_gate(&gate, &act_now);
                let _ = tell.send(());
            });
            // Somebody who waits for the disk only gets there later.
            let _ = is_done.recv_timeout(Duration::from_millis(20));
            self.busy.lock().unwrap().done = Some((at, act, Some(owner)));
        }
        self.clock.fetch_add(after * STEP_NS, Ordering::SeqCst);
    }
}

impl Mark for Slow {
    fn vouch(&self, call: CallId, is_still: &dyn Fn() -> bool) -> steno_store::Result<()> {
        self.mark.vouch(call, || {
            self.wait(true);
            is_still()
        })
    }

    fn doubt(&self) -> steno_store::Result<()> {
        self.wait(false);
        self.mark.doubt()
    }
}

fn tell_gate(gate: &Gate, act: &Act) {
    match act {
        Act::Wish(wish) => gate.hear(wish),
        Act::Press(_) => gate.key_down(),
        Act::Quit => gate.end(),
    }
}

struct World {
    random: Random,
    clock: Arc<AtomicU64>,
    /// Until when both sides made their sound.
    made: u64,
    gate: Arc<Gate>,
    calls: Option<Calls<Numbers>>,
    recording: Recording,
    given: Given,
    /// Sound that was made and didn't come out yet: when it does, and what.
    late: VecDeque<(u64, Input)>,
    /// What the Engine of Calls didn't get to yet.
    inbox: VecDeque<Input>,
    /// And Talk.
    keys_down: VecDeque<Key>,
    busy: Arc<Mutex<Busy>>,
    diary: Diary,
    /// For each side, the steps in which a recording of this Call heard something that it may.
    heard: [Vec<(usize, Range<u64>)>; 2],
    crashes: Vec<u64>,
    is_on: bool,
    is_muted: bool,
    dictates: bool,
    /// Since when the key to talk is down, and what for.
    held: Option<(u64, Press)>,
    /// For how many steps a Call was wanted that didn't record.
    waits: u32,
    /// Everything is on the disk after the owner quit.
    has_left: bool,
    has_app: bool,
    folder: tempfile::TempDir,
    keys: Keys,
}

/// A moment on the clock, counted in samples.
fn moment(clock: u64) -> u64 {
    clock / STEP_NS * STEP
}

impl World {
    fn new(seed: u64) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let keys = Keys::new(folder.path().join("keys"));
        let mut world = Self {
            random: Random(seed),
            clock: Arc::new(AtomicU64::new(STEP_NS * 100)),
            made: STEP_NS * 100,
            gate: Arc::default(),
            calls: None,
            recording: Arc::default(),
            given: Given::default(),
            late: VecDeque::new(),
            inbox: VecDeque::new(),
            keys_down: VecDeque::new(),
            busy: Arc::default(),
            diary: Diary::default(),
            heard: Default::default(),
            crashes: Vec::new(),
            is_on: false,
            is_muted: false,
            dictates: false,
            held: None,
            waits: 0,
            has_left: false,
            has_app: !seed.is_multiple_of(3),
            folder,
            keys,
        };
        world.start(None);
        world
    }

    fn store(&self) -> Store {
        Store::open(&self.folder.path().join("store"), &self.keys).unwrap()
    }

    fn since(&self) -> Duration {
        Duration::from_nanos(now(&self.clock))
    }

    fn start(&mut self, restores: Option<(u64, Act)>) {
        let store = self.store();
        let clock = self.clock.clone();
        self.gate = Arc::new(Gate::new(move || now(&clock)));
        self.recording = Arc::default();
        self.busy = Arc::new(Mutex::new(Busy { restores, ..Busy::default() }));
        let parts = Numbers {
            gate: Arc::downgrade(&self.gate),
            busy: self.busy.clone(),
            clock: self.clock.clone(),
            recording: self.recording.clone(),
            given: self.given.clone(),
            streams: BTreeMap::new(),
        };
        let log = Log::to(self.folder.path().join("steno.log"));
        let settings = Settings { memory: 16, ..Settings::default() };
        let mark = store.sure();
        let mut calls = Calls::new(parts, store, settings, log, self.gate.clone());
        let (clock, gate, busy) = (self.clock.clone(), Arc::downgrade(&self.gate), self.busy.clone());
        self.gate.doubts(Slow { mark, clock, gate, busy });
        calls.start(self.since());
        self.calls = Some(calls);
    }

    /// Everything in memory is gone.
    fn crash(&mut self) {
        self.calls = None;
        self.crashes.push(moment(now(&self.clock)));
        self.come_back();
    }

    /// Steno is there again after a while. The owner quits or mutes at once, or does nothing.
    fn come_back(&mut self) {
        let died = now(&self.clock);
        self.late.clear();
        self.inbox.clear();
        self.keys_down.clear();
        (self.dictates, self.held) = (false, None);
        ends(&mut self.diary.dictations, died);
        let gone = self.random.below(300);
        self.clock.fetch_add(gone * STEP_NS, Ordering::SeqCst);
        self.made = now(&self.clock);
        let act = match self.random.below(4) {
            0 if self.is_on => Some(Act::Quit),
            1 if self.is_on && !self.is_muted => Some(Act::Wish(Wish::Mute(true))),
            _ => None,
        };
        let restores = act.map(|act| (self.random.below(3), act));
        self.start(restores);
        self.do_what_was_done();
        // Whether it goes on is up to Steno. It may stop too early, but it never goes on after the end.
        let goes_on = self.recording.lock().unwrap().is_some();
        assert!(self.is_on || !goes_on, "it records again after the owner ended it");
        if self.is_on && !goes_on {
            self.diary.write(&Act::Wish(Wish::Stop), died);
        }
        self.is_on = goes_on;
        if goes_on {
            // An unmute that was only just clicked can get lost. A mute never does.
            let is_muted = self.gate.now().is_muted;
            assert!(is_muted || !self.is_muted, "a crash ended the mute");
            if is_muted && !self.is_muted {
                self.diary.write(&Act::Wish(Wish::Mute(true)), self.made);
            }
            self.is_muted = is_muted;
        }
    }

    /// Lets the next write of the mark take a while.
    fn slow_down(&mut self, is_vouch: bool, act: Option<Act>) {
        if self.random.below(3) == 0 {
            let next = Some((self.random.below(4), self.random.below(12), act));
            let mut busy = self.busy.lock().unwrap();
            (busy.next, busy.is_vouch) = (next, is_vouch);
        }
    }

    fn act(&mut self, act: Act) {
        let at = now(&self.clock);
        self.slow_down(false, None);
        tell_gate(&self.gate, &act);
        self.busy.lock().unwrap().next = None;
        self.did(act, at);
    }

    /// The owner did this, and everybody but the gate hears it later.
    fn did(&mut self, act: Act, at: u64) {
        self.diary.write(&act, at);
        match act {
            Act::Wish(wish) => {
                match wish {
                    Wish::Start(_) => (self.is_on, self.is_muted) = (true, false),
                    Wish::Stop => self.is_on = false,
                    Wish::Mute(is_muted) => self.is_muted = is_muted,
                    _ => {}
                }
                self.inbox.push_back(wish.into());
            }
            Act::Quit => {
                self.is_on = false;
                self.inbox.push_back(Input::Quit { loses: false });
            }
            Act::Press(press) => {
                self.dictates = press == Press::Begins || self.dictates && press == Press::Nothing;
                self.held = Some((at, press));
                self.keys_down.push_back(Key::Down(press));
            }
        }
    }

    fn begin(&mut self) {
        let app = self.has_app.then(|| ("com.microsoft.teams2".to_owned(), "Teams".to_owned()));
        self.act(Act::Wish(Wish::Start(app)));
    }

    /// Half of them are no dictation in the end.
    fn press(&mut self) -> Act {
        Act::Press(match self.random.below(4) {
            0 => Press::Nothing,
            1 => Press::Combined,
            _ => Press::Begins,
        })
    }

    /// The key comes up, or another one comes. The gate hears that at once, and Talk later.
    fn let_go(&mut self) {
        match self.held.take() {
            Some((_, Press::Combined)) => {
                self.gate.key_combined();
                self.keys_down.push_back(Key::Up);
            }
            Some(_) => self.gate.key_up(),
            None => {}
        }
    }

    /// Lets go at some moment. Another key only counts within a second, and a dictation has its own end.
    fn hold(&mut self) {
        let Some((at, press)) = self.held.filter(|(_, press)| *press != Press::Begins) else { return };
        let is_last = press == Press::Combined && now(&self.clock) >= at + 85 * STEP_NS;
        if is_last || self.random.below(30) == 0 {
            self.let_go();
        }
    }

    /// Lets go of the key, or presses it once more to end what goes on by itself.
    fn release(&mut self) {
        self.let_go();
        if self.random.below(3) == 0 {
            return self.act(Act::Press(Press::Ends));
        }
        ends(&mut self.diary.dictations, now(&self.clock));
        self.dictates = false;
        self.keys_down.push_back(Key::Up);
    }

    fn live(&mut self) {
        match self.random.below(1_400) {
            0..12 if !self.is_on => self.begin(),
            12..15 if self.is_on => {
                self.act(Act::Wish(Wish::Stop));
                match self.random.below(4) {
                    // Before anybody but the gate knows.
                    0 => self.crash(),
                    // Its last sound is still on its way.
                    1 => self.begin(),
                    _ => {}
                }
            }
            15..30 if self.is_on => {
                self.act(Act::Wish(Wish::Mute(!self.is_muted)));
                if self.random.below(8) == 0 {
                    self.crash();
                }
            }
            30..32 => self.crash(),
            50..52 => self.act(Act::Quit),
            // Talk is busy, and finds out later whether a dictation comes of it.
            32..40 if !self.dictates && self.held.is_none() => {
                let press = self.press();
                self.act(press);
            }
            32..50 if self.dictates => {
                self.release();
                // The next one at once, before Talk heard that this one is over.
                if self.random.below(2) == 0 {
                    self.let_go();
                    let press = self.press();
                    self.act(press);
                }
            }
            _ => {}
        }
    }

    /// Talk hears the next thing about its key.
    fn talk(&mut self) {
        let press = match self.keys_down.pop_front() {
            None => return,
            Some(Key::Up) => return self.gate.dictates(false),
            Some(Key::Down(press)) => press,
        };
        if press != Press::Nothing {
            self.gate.dictates(press != Press::Ends);
        }
        self.gate.key_is_known();
    }

    /// Both sides make sound until now.
    fn make_sound(&mut self) {
        while self.made < now(&self.clock) {
            let made = self.made;
            self.made += STEP_NS;
            let Some((call, began, ended)) = *self.recording.lock().unwrap() else { continue };
            if made < began || ended.is_some_and(|ended| ended <= made) {
                continue;
            }
            let (at, from) = (place(began, made), moment(made));
            let chunk = |side| Chunk { at, samples: (from..from + STEP).map(|at| mark(side, at)).collect() };
            let mut comes = |event, delay: u64| {
                let last = self.late.iter().map(|(at, _)| *at).max().unwrap_or(0);
                self.late.push_back(((made + delay * STEP_NS).max(last), Input::Sound { call, event }));
            };
            // The echo canceller holds the copy for the models for a while.
            let delay = self.random.below(40) * u64::from(self.random.below(30) == 0);
            comes(Side::Microphone(Heard::Audio(chunk(0))), delay);
            if self.has_app {
                comes(Side::App(Heard::Audio(chunk(1))), 0);
            }
            comes(Side::Voice(chunk(0)), delay);
            // What it still hears after its own Call belongs to nobody.
            let of = self.diary.call(began);
            for side in 0..if self.has_app { 2 } else { 1 } {
                let Some(call) = self.diary.allows(side, made, self.has_app).filter(|call| Some(*call) == of) else {
                    continue;
                };
                match self.heard[side].last_mut().filter(|(there, last)| *there == call && last.end == from) {
                    Some((_, last)) => last.end = from + STEP,
                    None => self.heard[side].push((call, from..from + STEP)),
                }
            }
        }
    }

    /// The next 10 milliseconds: both sides make sound, late sound comes out, and the Engine does something or not.
    fn step(&mut self) {
        self.clock.fetch_add(STEP_NS, Ordering::SeqCst);
        self.make_sound();
        let recording = *self.recording.lock().unwrap();
        self.waits = if self.is_on && recording.is_none() { self.waits + 1 } else { 0 };
        assert!(self.waits < 500, "the owner started a Call, and nothing records it");
        // The recording ends once all of its sound came out.
        if let Some((call, _, Some(_))) = recording
            && self.late.is_empty()
        {
            *self.recording.lock().unwrap() = None;
            self.inbox.push_back(Input::Stopped(call));
        }
        let now = now(&self.clock);
        while let Some((_, input)) = self.late.pop_front_if(|(at, _)| *at < now) {
            self.inbox.push_back(input);
        }
        if self.random.below(12) == 0 {
            self.talk();
        }
        let is_busy = self.random.below(100) < 60;
        for _ in 0..if is_busy { 0 } else { self.random.below(20) } {
            self.work();
        }
    }

    /// The Engine does the next thing in its inbox, or looks at the time. When it writes the mark, the owner may just do
    /// something as well.
    fn work(&mut self) {
        self.hold();
        let act = match self.random.below(4) {
            0 if self.is_on => Some(Act::Wish(Wish::Mute(!self.is_muted))),
            1 if self.is_on => Some(Act::Wish(Wish::Stop)),
            2 if !self.dictates && self.held.is_none() => Some(self.press()),
            _ => None,
        };
        let is_vouch = self.random.below(2) == 0;
        self.slow_down(is_vouch, act);
        self.work_alone();
        self.do_what_was_done();
        self.make_sound();
        self.leave();
    }

    /// Writes down what the owner did while Steno was busy.
    fn do_what_was_done(&mut self) {
        let done = {
            let mut busy = self.busy.lock().unwrap();
            (busy.next, busy.restores) = (None, None);
            busy.done.take()
        };
        if let Some((at, act, owner)) = done {
            owner.into_iter().for_each(|owner| owner.join().unwrap());
            self.did(act, at);
        }
    }

    /// Goes when the owner quit and everything is on the disk, and is back later.
    fn leave(&mut self) {
        if std::mem::take(&mut self.has_left) {
            self.calls.take().expect("it runs").quit();
            self.come_back();
        }
    }

    fn work_alone(&mut self) {
        let since = self.since();
        let calls = self.calls.as_mut().expect("it runs");
        let input = self.inbox.pop_front();
        let is_time = calls.wake_at().is_some_and(|wake_at| wake_at <= since);
        if let Some(input) = input.or(is_time.then_some(Input::Tick)) {
            calls.hear(input, since);
            self.has_left = calls.has_left(since);
        }
    }

    /// Everything that is left comes out, and the Call ends.
    fn finish(&mut self) {
        self.let_go();
        while !self.keys_down.is_empty() {
            self.talk();
        }
        self.act(Act::Wish(Wish::Stop));
        for _ in 0..300 {
            self.clock.fetch_add(STEP_NS, Ordering::SeqCst);
            self.make_sound();
            let recording = *self.recording.lock().unwrap();
            self.inbox.extend(self.late.drain(..).map(|(_, input)| input));
            if let Some((call, _, Some(_))) = recording {
                *self.recording.lock().unwrap() = None;
                self.inbox.push_back(Input::Stopped(call));
            }
            while !self.inbox.is_empty() {
                self.work_alone();
                self.leave();
            }
            self.work_alone();
            self.leave();
        }
        assert!(self.recording.lock().unwrap().is_none(), "the microphone is still on");
        assert!(self.calls.as_ref().unwrap().live.as_ref().is_none_or(|live| !live.is_recording()));
        self.calls = None;
    }

    /// Checks every sample, on the disk and at the models. Gives how many there are.
    fn check(&self) -> usize {
        let store = self.store();
        let (mut count, mut known) = (0, Vec::new());
        // The same for every sample of a step.
        let steps = moment(self.made) / STEP + 1;
        let allows = |side, step| self.diary.allows(side, step * STEP_NS, self.has_app);
        let allowed = [0, 1].map(|side| (0..steps).map(|step| allows(side, step)).collect::<Vec<_>>());
        for call in store.calls().unwrap() {
            let began = call.started_at.duration_since(UNIX_EPOCH).unwrap() - Duration::from_secs(1_780_000_000);
            // The clock of the wall has milliseconds, and every recording began at a step of 10 of them.
            let began = moment(began.as_nanos() as u64);
            let at = began / STEP * STEP_NS;
            // It can be over in the same moment, and then it is empty.
            let is_over = || self.diary.calls.iter().position(|call| call.end == at);
            let of = self.diary.call(at).or_else(is_over);
            let (number, before) = (of.expect("nobody started this Call"), count);
            for (side, source) in SIDES.into_iter().enumerate() {
                let is_allowed = |moment: u64| allowed[side][(moment / STEP) as usize] == of;
                let mut kept: Vec<Range<u64>> = Vec::new();
                let mut check = |place: u64, sample: f32, from: &str| {
                    let moment = began + place;
                    let what = || format!("Call {}, side {side}, {from}: {moment}", call.id.0);
                    assert!(is_mark(sample, side, moment), "{} holds sound from another moment: {sample}", what());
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
                for (_, range) in self.heard[side].iter().filter(|(there, _)| *there == number) {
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
            if count > before {
                assert!(!known.contains(&number), "two Calls, and the owner started one");
                known.push(number);
            }
        }
        for (number, range) in self.heard.iter().flatten() {
            let is_short = range.end - range.start <= 2 * HOLE;
            assert!(is_short || known.contains(number), "no Call has what was heard in {range:?}");
        }
        count
    }
}

fn play(seed: u64) -> usize {
    let mut world = World::new(seed);
    for _ in 0..4_000 {
        world.live();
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
                let seed = next.fetch_add(1, Ordering::SeqCst);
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
