//! What the owner lets a Call hear, from moment to moment.
//!
//! The clicks and the key to talk write in here themselves, at once and with the time of the recording's own clock. The
//! Engine of Calls can be busy with the disk just then. But it looks in here before it lets sound through, and sound only
//! comes after it was made. So nothing slips by between a click and the moment when the Engine gets to it.
use super::Wish;
use std::sync::{Mutex, MutexGuard, PoisonError};
use steno_store::{CallId, Sure};

type Clock = Box<dyn Fn() -> u64 + Send + Sync>;

pub struct Gate {
    clock: Clock,
    inside: Mutex<Inside>,
}

#[derive(Default)]
struct Inside {
    /// How it was before the first change.
    first: Allowed,
    /// When something changed, and how it was from then on. In order.
    changes: Vec<(u64, Change)>,
    /// The key to talk went down, and Talk hasn't said yet whether a dictation comes of it.
    key: Option<u64>,
    sure: Option<Sure>,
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
        Self { clock: Box::new(clock), inside: Mutex::default() }
    }

    fn inside(&self) -> MutexGuard<'_, Inside> {
        self.inside.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes something now. The clock is read inside, so that everybody who looks later sees every earlier change.
    fn change(&self, change: impl FnOnce(&mut Inside, u64)) {
        let mut inside = self.inside();
        let now = (self.clock)();
        change(&mut inside, now);
    }

    /// Hears what the owner wants of the Call, right where they click.
    pub fn hear(&self, wish: &Wish) {
        match wish {
            Wish::Start(_) => self.begin(false),
            Wish::Stop => self.end(),
            Wish::Mute(is_muted) => self.change(|inside, now| {
                // A crash before this is stored may not end the mute.
                inside.doubt_if(*is_muted);
                inside.add(now, Change::Mutes(*is_muted));
            }),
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

    /// The same for a Call that a crash cut off.
    pub fn go_on(&self, is_muted: bool) {
        self.begin(is_muted);
        if is_muted && !self.now().is_muted {
            self.hear(&Wish::Mute(true));
        }
    }

    pub fn end(&self) {
        self.change(|inside, now| {
            inside.doubt_if(true);
            inside.add(now, Change::Ends);
        });
    }

    /// The key to talk went down. Until [`key_is_known`](Self::key_is_known), the voice of the owner has to wait.
    pub fn key_down(&self) {
        self.change(|inside, now| {
            if !inside.now().dictates {
                inside.key.get_or_insert(now);
            }
        });
    }

    /// Talk heard the key. When it records because of that, it said so before this.
    pub fn key_is_known(&self) {
        self.inside().key = None;
    }

    /// Talk records from now on, or since the key went down, or it stopped that.
    pub fn dictates(&self, dictates: bool) {
        self.change(|inside, now| {
            let since = inside.key.take().filter(|_| dictates).unwrap_or(now);
            inside.add(since, Change::Dictates(dictates));
        });
    }

    pub fn now(&self) -> Allowed {
        self.inside().now()
    }

    pub fn since(&self, moment: u64) -> View {
        self.inside().since(moment)
    }

    /// Where it is written that the store knows what the owner wants.
    pub fn doubts(&self, sure: Sure) {
        self.inside().sure = Some(sure);
    }

    /// Says that the store knows what the owner wants of this Call, which records since `began`. Not when they changed it
    /// again meanwhile.
    pub fn vouch(&self, call: CallId, began: u64, is_muted: bool) -> steno_store::Result<()> {
        let inside = self.inside();
        let View { first, changes, .. } = inside.since(began);
        let goes_on = first.is_on && changes.iter().all(|(_, then)| then.is_on);
        let is_known = goes_on && inside.now().is_muted == is_muted;
        inside.sure.as_ref().filter(|_| is_known).map_or(Ok(()), |sure| sure.vouch(call))
    }

    pub fn time(&self) -> u64 {
        (self.clock)()
    }
}

/// Sound of an earlier Call doesn't come later than this, in nanoseconds: a minute.
const LATEST: u64 = 60_000_000_000;

impl Inside {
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
        View { first, changes, unknown_from: self.key }
    }

    /// Only the start of a dictation can be earlier than the last change.
    fn add(&mut self, at: u64, change: Change) {
        let place = self.changes.partition_point(|(there, _)| *there <= at);
        self.changes.insert(place, (at, change));
    }

    fn doubt_if(&self, is_so: bool) {
        // When even this fails, the Engine tries it again until the change is stored.
        let _ = self.sure.as_ref().filter(|_| is_so).map(Sure::doubt);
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
        at(40, &|gate| gate.dictates(false));
        // This key ends something else.
        at(50, &Gate::key_down);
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
}
