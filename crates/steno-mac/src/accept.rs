//! When a key belongs to a suggestion, and when it goes to the app after all.
use crate::{Press, Shortcut, Shortcuts};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

/// How much of a suggestion a key takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Take {
    All,
    Word,
}

/// The keyboard, as far as a suggestion needs it. A test brings its own, because a real shortcut would take the key
/// away from whoever works at this Mac.
pub trait Keys {
    /// From now on Steno gets this key, and nobody else.
    fn turn_on(&self, shortcut: Shortcut);
    fn turn_off(&self, shortcut: Shortcut);
    /// Presses the key for the app in front.
    fn type_it(&self, shortcut: Shortcut);
}

impl Keys for Rc<Shortcuts> {
    fn turn_on(&self, shortcut: Shortcut) {
        // Another app can have it. The suggestion still shows then, and only can't be taken with that key.
        let _ = self.lend(shortcut);
    }

    fn turn_off(&self, shortcut: Shortcut) {
        Shortcuts::turn_off(self, shortcut);
    }

    fn type_it(&self, shortcut: Shortcut) {
        shortcut.type_it();
    }
}

/// A press sooner than this after a suggestion appeared was meant for the app, because nobody reacts that fast.
const TOO_SOON: Duration = Duration::from_millis(120);
/// After the app got a key back, it stays off for this long, or else Steno would catch the very key that it sends.
const PAUSE: Duration = Duration::from_millis(300);

/// Whoever shows a suggestion says so again before this is over. Otherwise something is wrong with them, and nobody may
/// lose their keys to that.
pub const LASTS: Duration = Duration::from_secs(2);

pub struct Accept {
    keys: Box<dyn Keys>,
    all: Shortcut,
    word: Shortcut,
    /// The text that shows, and since when.
    shown: Option<(String, Instant)>,
    /// When somebody last said that it shows.
    said: Instant,
    is_on: bool,
    /// The key that is down now after it took something.
    down: Option<Shortcut>,
    paused: Option<Instant>,
}

impl Accept {
    pub fn new(keys: Box<dyn Keys>, all: Shortcut, word: Shortcut) -> Self {
        Self { keys, all, word, shown: None, said: Instant::now(), is_on: false, down: None, paused: None }
    }

    pub fn show(&mut self, text: &str, now: Instant) {
        // The rest of a suggestion, or one that got longer, is still the one that somebody was looking at.
        let since = self.shown.take().filter(|(old, _)| old.ends_with(text) || text.starts_with(old.as_str()));
        self.shown = Some((text.into(), since.map_or(now, |(_, since)| since)));
        self.said = now;
        if !self.is_on && self.paused.is_none_or(|paused| now.saturating_duration_since(paused) >= PAUSE) {
            self.paused = None;
            self.is_on = true;
            self.keys.turn_on(self.all);
            self.keys.turn_on(self.word);
        }
    }

    pub fn hide(&mut self) {
        self.shown = None;
        // macOS repeats a key that is held, and those would reach the app. So the keys stay until it is up.
        if self.down.is_none() {
            self.turn_off();
        }
    }

    /// Gives the keys back when nobody said for a while that the suggestion still shows. Says whether that was so.
    pub fn expire(&mut self, now: Instant) -> bool {
        let is_over = self.shown.is_some() && now.saturating_duration_since(self.said) >= LASTS;
        if is_over {
            (self.shown, self.down) = (None, None);
            self.turn_off();
        }
        is_over
    }

    pub fn press(&mut self, shortcut: Shortcut, press: Press, now: Instant) -> Option<Take> {
        let take = match shortcut {
            shortcut if shortcut == self.all => Take::All,
            shortcut if shortcut == self.word => Take::Word,
            _ => return None,
        };
        if press == Press::Up {
            self.down = None;
            if self.shown.is_none() {
                self.turn_off();
            }
            return None;
        }
        if self.shown.as_ref().is_some_and(|(_, since)| now.saturating_duration_since(*since) >= TOO_SOON) {
            self.down = Some(shortcut);
            return Some(take);
        }
        self.give_back(shortcut, now);
        None
    }

    pub fn give_back(&mut self, shortcut: Shortcut, now: Instant) {
        self.down = None;
        self.turn_off();
        self.paused = Some(now);
        self.keys.type_it(shortcut);
    }

    fn turn_off(&mut self) {
        if std::mem::take(&mut self.is_on) {
            self.keys.turn_off(self.all);
            self.keys.turn_off(self.word);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashSet};

    /// A made-up macOS: which keys are taken, and which presses reached the app.
    #[derive(Default)]
    struct Mac {
        taken: HashSet<Shortcut>,
        reached: Vec<Shortcut>,
    }

    struct MadeUp(Rc<RefCell<Mac>>);

    impl Keys for MadeUp {
        fn turn_on(&self, shortcut: Shortcut) {
            assert!(self.0.borrow_mut().taken.insert(shortcut), "turned on twice");
        }
        fn turn_off(&self, shortcut: Shortcut) {
            assert!(self.0.borrow_mut().taken.remove(&shortcut), "turned off twice");
        }
        fn type_it(&self, shortcut: Shortcut) {
            let mut mac = self.0.borrow_mut();
            assert!(!mac.taken.contains(&shortcut), "Steno would catch its own key");
            mac.reached.push(shortcut);
        }
    }

    fn keys() -> (Shortcut, Shortcut) {
        ("Tab".parse().unwrap(), "alt+Tab".parse().unwrap())
    }

    fn accept() -> (Accept, Rc<RefCell<Mac>>) {
        let (mac, (all, word)) = (Rc::<RefCell<Mac>>::default(), keys());
        (Accept::new(Box::new(MadeUp(mac.clone())), all, word), mac)
    }

    #[test]
    fn the_keys_are_only_taken_while_a_suggestion_shows() {
        let ((all, word), (mut accept, mac), start) = (keys(), accept(), Instant::now());
        let after = |time| start + Duration::from_millis(time);
        assert!(mac.borrow().taken.is_empty());
        accept.show("een twee", after(0));
        assert_eq!(mac.borrow().taken.len(), 2);
        assert_eq!(accept.press(word, Press::Down, after(400)), Some(Take::Word));
        assert_eq!(accept.press(word, Press::Up, after(450)), None);
        // The rest was there all along, so it can be taken at once.
        accept.show(" twee", after(460));
        assert_eq!(accept.press(all, Press::Down, after(470)), Some(Take::All));
        accept.hide();
        assert_eq!(mac.borrow().taken.len(), 2, "a held key would repeat in the app");
        accept.press(all, Press::Up, after(520));
        assert!(mac.borrow().taken.is_empty() && mac.borrow().reached.is_empty());
    }

    #[test]
    fn a_press_that_was_not_for_steno_reaches_the_app() {
        let ((all, _), (mut accept, mac), start) = (keys(), accept(), Instant::now());
        let after = |time| start + Duration::from_millis(time);
        // It appeared just before the press.
        accept.show("een", after(0));
        assert_eq!(accept.press(all, Press::Down, after(50)), None);
        assert_eq!(mac.borrow().reached, [all]);
        // The key that Steno sends may not be caught again.
        accept.show("een", after(60));
        assert!(mac.borrow().taken.is_empty());
        accept.show("een", after(400));
        assert_eq!(mac.borrow().taken.len(), 2);
        // Another suggestion took its place a moment ago.
        accept.show("iets anders", after(1_000));
        assert_eq!(accept.press(all, Press::Down, after(1_050)), None);
        // It was gone already, and the press was on its way.
        accept.hide();
        assert_eq!(accept.press(all, Press::Down, after(2_000)), None);
        assert_eq!(mac.borrow().reached, [all; 3]);
    }

    #[test]
    fn a_suggestion_that_nobody_cares_for_any_more_gives_the_keys_back() {
        let ((_, word), (mut accept, mac), start) = (keys(), accept(), Instant::now());
        let after = |time| start + Duration::from_millis(time);
        accept.show("een twee", after(0));
        accept.show("een twee", after(1_500));
        assert!(!accept.expire(after(2_100)));
        assert_eq!(accept.press(word, Press::Down, after(2_200)), Some(Take::Word));
        // Whoever took the press says nothing more, and the key is still down.
        assert!(accept.expire(after(3_600)));
        assert!(mac.borrow().taken.is_empty());
        accept.press(word, Press::Up, after(3_700));
        assert_eq!(accept.press(word, Press::Down, after(3_800)), None);
        assert_eq!(mac.borrow().reached, [word]);
    }

    /// Numbers that look random and are the same in every run.
    struct Dice(u64);

    impl Dice {
        fn below(&mut self, end: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % end
        }
    }

    /// Suggestions come and go, somebody presses Tab at any moment, and macOS brings a press to Steno a little later.
    /// Every press has to end in exactly one place, and only one that saw its suggestion may take it.
    #[test]
    fn no_press_gets_lost_or_counts_twice() {
        let ((all, word), start) = (keys(), Instant::now());
        let (mut taken, mut passed, mut given) = (0, 0, 0);
        for seed in 0..1_000 {
            let ((mut accept, mac), mut dice) = (accept(), Dice(seed));
            // What is on its way to Steno: when it arrives, the key, whether it is a press, and what showed then.
            let mut coming: Vec<(u64, Shortcut, Press, Option<String>)> = Vec::new();
            let (mut shown, mut count, mut is_up_at) = (None::<(String, u64)>, 0, 0);
            for time in 0..3_000u64 {
                let now = start + Duration::from_millis(time);
                while let Some(index) = coming.iter().position(|(arrives, ..)| *arrives <= time) {
                    let (_, key, press, saw) = coming.remove(index);
                    let reached = mac.borrow().reached.len();
                    let take = accept.press(key, press, now);
                    let came_back = mac.borrow().reached.len() - reached;
                    if press == Press::Down {
                        // One place: Steno takes it, or the app gets it back.
                        assert_eq!(usize::from(take.is_some()) + came_back, 1);
                        given += came_back;
                        if take.is_some() {
                            taken += 1;
                            let saw = saw.expect("nothing showed at the press");
                            let shows = &shown.as_ref().expect("nothing shows any more").0;
                            assert!(saw.ends_with(shows.as_str()) || shows.starts_with(&saw), "another suggestion");
                            // Half of the writes fail, because the field changed. Then the app gets its key.
                            if dice.below(2) == 0 {
                                accept.give_back(key, now);
                            }
                        }
                    }
                }
                match dice.below(1_200) {
                    0 | 1 => {
                        count += 1;
                        let text = format!("voorstel {seed}.{count}");
                        accept.show(&text, now);
                        shown = Some((text, time));
                    }
                    2 => {
                        accept.hide();
                        shown = None;
                    }
                    // The next read of the same field.
                    3..=40 => {
                        if let Some((text, _)) = &shown {
                            accept.show(text, now);
                        }
                    }
                    41..=46 if time > is_up_at => {
                        let key = if dice.below(3) == 0 { word } else { all };
                        is_up_at = time + 30 + dice.below(120);
                        if mac.borrow().taken.contains(&key) {
                            let late = dice.below(40);
                            let saw = shown.as_ref().map(|(text, _)| text.clone());
                            coming.push((time + late, key, Press::Down, saw));
                            coming.push((is_up_at + late, key, Press::Up, None));
                        } else {
                            passed += 1;
                        }
                    }
                    _ => {}
                }
            }
        }
        println!("{taken} taken, {passed} went straight to the app, {given} came back to it");
        assert!(taken > 500 && passed > 500 && given > 500);
    }
}
