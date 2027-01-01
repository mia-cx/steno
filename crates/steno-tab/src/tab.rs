//! Follows one text field and decides what to suggest.

use std::collections::HashSet;
use std::time::Duration;

use steno_core::word_lists::WordLists;
use unicode_segmentation::UnicodeSegmentation;

use crate::Time;
use crate::clean::half_word;
use crate::field::{Field, Place};
use crate::history::{By, Change, Ending, History, How, Learned, Passage, passage};
use crate::text::end_of_word;
use crate::words::WordModel;

/// How long to wait before a question goes to the model. A next key within that time replaces the question.
pub const PAUSE: Duration = Duration::from_millis(45);

/// The fewest letters worth a question.
const LEAST_LETTERS: usize = 3;
/// With this many words of a suggestion left, the next one is asked for.
const FEW_WORDS_LEFT: usize = 2;
/// Deleting a suggestion within this many seconds counts as refusing it.
const UNDO_TIME: Time = 5.0;
/// Reading a field fails now and then. After this many times in a row, the field is really gone.
const FAILED_READS: u32 = 3;
/// An app shows a key or a suggestion within this many seconds. After that, what it shows is right.
const SLOWEST_APP: Time = 1.0;
/// Without keys, more letters than somebody can type since the last read are a paste, or come from the app.
const LETTERS_PER_SECOND: f64 = 20.0;
/// Reads don't come at even times, so this many letters are always fine.
const SPARE_LETTERS: f64 = 2.0;

/// The field that has the cursor, as the app read it.
#[derive(Debug, Clone, PartialEq)]
pub struct Focus {
    /// Tells this field from every other one.
    pub id: String,
    pub place: Place,
    pub field: Field,
    /// Whether the text holds letters that are still being put together, as for Japanese or an accent. Nothing counts
    /// until they are done.
    pub composing: bool,
}

/// What a key does to the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Text(String),
    Backspace,
    /// Deletes forward.
    Delete,
    /// Return without Shift or Option, which sends a message in many fields. With one of those, it is `Text("\n")`.
    /// Read the field right before giving this key: what no read has shown stays out of the history.
    Return,
    /// Anything that can change the text or move the cursor in another way: shortcuts, arrows, the mouse. Steno's own
    /// shortcuts and screenshots don't count.
    Other,
}

/// A question for the model. It stands until [`Tab::wants`] says no.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: u64,
    pub before: String,
    pub after: String,
    /// The start of a word right before the cursor. [`clean`](crate::clean) needs the dictionary's words that begin
    /// with it.
    pub half_word: Option<String>,
}

/// What the app has to do now, besides showing [`Tab::suggestion`].
#[derive(Debug, Default, PartialEq)]
pub struct Step {
    pub ask: Option<Question>,
    /// To store and learn from. A read has shown all of it in the field.
    pub learned: Vec<Learned>,
}

/// Text that was taken from a suggestion.
#[derive(Debug, PartialEq)]
pub struct Taken {
    /// Insert this in the field, and don't give it to [`Tab::key`].
    pub text: String,
    pub ask: Option<Question>,
}

/// Follows the field that has the cursor.
#[derive(Debug, Default)]
pub struct Tab {
    /// What finishes the owner's own words, before the model is asked.
    pub words: WordModel,
    /// The owner's own names and corrections. Every suggestion follows them.
    pub lists: WordLists,
    /// Names around the field, from [`names`](crate::names). They finish a half-typed one too.
    pub names: Vec<String>,
    /// Set this when the system gives Steno no keys in this app. Reads then tell what was typed, and [`Tab::key`]
    /// isn't needed.
    pub reads_only: bool,
    /// Holds the field as it has to be after everything in `unseen`.
    focus: Option<Focus>,
    /// The changes that no read has shown yet, the oldest first.
    unseen: Vec<Change>,
    last_read: Time,
    /// The text may have changed in a way that the keys don't tell, so nothing counts until the next read.
    lost: bool,
    failed_reads: u32,
    current: Option<Suggestion>,
    /// Comes after the current one, asked for in advance.
    next: Option<Suggestion>,
    /// The last suggestion that was taken, with the field from before that.
    taken: Option<(Field, Passage)>,
    history: History,
    /// Fields that hold a text of which nobody knows who put it there. Nothing is learned in them any more.
    unsure: HashSet<String>,
    last_id: u64,
}

/// A suggestion, from question to last word. What is left of it follows from the text before the cursor.
#[derive(Debug)]
struct Suggestion {
    /// 0 when it didn't come from a model.
    id: u64,
    before: String,
    text: String,
    finished: bool,
    /// Whether the word model already knows what happened to it.
    learned: bool,
}

impl Suggestion {
    /// The part that isn't in the field yet, or `None` when something else was typed.
    fn left(&self, field: &Field) -> Option<&str> {
        self.text.strip_prefix(field.before.strip_prefix(&self.before)?)
    }
}

impl Tab {
    /// What to show behind the cursor now.
    pub fn suggestion(&self) -> Option<&str> {
        let focus = self.focus.as_ref().filter(|focus| !focus.composing && focus.field.selected.is_empty())?;
        self.current.as_ref()?.left(&focus.field).filter(|left| !left.is_empty())
    }

    /// The field as it has to be now, unless the owner did something since the last read.
    pub fn focus(&self) -> Option<&Focus> {
        self.focus.as_ref()
    }

    /// Whether the answer to a question is still welcome. If not, don't ask it, or stop the model.
    pub fn wants(&self, id: u64) -> bool {
        [&self.current, &self.next].into_iter().flatten().any(|suggestion| suggestion.id == id && !suggestion.finished)
    }

    /// Takes in a key, before the app that gets it has changed its text.
    pub fn key(&mut self, key: Key, now: Time) -> Step {
        let mut step = Step::default();
        let Some(focus) = self.focus.as_mut().filter(|_| !self.lost) else { return step };
        if focus.composing {
            // Letters and arrows go to the input method. The next read shows what came of it.
            return step;
        }
        let old = focus.field.clone();
        let sends = focus.place.kind.sends_on_return();
        let (deleted, inserted) = match &key {
            Key::Text(text) => (focus.field.insert(text), text.as_str()),
            Key::Return if !sends => (focus.field.insert("\n"), "\n"),
            Key::Backspace => (focus.field.delete(true), ""),
            Key::Delete => (focus.field.delete(false), ""),
            Key::Return | Key::Other => Default::default(),
        };
        if deleted.is_empty() && inserted.is_empty() {
            if key == Key::Return {
                step.learned.extend(self.history.finish(Ending::Sent));
                self.unseen.clear();
            }
            self.lost = true;
            self.forget();
            return step;
        }
        let mut change = Change {
            by: By::Typed,
            from: old,
            to: focus.field.clone(),
            deleted,
            inserted: inserted.into(),
            at: now,
            is_there: false,
            record: self.failed_reads == 0,
            learned: Vec::new(),
        };
        self.react(&change, now, &mut step);
        change.learned = std::mem::take(&mut step.learned);
        self.unseen.push(change);
        step
    }

    /// Takes in the field as it is now. Call it when the field says that it changed, when the cursor may have moved to
    /// another field, after [`Key::Other`], and a few times per second.
    pub fn read(&mut self, focus: Focus, now: Time) -> Step {
        let is_unsure = self.focus.as_ref().is_some_and(|old| old.id == focus.id && self.unsure.contains(&old.id));
        let mut step = self.take_in(focus, now);
        if is_unsure {
            step.learned.clear();
            self.history = History::default();
        }
        step
    }

    fn take_in(&mut self, focus: Focus, now: Time) -> Step {
        let mut step = Step::default();
        let Some(mut old) = self.focus.take_if(|old| old.id == focus.id) else {
            step = self.leave();
            // Letters that are half done can't be told from the text that was there already.
            self.lost = focus.composing;
            self.failed_reads = 0;
            self.last_read = now;
            self.focus = Some(focus);
            if !self.lost {
                self.ask(now, &mut step);
            }
            return step;
        };
        if focus.composing {
            // The last keys went into these letters, so they come back in the read that shows the result.
            while let Some(change) = self.unseen.pop_if(|change| change.by == By::Typed) {
                old.field = change.from;
            }
            self.focus = Some(Focus { composing: true, ..old });
            return step;
        }
        let failed = std::mem::take(&mut self.failed_reads) > 0;
        let lost = std::mem::take(&mut self.lost);
        let pause = now - std::mem::replace(&mut self.last_read, now);
        let mut typed = (self.reads_only || old.composing) && !failed && !lost;

        let mut unseen = std::mem::take(&mut self.unseen);
        let shown = |change: &Change| change.from == focus.field;
        // The cursor may have moved on since the last key, but the text is there.
        let newest = (old.field.text() == focus.field.text()).then_some(unseen.len());
        if let Some(last) = newest.or_else(|| unseen.iter().rposition(shown)) {
            let missing = unseen.split_off(last);
            self.record(unseen, &focus.field, &old.place, &mut step);
            let is_gone = missing.iter().any(|change| change.is_there);
            if missing.last().is_some_and(|change| !lost && !is_gone && now - change.at <= SLOWEST_APP) {
                let unsure = missing.iter().any(|change| change.by == By::Typed);
                self.unseen = missing;
                self.focus = Some(Focus { composing: false, ..old });
                // This read says nothing yet about what came in while reads failed.
                self.failed_reads = u32::from(failed);
                if unsure && self.current.as_ref().is_some_and(|current| current.text.is_empty()) {
                    self.ask(now, &mut step);
                }
                return step;
            }
            typed &= missing.is_empty();
            self.taken.take_if(|_| missing.iter().any(|change| change.by == By::Suggestion));
        } else if typed && focus.field.before.starts_with(&old.field.before) {
            self.record(unseen, &focus.field, &old.place, &mut step);
        } else {
            typed &= unseen.is_empty();
            self.taken.take_if(|_| unseen.iter().any(|change| change.by == By::Suggestion));
        }

        step.learned.extend(self.history.finish_if_idle(now));
        let text = focus.field.text();
        let difference = old.field.difference(&focus.field);
        let Some((from, deleted, inserted)) = difference else {
            step.learned.extend(self.history.read(text));
            let ask = old.field != focus.field || ((failed || old.composing) && self.current.is_none());
            self.focus = Some(focus);
            if ask {
                self.ask(now, &mut step);
            }
            return step;
        };
        // A field that is emptied all at once was sent or cleared, and one letter less is just Backspace.
        let one_letter = inserted.is_empty() && deleted.graphemes(true).count() == 1;
        typed &= one_letter || !text.trim().is_empty();
        typed &= inserted.chars().count() as f64 <= SPARE_LETTERS + pause * LETTERS_PER_SECOND;
        if !(typed && one_letter) {
            step.learned.extend(self.history.read(text));
        }
        let field = focus.field.clone();
        let change = Change {
            by: By::Typed,
            from,
            to: field.clone(),
            deleted,
            inserted,
            at: now,
            is_there: false,
            record: typed,
            learned: vec![],
        };
        self.focus = Some(focus);
        if let Some(current) = self.current.as_mut().filter(|_| !typed) {
            current.learned = true;
        }
        self.react(&change, now, &mut step);
        self.record(vec![change], &field, &old.place, &mut step);
        step
    }

    /// Puts changes in the history and learns from them, now that a read has shown where they led.
    fn record(&mut self, mut changes: Vec<Change>, shown: &Field, place: &Place, step: &mut Step) {
        // No read has shown what was gone again, and it may have been in another field.
        let mut index = 0;
        while index < changes.len() {
            match changes[index..].iter().rposition(|later| later.to == changes[index].from) {
                Some(back) => drop(changes.drain(index..=index + back)),
                None => index += 1,
            }
        }
        let shown = shown.text();
        for mut change in changes.into_iter().filter(|change| change.record) {
            if change.inserted.is_empty() || shown.starts_with(&change.to.before) {
                step.learned.append(&mut change.learned);
            } else if change.by == By::Suggestion {
                self.taken = None;
            }
            step.learned.extend(self.history.finish_if_idle(change.at));
            self.history.record(change, place);
        }
    }

    /// Goes on with the suggestion or asks for a new one, after a change that isn't Steno's own.
    fn react(&mut self, change: &Change, now: Time, step: &mut Step) {
        if !change.deleted.is_empty() {
            self.check_undone(change, now, step);
        }
        if change.inserted.is_empty() {
            self.ask(now, step);
        } else {
            self.taken = None;
            self.follow(false, now, step);
        }
    }

    /// Notes that the field couldn't be read this time. A question that has no answer yet is dropped, because the last
    /// keys may have gone to a password field.
    pub fn read_failed(&mut self, now: Time) -> Step {
        self.failed_reads += 1;
        self.unseen.iter_mut().for_each(|change| change.record = false);
        if self.failed_reads >= FAILED_READS || self.current.as_ref().is_some_and(|current| current.text.is_empty()) {
            self.forget();
        }
        Step { ask: None, learned: self.history.finish_if_idle(now).into_iter().collect() }
    }

    /// Stops following. Call it when the cursor goes to an app or a field that Tab stays out of, or when the owner
    /// turns Tab off. If the old field can still be read, read it first, because what no read has shown is forgotten.
    pub fn leave(&mut self) -> Step {
        self.forget();
        self.focus = None;
        self.lost = false;
        self.unseen.clear();
        self.taken = None;
        Step { ask: None, learned: self.history.finish(Ending::Left).into_iter().collect() }
    }

    /// Takes the next word of the suggestion, with the punctuation behind it. `None` when there is no suggestion, so the
    /// key is for the app that has the cursor.
    pub fn take_word(&mut self, now: Time) -> Option<Taken> {
        let left = self.suggestion()?.to_owned();
        self.take(&left[..end_of_word(&left, 1)], now)
    }

    /// Takes the whole suggestion, like [`Tab::take_word`].
    pub fn take_all(&mut self, now: Time) -> Option<Taken> {
        let left = self.suggestion()?.to_owned();
        self.take(&left, now)
    }

    /// Takes the next word of what showed when the owner pressed the key, or all of it. The suggestion can have got longer
    /// since. `None` when it is another one.
    pub fn take_shown(&mut self, shown: &str, is_all: bool, now: Time) -> Option<Taken> {
        self.suggestion().filter(|left| left.starts_with(shown) && !shown.is_empty())?;
        self.take(if is_all { shown } else { &shown[..end_of_word(shown, 1)] }, now)
    }

    fn take(&mut self, text: &str, now: Time) -> Option<Taken> {
        let (focus, current) = (self.focus.as_mut()?, self.current.as_mut()?);
        current.learned = true;
        let old = focus.field.clone();
        let passage = passage(How::Taken, &old.before, text, &focus.place, now);
        self.unseen.push(Change {
            by: By::Suggestion,
            deleted: focus.field.insert(text),
            inserted: text.into(),
            from: old.clone(),
            to: focus.field.clone(),
            at: now,
            is_there: false,
            record: self.failed_reads == 0,
            learned: vec![Learned::Suggestion(passage.clone())],
        });
        self.taken = Some((old, passage));
        let mut step = Step::default();
        self.follow(true, now, &mut step);
        Some(Taken { text: text.into(), ask: step.ask })
    }

    /// Notes that taken text is in the field for sure. Until then, a read without it only means that the app is slow.
    pub fn write_confirmed(&mut self) {
        self.unseen.iter_mut().filter(|change| change.by == By::Suggestion).for_each(|change| change.is_there = true);
    }

    /// Notes that nobody can tell whether taken text got into this field. What the owner wrote before that still counts.
    /// Read the field again after this.
    pub fn write_unsure(&mut self, field: &str) -> Step {
        self.unsure.insert(field.into());
        if self.focus.as_ref().is_none_or(|focus| focus.id != field) {
            return Step::default();
        }
        self.write_failed();
        Step { ask: None, learned: self.history.finish(Ending::Left).into_iter().collect() }
    }

    /// Notes that taken text didn't get into the field. Nothing is learned from it. Read the field again after this.
    pub fn write_failed(&mut self) {
        if let Some(failed) = self.unseen.iter().position(|change| change.by == By::Suggestion)
            && let (Some(focus), Some(change)) = (&mut self.focus, self.unseen.drain(failed..).next())
        {
            focus.field = change.from;
        }
        self.lost = true;
        self.taken = None;
        self.forget();
    }

    /// Takes in everything the model wrote so far for a question, after [`clean`](crate::clean). An answer that comes
    /// too late does nothing.
    pub fn answer(&mut self, id: u64, text: &str, finished: bool, now: Time) -> Step {
        let mut step = Step::default();
        for slot in [&mut self.current, &mut self.next] {
            let Some(suggestion) = slot.as_mut().filter(|suggestion| suggestion.id == id && !suggestion.finished)
            else {
                continue;
            };
            // The model turned out to repeat the prompt.
            if text.is_empty() && !suggestion.text.is_empty() {
                *slot = None;
                continue;
            }
            // Text that is on screen can grow, but never changes.
            let text = self.lists.correct_ahead(&suggestion.before, text, finished);
            if text.starts_with(&suggestion.text) {
                suggestion.text = text;
            }
            suggestion.finished = finished;
            if finished && suggestion.text.is_empty() {
                *slot = None;
            }
        }
        if let Some(current) = self.current.as_ref().filter(|current| current.id == id && !current.text.is_empty()) {
            self.follow(current.learned, now, &mut step);
        }
        if let Some(change) = self.unseen.last_mut() {
            change.learned.append(&mut step.learned);
        }
        step
    }

    /// Decides what a change of the text or of the suggestion means. `took` says that the owner pressed Tab, and so
    /// wants to see more at once.
    fn follow(&mut self, took: bool, now: Time, step: &mut Step) {
        let (Some(focus), Some(current)) = (&self.focus, &mut self.current) else { return self.ask(now, step) };
        if current.text.is_empty() {
            return self.ask(now, step);
        }
        if let Some(left) = current.left(&focus.field).filter(|left| !left.is_empty()) {
            let few = end_of_word(left, FEW_WORDS_LEFT) == left.trim_end().len();
            if took && few && current.finished && self.next.is_none() {
                let before = [current.before.as_str(), &current.text].concat();
                let (next, question) = self.question(before, false);
                self.next = Some(next);
                step.ask = Some(question);
            }
            return;
        }
        let whole = [current.before.as_str(), &current.text].concat();
        let Some(past) = focus.field.before.strip_prefix(&whole) else { return self.ask(now, step) };
        if !current.finished {
            return;
        }
        if !current.learned {
            current.learned = true;
            let along = passage(How::TypedAlong, &current.before, &current.text, &focus.place, now);
            step.learned.push(Learned::Suggestion(along));
        }
        if took && self.next.is_some() {
            self.current = self.next.take();
        } else if took || past.contains(char::is_whitespace) {
            self.ask(now, step);
        } else if !past.is_empty() {
            // Somebody who types on without a space is still busy with that word, and what comes after it is unknown.
            self.next = None;
        }
    }

    /// Starts over from the text in the field.
    fn ask(&mut self, now: Time, step: &mut Step) {
        self.forget();
        let Some(focus) = &self.focus else { return };
        let before = focus.field.before.clone();
        if before.chars().filter(|character| !character.is_whitespace()).nth(LEAST_LETTERS - 1).is_none() {
            return;
        }
        // A word that goes on behind the cursor is there already.
        let is_open = !focus.field.after.starts_with(char::is_alphanumeric);
        let own = || {
            let text = self.words.complete(&before, &focus.place, now);
            let names = || self.lists.terms().chain(self.names.iter().map(String::as_str));
            text.or_else(|| self.words.finish_name(&before, names()))
        };
        let own = is_open.then(own).flatten().map(|text| self.lists.correct_ahead(&before, &text, true));
        if let Some(text) = own.filter(|text| !text.is_empty()) {
            self.current = Some(Suggestion { id: 0, before, text, finished: true, learned: false });
            return;
        }
        let (current, question) = self.question(before, true);
        self.current = Some(current);
        step.ask = Some(question);
    }

    /// A suggestion without its text, and the question that will bring it.
    fn question(&mut self, before: String, may_finish_word: bool) -> (Suggestion, Question) {
        self.last_id += 1;
        let half_word = half_word(&before).filter(|_| may_finish_word).map(str::to_string);
        let after = self.focus.as_ref().map(|focus| focus.field.after.clone()).unwrap_or_default();
        let question = Question { id: self.last_id, before: before.clone(), after, half_word };
        let suggestion = Suggestion { id: self.last_id, before, text: String::new(), finished: false, learned: false };
        (suggestion, question)
    }

    fn forget(&mut self) {
        self.current = None;
        self.next = None;
    }

    /// Learns that a suggestion was refused after all, when a deletion takes all of it away.
    fn check_undone(&mut self, change: &Change, now: Time, step: &mut Step) {
        let Some((from, taken)) = &self.taken else { return };
        let left = change.to.before.strip_suffix(change.inserted.as_str()).unwrap_or(&change.to.before);
        let gone = from.after == change.to.after && from.before.starts_with(left);
        // Autocorrect can put it back with the word before it, and a sent message takes everything with it.
        let back = change.inserted.contains(taken.text.trim());
        if gone && !back && now - taken.at <= UNDO_TIME && !change.to.text().trim().is_empty() {
            step.learned.push(Learned::Suggestion(Passage { how: How::Undone, at: now, ..taken.clone() }));
            self.taken = None;
        }
    }
}
