//! What the owner lets a Call hear, from moment to moment.
//!
//! The clicks and the key to talk write in here themselves, at once and with the time of the recording's own clock. The
//! Engine of Calls can be busy with the disk just then. But it looks in here before it lets sound through, and sound only
//! comes after it was made. So nothing slips by between a click and the moment when the Engine gets to it.
use super::Wish;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};
use steno_mac::HoldKey;
use steno_store::{CallId, Sure};

type Clock = Box<dyn Fn() -> u64 + Send + Sync>;

/// Where it is written that the store knows what the owner wants. This is [`Sure`], and a slower one in tests.
pub trait Mark: Send + Sync {
    fn vouch(&self, call: CallId, is_still: &dyn Fn() -> bool) -> steno_store::Result<()>;
    fn doubt(&self) -> steno_store::Result<()>;
}

impl Mark for Sure {
    fn vouch(&self, call: CallId, is_still: &dyn Fn() -> bool) -> steno_store::Result<()> {
        self.vouch(call, is_still)
    }

    fn doubt(&self) -> steno_store::Result<()> {
        self.doubt()
    }
}

pub struct Gate {
    clock: Clock,
    /// How many changes may have a time already, and aren't in the list yet.
    coming: AtomicUsize,
    /// Never held while the disk works, because a click can't wait for that.
    inside: Mutex<Inside>,
}

#[derive(Default)]
struct Inside {
    /// How it was before the first change.
    first: Allowed,
    /// When something changed, and how it was from then on. In order.
    changes: Vec<(u64, Change)>,
    /// Every press of the key to talk that can still mean something else, or whose release nobody heard yet.
    keys: VecDeque<Key>,
    mark: Option<Arc<dyn Mark>>,
}

/// A press of the key to talk.
struct Key {
    at: u64,
    /// Talk said whether a dictation comes of it.
    is_known: bool,
    fate: Fate,
    /// Where its dictation begins in the list.
    began: Option<u64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Fate {
    /// It is still down, and another key can come.
    Open,
    Alone,
    /// It was for another key, such as 🌐 with an arrow.
    Combined,
}

impl Key {
    /// Nobody waits for another key longer than one can come, so no voice waits for good.
    fn is_clear(&self, now: u64) -> bool {
        self.is_known && (self.fate != Fate::Open || now >= self.at + OPEN)
    }
}

/// What may be heard at some moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allowed {
    /// The owner started a Call, and didn't end it.
    pub is_on: bool,
    pub is_muted: bool,
    pub dictates: bool,
}

#[derive(Clone, Copy)]
enum Change {
    /// A new Call begins unmuted. One that goes on after a crash keeps its mute.
    Begins {
        is_muted: bool,
    },
    Ends,
    Mutes(bool),
    Dictates(bool),
}

impl Allowed {
    fn after(self, change: Change) -> Self {
        match change {
            Change::Begins { is_muted } => Self { is_on: true, is_muted, ..self },
            Change::Ends => Self { is_on: false, ..self },
            Change::Mutes(is_muted) => Self { is_muted, ..self },
            Change::Dictates(dictates) => Self { dictates, ..self },
        }
    }
}

/// What was allowed since some moment.
pub struct View {
    pub first: Allowed,
    /// When it changed, and to what.
    pub changes: Vec<(u64, Allowed)>,
    /// From here on, nobody knows yet whether the owner dictates.
    pub unknown_from: Option<u64>,
}

impl Default for Gate {
    fn default() -> Self {
        Self::new(steno_mac::call::now)
    }
}

impl Gate {
    pub fn new(clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        Self { clock: Box::new(clock), coming: AtomicUsize::new(0), inside: Mutex::default() }
    }

    fn inside(&self) -> MutexGuard<'_, Inside> {
        self.inside.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes something now. It counts from before any wait. Whoever looks later sees every earlier change all the same,
    /// because this says that it comes before it has a time, and [`since`](Self::since) waits for it.
    fn change(&self, change: impl FnOnce(&mut Inside, u64)) {
        self.coming.fetch_add(1, Ordering::SeqCst);
        let now = (self.clock)();
        change(&mut self.inside(), now);
        self.coming.fetch_sub(1, Ordering::SeqCst);
    }

    /// Hears what the owner wants of the Call, right where they click.
    pub fn hear(&self, wish: &Wish) {
        match wish {
            Wish::Start(_) => self.begin(false),
            Wish::Stop => self.end(),
            Wish::Mute(is_muted) => {
                self.change(|inside, now| inside.add(now, Change::Mutes(*is_muted)));
                if *is_muted {
                    // A crash before this is stored may not end the mute.
                    self.doubt_for_now();
                }
            }
            _ => {}
        }
    }

    /// One Call is on at a time, so this does nothing during another.
    pub fn begin(&self, is_muted: bool) {
        self.change(|inside, now| {
            if !inside.now().is_on {
                let old = inside.changes.partition_point(|(at, _)| at.saturating_add(LATEST) <= now);
                let old = inside.changes.drain(..old).fold(inside.first, |state, (_, change)| state.after(change));
                inside.first = old;
                inside.add(now, Change::Begins { is_muted });
            }
        });
    }

    /// The same for a Call that a crash cut off. Says whether it began. It doesn't when the owner did anything with a Call
    /// since this start, because that is newer than all that the store knows of this one.
    pub fn go_on(&self, is_muted: bool) -> bool {
        let mut goes_on = false;
        self.change(|inside, now| {
            goes_on = inside.changes.iter().all(|(_, change)| matches!(change, Change::Dictates(_)));
            if goes_on {
                inside.add(now, Change::Begins { is_muted });
            }
        });
        goes_on
    }

    pub fn end(&self) {
        self.change(|inside, now| inside.add(now, Change::Ends));
        self.doubt_for_now();
    }

    /// The key to talk went down. The voice of the owner has to wait until Talk [knows](Self::key_is_known) what comes of
    /// it, and until no other key can come any more. It can go down again before Talk got to the last time, so each of
    /// them waits for its own answers.
    pub fn key_down(&self) {
        self.change(|inside, now| {
            inside.keys.push_back(Key { at: now, is_known: false, fate: Fate::Open, began: None });
        });
    }

    /// It came up, and it was for Steno.
    pub fn key_up(&self) {
        self.inside().settle(Fate::Alone);
    }

    /// Another key came, so this press never was a dictation. Its voice belongs to the Call, whatever Talk made of it.
    pub fn key_combined(&self) {
        self.inside().settle(Fate::Combined);
    }

    /// Talk heard the key, for the first time that it doesn't know yet. When it records because of that, it said so before
    /// this.
    pub fn key_is_known(&self) {
        let mut inside = self.inside();
        inside.unknown().into_iter().for_each(|key| key.is_known = true);
        inside.forget_keys();
    }

    /// Talk records from now on, or since the key went down, or it stopped that.
    pub fn dictates(&self, dictates: bool) {
        self.change(|inside, now| {
            if !dictates && !inside.now().dictates {
                // The press was for another key. As an end, this would cut off what the next one dictates before it.
                return;
            }
            // The key can have gone down before Talk heard that the last dictation is over.
            let is_dictation = |(_, change): &&(u64, Change)| matches!(change, Change::Dictates(_));
            let last = inside.changes.iter().rfind(is_dictation).map_or(0, |(at, _)| *at);
            let mut since = now.max(last);
            if let Some(key) = inside.unknown().filter(|_| dictates) {
                if key.fate == Fate::Combined {
                    return;
                }
                since = key.at.max(last);
                key.began = Some(since);
            }
            inside.add(since, Change::Dictates(dictates));
        });
    }

    pub fn now(&self) -> Allowed {
        self.inside().now()
    }

    /// Sound that came before this call is safe to judge by it: whatever isn't in here yet happens later.
    pub fn since(&self, moment: u64) -> View {
        while self.coming.load(Ordering::SeqCst) > 0 {
            thread::yield_now();
        }
        let inside = self.inside();
        // Without a key nothing depends on the time.
        let now = if inside.keys.is_empty() { 0 } else { (self.clock)() };
        View {
            unknown_from: inside.keys.iter().find(|key| !key.is_clear(now)).map(|key| key.at),
            ..inside.since(moment)
        }
    }

    /// Where it is written that the store knows what the owner wants.
    pub fn doubts(&self, mark: impl Mark + 'static) {
        self.inside().mark = Some(Arc::new(mark));
    }

    fn mark(&self) -> Option<Arc<dyn Mark>> {
        self.inside().mark.clone()
    }

    /// Says that the store knows what the owner wants of this Call, which records since `began`. Not when they changed it
    /// again meanwhile. Every change is in the list before it [doubts](Self::doubt), so one of both always notices.
    pub fn vouch(&self, call: CallId, began: u64, is_muted: bool) -> steno_store::Result<()> {
        let is_known = || {
            let inside = self.inside();
            let View { first, changes, .. } = inside.since(began);
            first.is_on && changes.iter().all(|(_, then)| then.is_on) && inside.now().is_muted == is_muted
        };
        self.mark().filter(|_| is_known()).map_or(Ok(()), |mark| mark.vouch(call, &is_known))
    }

    /// From now on, a crash leaves the microphone off.
    pub fn doubt(&self) -> steno_store::Result<()> {
        self.mark().map_or(Ok(()), |mark| mark.doubt())
    }

    /// When even this fails, the Engine tries it again until the change is stored.
    fn doubt_for_now(&self) {
        let _ = self.doubt();
    }

    pub fn time(&self) -> u64 {
        (self.clock)()
    }
}

/// Sound of an earlier Call doesn't come later than this, in nanoseconds: a minute.
const LATEST: u64 = 60_000_000_000;

/// For how long another key can still change what a press meant, in nanoseconds. Steno needs a moment to notice one that
/// came at the very end.
const OPEN: u64 = HoldKey::RIGHT_AFTER.as_nanos() as u64 + 100_000_000;

impl Inside {
    /// The first press that Talk hasn't got to yet.
    fn unknown(&mut self) -> Option<&mut Key> {
        self.keys.iter_mut().find(|key| !key.is_known)
    }

    /// The press that is down now is over.
    fn settle(&mut self, fate: Fate) {
        if let Some(key) = self.keys.iter_mut().rfind(|key| key.fate == Fate::Open) {
            key.fate = fate;
            if let Some(began) = key.began.filter(|_| fate == Fate::Combined) {
                let is_its = |(at, change): &(u64, Change)| *at == began && matches!(change, Change::Dictates(true));
                self.changes.iter().rposition(is_its).map(|place| self.changes.remove(place));
            }
        }
        self.forget_keys();
    }

    fn forget_keys(&mut self) {
        self.keys.retain(|key| !key.is_known || key.fate == Fate::Open);
    }

    fn now(&self) -> Allowed {
        self.changes.iter().fold(self.first, |state, (_, change)| state.after(*change))
    }

    fn since(&self, moment: u64) -> View {
        let mut state = self.first;
        let (mut first, mut changes) = (state, Vec::new());
        for (at, change) in &self.changes {
            state = state.after(*change);
            if *at <= moment {
                first = state;
            } else {
                changes.push((*at, state));
            }
        }
        View { first, changes, unknown_from: None }
    }

    /// Changes don't always come in order: a dictation begins when its key went down, and a click can wait for this list.
    fn add(&mut self, at: u64, change: Change) {
        let place = self.changes.partition_point(|(there, _)| *there <= at);
        self.changes.insert(place, (at, change));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    #[test]
    fn a_dictation_begins_when_its_key_went_down() {
        let time = Arc::new(AtomicU64::new(0));
        let clock = time.clone();
        let gate = Gate::new(move || clock.load(Ordering::Relaxed));
        let at = |now: u64, act: &dyn Fn(&Gate)| {
            time.store(now, Ordering::Relaxed);
            act(&gate);
        };
        at(10, &|gate| gate.begin(false));
        at(20, &Gate::key_down);
        assert_eq!(gate.since(15).unknown_from, Some(20));
        at(25, &|gate| gate.hear(&Wish::Mute(true)));
        at(30, &|gate| gate.dictates(true));
        at(31, &Gate::key_is_known);
        assert_eq!(gate.since(15).unknown_from, Some(20), "another key can still come");
        at(38, &Gate::key_up);
        at(40, &|gate| gate.dictates(false));
        // This key ends something else.
        at(50, &Gate::key_down);
        at(52, &Gate::key_up);
        at(55, &Gate::key_is_known);
        at(60, &Gate::end);
        at(70, &|gate| gate.begin(false));
        let View { first, changes, unknown_from } = gate.since(15);
        let seen: Vec<_> = changes.iter().map(|(at, now)| (*at, now.is_on, now.is_muted, now.dictates)).collect();
        assert_eq!((first.is_on, first.is_muted, unknown_from), (true, false, None));
        assert_eq!(
            seen,
            [
                (20, true, false, true),
                (25, true, true, true),
                (40, true, true, false),
                (60, false, true, false),
                (70, true, false, false)
            ]
        );
    }

    /// A mark on a slow disk: something happens while it is written.
    struct Slow<F>(Arc<std::sync::Mutex<Option<CallId>>>, F);

    impl<F: Fn() + Send + Sync> Mark for Slow<F> {
        fn vouch(&self, call: CallId, is_still: &dyn Fn() -> bool) -> steno_store::Result<()> {
            (self.1)();
            if is_still() {
                *self.0.lock().unwrap() = Some(call);
            }
            Ok(())
        }

        fn doubt(&self) -> steno_store::Result<()> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    #[test]
    fn a_click_counts_from_its_own_moment_while_the_disk_is_busy() {
        for click in [Wish::Mute(true), Wish::Stop] {
            let (time, mark) = (Arc::new(AtomicU64::new(10)), Arc::default());
            let clock = time.clone();
            let gate = Arc::new(Gate::new(move || clock.load(Ordering::SeqCst)));
            gate.begin(false);
            time.store(20, Ordering::SeqCst);
            let (clicks, (clicked, is_done)) = (Arc::downgrade(&gate), std::sync::mpsc::channel());
            let (clicked, for_disk) = (std::sync::Mutex::new(clicked), time.clone());
            let is_done = std::sync::Mutex::new(is_done);
            let while_busy = move || {
                let (gate, click, clicked) =
                    (clicks.upgrade().unwrap(), click.clone(), clicked.lock().unwrap().clone());
                std::thread::spawn(move || {
                    gate.hear(&click);
                    let _ = clicked.send(());
                });
                let _ = is_done.lock().unwrap().recv_timeout(std::time::Duration::from_millis(300));
                for_disk.store(90, Ordering::SeqCst);
            };
            gate.doubts(Slow(Arc::clone(&mark), while_busy));
            gate.vouch(CallId(1), 10, false).unwrap();
            while gate.since(10).changes.is_empty() {
                std::thread::yield_now();
            }
            assert_eq!(gate.since(10).changes[0].0, 20, "it counts from when the disk was done");
            assert_eq!(*mark.lock().unwrap(), None, "the mark came back after the click");
        }
    }

    #[test]
    fn a_call_goes_on_only_when_the_owner_did_nothing_since() {
        type Act = fn(&Gate);
        let acts: [(Act, bool); 5] = [
            (|_| {}, true),
            (|gate| gate.dictates(true), true),
            (Gate::end, false),
            (|gate| gate.hear(&Wish::Mute(true)), false),
            (|gate| gate.begin(false), false),
        ];
        for (index, (act, goes_on)) in acts.into_iter().enumerate() {
            let gate = Gate::new(|| 10);
            act(&gate);
            let before = gate.now();
            assert_eq!(gate.go_on(true), goes_on, "{index}");
            let expected = if goes_on { Allowed { is_on: true, is_muted: true, ..before } } else { before };
            assert_eq!(gate.now(), expected, "{index}");
        }
    }

    #[test]
    fn nobody_looks_past_a_click_that_is_on_its_way() {
        let (time, reads) = (Arc::new(AtomicU64::new(10)), Arc::new(std::sync::Barrier::new(2)));
        let (clock, is_read) = (time.clone(), reads.clone());
        let gate = Arc::new(Gate::new(move || {
            let now = clock.load(Ordering::SeqCst);
            if now == 20 {
                // The click has its time, and then its thread has to wait.
                is_read.wait();
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            now
        }));
        gate.begin(false);
        time.store(20, Ordering::SeqCst);
        let clicks = gate.clone();
        let click = std::thread::spawn(move || clicks.end());
        reads.wait();
        assert_eq!(gate.since(10).changes.len(), 1);
        click.join().unwrap();
    }

    /// What happens to a gate, and when.
    type Acts<'a> = &'a [(u64, Act<'a>)];
    type Act<'a> = &'a dyn Fn(&Gate);

    /// Whether the owner dictated at a moment, and from when on nobody knows, as somebody sees it who looks at the end.
    fn after(acts: Acts, ends: u64) -> (impl Fn(u64) -> bool, Option<u64>) {
        let time = Arc::new(AtomicU64::new(0));
        let clock = time.clone();
        let gate = Gate::new(move || clock.load(Ordering::Relaxed));
        gate.begin(false);
        for (now, act) in acts {
            time.store(*now, Ordering::Relaxed);
            act(&gate);
        }
        time.store(ends, Ordering::Relaxed);
        let unknown_from = gate.since(0).unknown_from;
        (move |moment| gate.since(moment).first.dictates, unknown_from)
    }

    #[test]
    fn a_press_for_another_key_takes_no_voice_from_the_call() {
        let starts: Act = &|gate| gate.dictates(true);
        let stops: Act = &|gate| gate.dictates(false);
        // Talk heard of the press before the other key came, or after that, or when both were over.
        let orders: [Acts; 3] = [
            &[(20, &Gate::key_down), (22, starts), (23, &Gate::key_is_known), (30, &Gate::key_combined), (35, stops)],
            &[(20, &Gate::key_down), (22, starts), (25, &Gate::key_combined), (26, &Gate::key_is_known), (35, stops)],
            &[(20, &Gate::key_down), (25, &Gate::key_combined), (30, starts), (31, &Gate::key_is_known), (35, stops)],
        ];
        for (order, acts) in orders.into_iter().enumerate() {
            let combined = acts.iter().position(|(now, _)| [25, 30].contains(now)).unwrap();
            assert_eq!(after(&acts[..combined], 24).1, Some(20), "{order}: its voice waits");
            let (dictates, unknown_from) = after(acts, 40);
            assert_eq!(unknown_from, None, "{order}");
            assert!((0..45).all(|moment| !dictates(moment)), "{order}");
        }
        // A dictation right after it is private from its own press on, though Talk gets to all of it later.
        let next: Acts = &[
            (20, &Gate::key_down),
            (22, starts),
            (23, &Gate::key_is_known),
            (25, &Gate::key_combined),
            (30, &Gate::key_down),
            (35, stops),
            (40, starts),
            (41, &Gate::key_is_known),
            (50, &Gate::key_up),
            (51, stops),
        ];
        let (dictates, _) = after(next, 60);
        assert!(!dictates(29) && (30..51).all(&dictates) && !dictates(51));
        // During hands-free it changes nothing about the dictation.
        let hands_free: Acts = &[
            (20, &Gate::key_down),
            (22, starts),
            (23, &Gate::key_is_known),
            (25, &Gate::key_up),
            (50, &Gate::key_down),
            (51, &Gate::key_is_known),
            (55, &Gate::key_combined),
            (80, stops),
        ];
        let (dictates, unknown_from) = after(hands_free, 90);
        assert!(unknown_from.is_none() && (20..80).all(&dictates) && !dictates(19) && !dictates(80));
    }

    #[test]
    fn no_voice_waits_for_good() {
        let press: Acts = &[(20, &Gate::key_down), (22, &|gate| gate.dictates(true)), (23, &Gate::key_is_known)];
        assert_eq!(after(press, 20 + OPEN - 1).1, Some(20));
        let (dictates, unknown_from) = after(press, 20 + OPEN);
        assert!(
            unknown_from.is_none() && dictates(20) && !dictates(19),
            "the key is still down, and it is a dictation"
        );
        // Quitting, or a Call that ends and one that begins, leave the same wait.
        let ends: Acts =
            &[(20, &Gate::key_down), (21, &Gate::key_is_known), (30, &Gate::end), (40, &|gate| gate.begin(false))];
        assert_eq!((after(ends, 50).1, after(ends, 20 + OPEN).1), (Some(20), None));
    }

    #[test]
    fn a_second_press_waits_until_its_own_dictation_is_known() {
        let time = Arc::new(AtomicU64::new(0));
        let clock = time.clone();
        let gate = Gate::new(move || clock.load(Ordering::Relaxed));
        let at = |now: u64, act: &dyn Fn(&Gate)| {
            time.store(now, Ordering::Relaxed);
            act(&gate);
        };
        let dictates = |moment| gate.since(moment).first.dictates;
        at(0, &|gate| gate.begin(false));
        at(10, &Gate::key_down);
        at(11, &|gate| gate.dictates(true));
        at(12, &Gate::key_is_known);
        // Up at 20 and down again at 25, and Talk gets to neither before 30.
        at(20, &Gate::key_up);
        at(25, &Gate::key_down);
        at(30, &|gate| gate.dictates(false));
        assert_eq!(gate.since(5).unknown_from, Some(25));
        // And up and down once more.
        at(32, &Gate::key_up);
        at(33, &Gate::key_down);
        at(35, &|gate| gate.dictates(true));
        at(35, &Gate::key_is_known);
        assert_eq!(gate.since(5).unknown_from, Some(33));
        assert!([10, 25, 29, 30, 31, 34, 40].into_iter().all(dictates));
        at(44, &Gate::key_up);
        at(45, &|gate| gate.dictates(false));
        // This one was nothing.
        at(50, &Gate::key_is_known);
        assert_eq!(gate.since(5).unknown_from, None);
        assert!(!dictates(45) && !dictates(60));
    }
}
