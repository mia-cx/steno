//! Follows one text field and decides what to suggest.

use std::time::Duration;

use crate::Time;
use crate::clean::half_word;
use crate::field::{Field, Place};
use crate::history::{By, Ending, History, How, Learned, Passage, passage};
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

/// The field that has the cursor, as the app read it.
#[derive(Debug, Clone, PartialEq)]
pub struct Focus {
    /// Tells this field from every other one.
    pub id: String,
    pub place: Place,
    pub field: Field,
}

/// What a key does to the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Text(String),
    Backspace,
    /// Deletes forward.
    Delete,
    /// Return without Shift or Option, which sends a message in many fields. With one of those, it is `Text("\n")`.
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
    pub learned: Vec<Learned>,
}

/// Text that was taken from a suggestion.
#[derive(Debug, PartialEq)]
pub struct Taken {
    /// Insert this in the field, and don't give it to [`Tab::key`].
    pub text: String,
    pub ask: Option<Question>,
    /// Only counts once the text is surely in the field. Otherwise drop it, and call [`Tab::write_failed`].
    pub learned: Learned,
}

/// Follows the field that has the cursor.
#[derive(Debug, Default)]
pub struct Tab {
    /// What suggests the owner's own words, before the model is asked.
    pub words: WordModel,
    focus: Option<Focus>,
    /// The text may have changed in a way that the keys don't tell, so nothing counts until the next read.
    lost: bool,
    failed_reads: u32,
    current: Option<Suggestion>,
    /// Comes after the current one, asked for in advance.
    next: Option<Suggestion>,
    /// The last suggestion that was taken, with all the text that stood before it.
    taken: Option<(String, Passage)>,
    history: History,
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
        self.current.as_ref()?.left(&self.focus.as_ref()?.field).filter(|left| !left.is_empty())
    }

    /// Whether the answer to a question is still welcome. If not, don't ask it, or stop the model.
    pub fn wants(&self, id: u64) -> bool {
        [&self.current, &self.next].into_iter().flatten().any(|suggestion| suggestion.id == id && !suggestion.finished)
    }

    /// Takes in a key, before the app that gets it has changed its text.
    pub fn key(&mut self, key: Key, now: Time) -> Step {
        let mut step = Step::default();
        let Some(focus) = self.focus.as_mut().filter(|_| !self.lost) else { return step };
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
            }
            self.lost = true;
            self.forget();
            return step;
        }
        // While reads fail, the cursor may be in a password field.
        if self.failed_reads == 0 {
            self.history.record(By::Typed, &old, &focus.field, (&deleted, inserted), &focus.place, now);
        }
        if inserted.is_empty() {
            self.check_undone(now, &mut step);
            self.ask(now, &mut step);
        } else {
            self.taken = None;
            self.follow(false, now, &mut step);
        }
        step
    }

    /// Takes in the field as it is now. Call it when the cursor may have moved to another field, after
    /// [`Key::Other`], and a few times per second.
    pub fn read(&mut self, focus: Focus, now: Time) -> Step {
        let mut step = Step::default();
        let failed = std::mem::take(&mut self.failed_reads) > 0;
        let lost = std::mem::take(&mut self.lost);
        if self.focus.as_ref().is_none_or(|old| old.id != focus.id) {
            step = self.leave();
            self.focus = Some(focus);
            self.ask(now, &mut step);
            return step;
        }
        step.learned.extend(self.history.finish_if_idle(now));
        step.learned.extend(self.history.read(focus.field.text()));
        // An app can be slow to show what was typed, so the keys are right as long as they follow a suggestion.
        if !lost && self.current.as_ref().is_some_and(|current| !current.text.is_empty()) {
            return step;
        }
        let changed = self.focus.as_ref().is_some_and(|old| old.field != focus.field);
        self.focus = Some(focus);
        if lost {
            self.check_undone(now, &mut step);
        }
        if changed || (failed && self.current.is_none()) {
            self.ask(now, &mut step);
        }
        step
    }

    /// Notes that the field couldn't be read this time. A question that has no answer yet is dropped, because the last
    /// keys may have gone to a password field.
    pub fn read_failed(&mut self, now: Time) -> Step {
        self.failed_reads += 1;
        if self.failed_reads >= FAILED_READS || self.current.as_ref().is_some_and(|current| current.text.is_empty()) {
            self.forget();
        }
        Step { ask: None, learned: self.history.finish_if_idle(now).into_iter().collect() }
    }

    /// Stops following. Call it when the cursor goes to an app or a field that Tab stays out of, or when the owner
    /// turns Tab off.
    pub fn leave(&mut self) -> Step {
        self.forget();
        self.focus = None;
        self.taken = None;
        Step { ask: None, learned: self.history.finish(Ending::Left).into_iter().collect() }
    }

    /// Takes the next word of the suggestion, with the punctuation behind it. `None` when there is no suggestion, so the
    /// key is for the app that has the cursor.
    pub fn take_word(&mut self, now: Time) -> Option<Taken> {
        let left = self.suggestion()?;
        let word = left[..end_of_word(left, 1)].to_string();
        self.take(word, now)
    }

    /// Takes the whole suggestion, like [`Tab::take_word`].
    pub fn take_all(&mut self, now: Time) -> Option<Taken> {
        let left = self.suggestion()?.to_string();
        self.take(left, now)
    }

    fn take(&mut self, text: String, now: Time) -> Option<Taken> {
        let (focus, current) = (self.focus.as_mut()?, self.current.as_mut()?);
        current.learned = true;
        let old = focus.field.clone();
        let deleted = focus.field.insert(&text);
        if self.failed_reads == 0 {
            self.history.record(By::Suggestion, &old, &focus.field, (&deleted, &text), &focus.place, now);
        }
        let passage = passage(How::Taken, &old.before, &text, &focus.place, now);
        let learned = Learned::Suggestion(passage.clone());
        self.taken = Some((old.before, passage));
        let mut step = Step::default();
        self.follow(true, now, &mut step);
        Some(Taken { text, ask: step.ask, learned })
    }

    /// Notes that taken text didn't get into the field, or that nobody can tell. Read the field again after this.
    pub fn write_failed(&mut self) {
        self.lost = true;
        self.taken = None;
        self.history = History::default();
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
            // Text that is on screen can grow, but never changes.
            if text.starts_with(&suggestion.text) {
                suggestion.text = text.into();
            }
            suggestion.finished = finished;
            if finished && suggestion.text.is_empty() {
                *slot = None;
            }
        }
        if let Some(current) = self.current.as_ref().filter(|current| current.id == id && !current.text.is_empty()) {
            self.follow(current.learned, now, &mut step);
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
            // Somebody who types a suggestion to its end is still busy with that word.
            self.ask(now, step);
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
        if let Some(text) = self.words.complete(&before, &focus.place, now) {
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

    /// Learns that a suggestion was refused after all, when the text is back to what it was before it.
    fn check_undone(&mut self, now: Time, step: &mut Step) {
        let undone = |(before, taken): &mut (String, Passage)| {
            now - taken.at <= UNDO_TIME && self.focus.as_ref().is_some_and(|focus| focus.field.before == *before)
        };
        if let Some((_, taken)) = self.taken.take_if(undone) {
            step.learned.push(Learned::Suggestion(Passage { how: How::Undone, at: now, ..taken }));
        }
    }
}
