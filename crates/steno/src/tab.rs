//! The Engine of Tab: follows the cursor, asks the model how the text goes on, and remembers what the owner writes.
//!
//! It has a thread of its own, because it does something at every letter, and a connection to the store of its own. Only
//! one thing about it is on the disk: what it learned, and only when the owner lets it. Nothing here is ever logged, and
//! nothing leaves the Mac.
mod import;
pub mod mac;
#[cfg(test)]
mod made_up;
mod parts;
#[cfg(test)]
mod real;
#[cfg(test)]
mod tests;

pub use import::{Import, stenotab};
pub use parts::{KeyPress, Parts, Rules, Seen, Settings, Update};

use crate::engine::Log;
use std::{
    collections::HashSet,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant, SystemTime},
};
use steno_mac::{Around, Insertion};
use steno_store::Store;
use steno_tab::{
    Context, Learned, MAX_TOKENS, PAUSE, Passage, Place, Question, Step, Style, Tab, clean, describe_voice, prompt,
    recent,
};

/// The question that only gets the model ready. Its answer goes nowhere.
const READY: u64 = u64::MAX;
/// How long the cursor has to stay in a field before the model gets ready for it.
const STAYS: Duration = Duration::from_millis(150);
/// The owner's style shows in this many of the latest texts.
const LATEST: usize = 200;

/// Everything that the Engine of Tab hears about.
pub enum Input {
    Settings(Box<Settings>),
    /// A Call needs the memory, or doesn't any more.
    Pause(bool),
    Seen(Seen),
    Pressed(KeyPress),
    Written { result: Insertion, key: KeyPress },
    /// The next piece of an answer. `None` ends it, also when the model broke.
    Answer { ask: u64, piece: Option<String> },
    Words { half: String, words: Vec<String> },
    /// Forgets everything that it learned.
    Forget,
    Import(Import),
    Tick,
    Quit,
}

pub struct Tabs<P> {
    parts: P,
    store: Store,
    settings: Settings,
    log: Log,
    is_paused: bool,
    tab: Tab,
    /// What was learned, the oldest first.
    passages: Vec<Passage>,
    voice: String,
    around: Option<Box<Around>>,
    /// The place of the field with the cursor, and its name.
    place: Option<(String, Place)>,
    asking: Vec<Asking>,
    /// When the model gets ready for the field that has the cursor.
    ready_at: Option<Duration>,
    saw: HashSet<String>,
    /// The grey text that shows now.
    shown: Option<String>,
}

/// A question on its way to the model and back.
struct Asking {
    question: Question,
    place: Place,
    step: Asked,
    /// Everything that the model wrote so far.
    raw: String,
    words: Vec<String>,
}

#[derive(PartialEq)]
enum Asked {
    /// Waits for another letter until this moment.
    Waits(Duration),
    /// The field is read once more, so that no letter for a password gets to the model.
    Looks,
    Runs,
}

impl<P: Parts> Tabs<P> {
    pub fn new(parts: P, store: Store, settings: Settings, log: Log) -> Self {
        Self {
            parts,
            store,
            settings,
            log,
            is_paused: false,
            tab: Tab { reads_only: true, ..Tab::default() },
            passages: Vec::new(),
            voice: String::new(),
            around: None,
            place: None,
            asking: Vec::new(),
            ready_at: None,
            saw: HashSet::new(),
            shown: None,
        }
    }

    pub fn start(&mut self) {
        self.remember();
        self.follow();
    }

    /// Runs until [`Input::Quit`].
    pub fn run(mut self, inbox: &Receiver<Input>) {
        let began = Instant::now();
        self.start();
        loop {
            let input = match self.wake_at() {
                Some(wake_at) => inbox.recv_timeout(wake_at.saturating_sub(began.elapsed())),
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match input {
                Err(RecvTimeoutError::Disconnected) | Ok(Input::Quit) => return self.stop(),
                Ok(input) => self.hear(input, began.elapsed()),
                Err(RecvTimeoutError::Timeout) => self.hear(Input::Tick, began.elapsed()),
            }
        }
    }

    pub fn wake_at(&self) -> Option<Duration> {
        let waits = self.asking.iter().filter_map(|asking| match asking.step {
            Asked::Waits(until) => Some(until),
            _ => None,
        });
        waits.chain(self.ready_at).min()
    }

    fn is_working(&self) -> bool {
        self.settings.is_on && !self.is_paused && self.settings.model.is_some()
    }

    /// Follows the cursor when Tab may work, and lets go of everything when it may not.
    fn follow(&mut self) {
        let rules = self.is_working().then(|| self.settings.rules.clone());
        if rules.is_none() {
            self.stop();
            self.parts.unload();
        }
        self.parts.follow(rules);
    }

    fn stop(&mut self) {
        let step = self.tab.leave();
        self.learn(step.learned);
        (self.around, self.place, self.ready_at) = (None, None, None);
        self.asking.drain(..).filter(|asking| asking.step == Asked::Runs).for_each(|asking| {
            self.parts.stop(asking.question.id);
        });
        self.show();
    }

    pub fn hear(&mut self, input: Input, now: Duration) {
        match input {
            Input::Settings(settings) => {
                let old = std::mem::replace(&mut self.settings, *settings);
                let new = &self.settings;
                if (old.is_on, &old.model, &old.rules) != (new.is_on, &new.model, &new.rules) {
                    self.follow();
                }
            }
            Input::Pause(is_paused) => {
                if std::mem::replace(&mut self.is_paused, is_paused) != is_paused {
                    self.follow();
                }
            }
            // A look that was on its way when Tab was turned off.
            Input::Seen(_) if !self.is_working() => {}
            Input::Seen(seen) => self.see(seen, now),
            Input::Pressed(key) => self.press(key, now),
            Input::Written { result, key } => {
                if result != Insertion::Confirmed {
                    self.tab.write_failed();
                }
                // Nobody knows whether an uncertain text is there, and then a key on top of it could be one too many.
                if matches!(result, Insertion::Refused(_)) {
                    self.parts.give_back(key);
                }
                self.parts.look();
            }
            Input::Answer { ask, piece } => self.answer(ask, piece, now),
            Input::Words { half, words } => {
                let theirs = |asking: &&mut Asking| asking.question.half_word.as_ref() == Some(&half);
                self.asking.iter_mut().filter(theirs).for_each(|asking| asking.words.clone_from(&words));
            }
            Input::Forget => self.forget(),
            Input::Import(import) => self.import(import),
            Input::Tick | Input::Quit => {}
        }
        self.go_on(now);
        self.show();
    }

    fn see(&mut self, seen: Seen, now: Duration) {
        let time = self.parts.time();
        let step = match seen {
            Seen::Nothing => {
                self.around = None;
                self.tab.read_failed(time)
            }
            Seen::Elsewhere => {
                (self.around, self.place, self.ready_at) = (None, None, None);
                self.tab.leave()
            }
            Seen::Field { app, focus, around } => {
                self.around = Some(around);
                let is_new = self.place.as_ref().is_none_or(|(id, _)| *id != focus.id);
                self.place = Some((focus.id.clone(), focus.place.clone()));
                if self.saw.insert(app.id.clone()) {
                    self.parts.tell(Update::Saw(app));
                }
                let step = self.tab.read(*focus, time);
                if is_new {
                    // A question gets the model ready as well as nothing at all.
                    self.ready_at = step.ask.is_none().then_some(now + STAYS);
                }
                step
            }
        };
        self.take(step, now);
        // This was the last look before these go out, unless the field said something else.
        for index in 0..self.asking.len() {
            if self.asking[index].step == Asked::Looks && self.tab.wants(self.asking[index].question.id) {
                self.ask(index);
            }
        }
    }

    fn take(&mut self, step: Step, now: Duration) {
        self.learn(step.learned);
        let place = self.place.as_ref().map(|(_, place)| place.clone()).unwrap_or_default();
        if let Some(question) = step.ask {
            if let Some(half) = question.half_word.clone() {
                self.parts.words(half);
            }
            let step = Asked::Waits(now + PAUSE);
            self.asking.push(Asking { question, place, step, raw: String::new(), words: Vec::new() });
        }
    }

    /// Lets go of questions that nobody wants an answer to any more, and goes on with those whose time has come.
    fn go_on(&mut self, now: Duration) {
        let (tab, parts) = (&self.tab, &mut self.parts);
        self.asking.retain(|asking| {
            let is_wanted = tab.wants(asking.question.id);
            if !is_wanted && asking.step == Asked::Runs {
                parts.stop(asking.question.id);
            }
            is_wanted
        });
        let is_due = |step: &Asked| matches!(step, Asked::Waits(until) if *until <= now);
        let mut looks = false;
        for asking in self.asking.iter_mut().filter(|asking| is_due(&asking.step)) {
            asking.step = Asked::Looks;
            looks = true;
        }
        if looks {
            self.parts.look();
        }
        if self.ready_at.take_if(|at| *at <= now).is_some()
            && let (Some((_, place)), Some(model)) = (self.place.clone(), self.settings.model.clone())
        {
            let prompt = self.prompt(&place, "", "");
            self.parts.ask(READY, model, prompt, 1);
        }
    }

    fn ask(&mut self, index: usize) {
        let Some(model) = self.settings.model.clone() else { return };
        let Asking { question, place, .. } = &self.asking[index];
        let (id, place) = (question.id, place.clone());
        let (before, after) = (question.before.clone(), question.after.clone());
        self.asking[index].step = Asked::Runs;
        self.ready_at = None;
        let prompt = self.prompt(&place, &before, &after);
        self.parts.ask(id, model, prompt, MAX_TOKENS);
    }

    fn prompt(&mut self, place: &Place, before: &str, after: &str) -> String {
        let settings = &self.settings.prompt;
        let clipboard = settings.clipboard.then(|| self.parts.clipboard()).flatten().unwrap_or_default();
        let recent = if settings.recent { recent(&self.passages, place, self.parts.time()) } else { Vec::new() };
        let context =
            Context { place: place.clone(), clipboard: &clipboard, recent, voice: &self.voice, ..Context::default() };
        prompt(settings, &context, before, after)
    }

    fn answer(&mut self, ask: u64, piece: Option<String>, now: Duration) {
        let Some(asking) = self.asking.iter_mut().find(|asking| asking.question.id == ask) else { return };
        let is_finished = piece.is_none();
        asking.raw += &piece.unwrap_or_default();
        let text = clean(&asking.raw, is_finished, &asking.question.before, &asking.words, Style::Base);
        let step = self.tab.answer(ask, &text, is_finished, self.parts.time());
        self.take(step, now);
    }

    fn press(&mut self, key: KeyPress, now: Duration) {
        let time = self.parts.time();
        let taken = match key.take {
            steno_mac::Take::Word => self.tab.take_word(time),
            steno_mac::Take::All => self.tab.take_all(time),
        };
        let Some(taken) = taken else { return self.parts.give_back(key) };
        self.parts.write(taken.text, key);
        self.take(Step { ask: taken.ask, learned: Vec::new() }, now);
    }

    fn show(&mut self) {
        let text = self.around.is_some().then(|| self.tab.suggestion()).flatten();
        // The place can move while the text stays, so it is shown again after every look.
        let shown = text.zip(self.around.as_ref()).map(|(text, around)| (text.to_owned(), around.clone()));
        if shown.is_none() && self.shown.is_none() {
            return;
        }
        self.shown = shown.as_ref().map(|(text, _)| text.clone());
        self.parts.show(shown);
    }

    /// Keeps what the owner lets Tab learn from.
    fn learn(&mut self, learned: Vec<Learned>) {
        for learned in learned {
            let is_allowed = match &learned {
                Learned::Wrote(_) => self.settings.learns_typing,
                Learned::Suggestion(_) => self.settings.learns_suggestions,
            };
            let passages = learned.passages();
            let Some(last) = passages.last().filter(|_| is_allowed) else { continue };
            if let Err(error) = self.store.add_learned(moment(last.at), &learned) {
                self.log.write(&format!("something to learn from isn't kept: {error}"));
            }
            self.know(passages);
            self.describe();
        }
    }

    fn know(&mut self, passages: Vec<Passage>) {
        passages.iter().for_each(|passage| self.tab.words.learn(passage));
        self.passages.extend(passages);
    }

    fn describe(&mut self) {
        let latest = self.passages.iter().rev().take(LATEST).map(|passage| passage.text.as_str());
        self.voice = describe_voice(latest).unwrap_or_default();
        self.parts.tell(Update::Learned(self.passages.len()));
    }

    /// Learns again from everything in the store.
    fn remember(&mut self) {
        self.passages.clear();
        self.tab.words = Default::default();
        match self.store.learned::<Learned>() {
            Ok(all) => all.into_iter().for_each(|(_, learned)| self.know(learned.passages())),
            Err(error) => self.log.write(&format!("what Tab learned can't be read: {error}")),
        }
        self.describe();
    }

    /// Nothing of it stays: not on the disk, not here, and not in the model, which remembers what it read last.
    fn forget(&mut self) {
        self.stop();
        self.parts.unload();
        if let Err(error) = self.store.delete_all_learned() {
            self.log.write(&format!("what Tab learned isn't deleted: {error}"));
        }
        self.remember();
        self.parts.look();
    }

    fn import(&mut self, import: Import) {
        let result = import.read().and_then(|all| {
            let count = all.len();
            self.store.add_all_learned(all).map(|()| count).map_err(|error| error.to_string())
        });
        if let Err(error) = &result {
            self.log.write(&format!("StenoTab's history didn't come over: {error}"));
        }
        self.remember();
        self.parts.tell(Update::Imported(result.ok()));
    }
}

fn moment(time: f64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs_f64(time.max(0.))
}
