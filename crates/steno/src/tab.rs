//! The Engine of Tab: follows the cursor, asks the model how the text goes on, and remembers what the owner writes.
//!
//! It has a thread of its own, because it does something at every letter, and a connection to the store of its own. Only
//! one thing about it is on the disk: what it learned, and only when the owner lets it. Nothing here is ever logged, and
//! nothing leaves the Mac.
mod eyes;
pub mod mac;
#[cfg(test)]
mod made_up;
mod parts;
#[cfg(test)]
mod real;
#[cfg(test)]
mod tests;

pub use parts::{KeyPress, Parts, Seen, Settings, Update, What};

use crate::{engine::Log, state::Now};
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant, SystemTime},
};
use steno_mac::{Around, Insertion};
use steno_store::Store;
use steno_tab::{
    Context, How, Learned, MAX_TOKENS, PAUSE, Passage, Place, Question, Step, Style, Tab, clean, describe_voice,
    prompt, recent,
};

/// The question that only gets the model ready. Its answer goes nowhere.
const READY: u64 = u64::MAX;
/// How long the cursor has to stay in a field before the model gets ready for it.
const STAYS: Duration = Duration::from_millis(150);
/// The owner's style shows in this many of the latest texts.
const LATEST: usize = 200;
/// How often it looks whether there is memory, and whether StenoTab runs.
const LOOK: Duration = Duration::from_secs(2);
/// Tab only comes back when nobody needed its memory for this long. Its own model leaving can be what made room.
const CALM: Duration = Duration::from_secs(30);

/// Everything that the Engine of Tab hears about.
pub enum Input {
    Settings(Box<Settings>),
    /// A Call needs the memory, or doesn't any more.
    CallNeedsMemory(bool),
    Seen(Seen),
    Pressed(KeyPress),
    Written {
        result: Insertion,
        key: KeyPress,
    },
    /// The next piece of an answer. `None` ends it, also when the model broke.
    Answer {
        ask: u64,
        piece: Option<String>,
    },
    Words {
        half: String,
        words: Vec<String>,
    },
    /// Something that it learned was deleted from the store, because it was too old.
    Remember,
    /// Deletes everything that it learned.
    Forget,
    Tick,
    Quit,
}

pub struct Tabs<P> {
    parts: P,
    store: Store,
    settings: Settings,
    log: Log,
    tab: Tab,
    /// What was learned, the oldest first.
    passages: Vec<Passage>,
    around: Option<Box<Around>>,
    /// The place of the field with the cursor, and its name.
    place: Option<(String, Place)>,
    /// What the model gets to know before the text in this field. It stays the same for as long as the cursor is there,
    /// because the model only has to read again what comes after the first difference.
    preface: Option<Preface>,
    asking: Vec<Asking>,
    /// When the model gets ready for the field that has the cursor.
    ready_at: Option<Duration>,
    is_getting_ready: bool,
    /// How many texts are on their way into the field. What a look shows of them only counts once that is certain.
    writing: u32,
    held: Vec<Learned>,
    /// Whether the grey text shows now.
    is_shown: bool,

    call_needs_memory: bool,
    has_rival: bool,
    is_paused: bool,
    calm_since: Option<Duration>,
    looks_at: Duration,
    /// What the menu says.
    told: Option<Now>,
    is_clipboard_closed: Option<bool>,
    front: Option<String>,
}

#[derive(Default)]
struct Preface {
    recent: Vec<Passage>,
    voice: String,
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
        let mut tab = Tab::default();
        tab.reads_only = true;
        Self {
            parts,
            store,
            settings,
            log,
            tab,
            passages: Vec::new(),
            around: None,
            place: None,
            preface: None,
            asking: Vec::new(),
            ready_at: None,
            is_getting_ready: false,
            writing: 0,
            held: Vec::new(),
            is_shown: false,
            call_needs_memory: false,
            has_rival: false,
            is_paused: false,
            calm_since: None,
            looks_at: Duration::ZERO,
            told: None,
            is_clipboard_closed: None,
            front: None,
        }
    }

    pub fn start(&mut self, now: Duration) {
        self.remember();
        self.look_around(now);
        self.follow();
        self.tell();
    }

    /// Runs until [`Input::Quit`].
    pub fn run(mut self, inbox: &Receiver<Input>) {
        let began = Instant::now();
        self.start(began.elapsed());
        loop {
            let input = match self.wake_at() {
                Some(wake_at) => inbox.recv_timeout(wake_at.saturating_sub(began.elapsed())),
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match input {
                Err(RecvTimeoutError::Disconnected) | Ok(Input::Quit) => return self.leave(),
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
        waits.chain(self.ready_at).chain(self.is_wanted().then_some(self.looks_at)).min()
    }

    /// Whether the owner turned Tab on, and it has what it needs.
    fn is_wanted(&self) -> bool {
        self.settings.is_on && self.settings.model.is_some()
    }

    fn is_working(&self) -> bool {
        self.is_wanted() && !self.is_paused && !self.has_rival
    }

    /// Follows the cursor when Tab may work, and lets go of everything when it may not.
    fn follow(&mut self) {
        let rules = self.is_working().then(|| self.settings.rules.clone());
        let is_off = rules.is_none();
        // First of all, so that nothing is read any more.
        self.parts.follow(rules);
        if is_off {
            self.leave();
            self.parts.unload();
        }
    }

    /// Whether there is memory for Tab, and nobody else has its keys. Says whether that changed.
    fn look_around(&mut self, now: Duration) -> bool {
        if !self.is_wanted() || self.looks_at > now {
            return false;
        }
        self.looks_at = now + LOOK;
        let was_working = self.is_working();
        self.has_rival = self.parts.has_rival();
        if self.call_needs_memory || self.parts.is_short_of_memory() {
            (self.is_paused, self.calm_since) = (true, None);
        } else if self.is_paused {
            let since = *self.calm_since.get_or_insert(now);
            self.is_paused = now < since + CALM;
        }
        was_working != self.is_working()
    }

    fn leave(&mut self) {
        let step = self.tab.leave();
        self.learn(step.learned);
        (self.around, self.place, self.preface, self.ready_at) = (None, None, None, None);
        for asking in self.asking.drain(..).filter(|asking| asking.step == Asked::Runs) {
            self.parts.stop(asking.question.id);
        }
        self.stop_getting_ready();
        self.show();
    }

    fn stop_getting_ready(&mut self) {
        if std::mem::take(&mut self.is_getting_ready) {
            self.parts.stop(READY);
        }
    }

    pub fn hear(&mut self, input: Input, now: Duration) {
        match input {
            Input::Settings(settings) => {
                let old = std::mem::replace(&mut self.settings, *settings);
                let new = &self.settings;
                self.preface = None;
                let asks_for_it = new.prompt.clipboard && !old.prompt.clipboard;
                if old.servers != new.servers {
                    self.parts.use_servers(new.servers.clone());
                }
                if (old.is_on, &old.model, &old.rules) != (new.is_on, &new.model, &new.rules) {
                    self.looks_at = now;
                    self.look_around(now);
                    self.follow();
                }
                if asks_for_it && self.is_working() {
                    // The owner wants to know now whether that works.
                    self.clipboard();
                }
            }
            Input::CallNeedsMemory(needs) => {
                (self.call_needs_memory, self.looks_at) = (needs, now);
            }
            // A look that was on its way when Tab was turned off.
            Input::Seen(_) if !self.is_working() => {}
            Input::Seen(seen) => self.see(seen, now),
            Input::Pressed(key) => self.press(key, now),
            Input::Written { result, key } => self.written(result, key),
            Input::Answer { ask: READY, piece } => self.is_getting_ready &= piece.is_some(),
            Input::Answer { ask, piece } => self.answer(ask, piece, now),
            Input::Words { half, words } => {
                let theirs = |asking: &&mut Asking| asking.question.half_word.as_ref() == Some(&half);
                self.asking.iter_mut().filter(theirs).for_each(|asking| asking.words.clone_from(&words));
            }
            Input::Remember => self.remember(),
            Input::Forget => self.forget(),
            Input::Tick | Input::Quit => {}
        }
        if self.look_around(now) {
            self.follow();
        }
        self.go_on(now);
        self.show();
        self.tell();
    }

    /// Says what Tab does now, for the menu.
    fn tell(&mut self) {
        let doing = match () {
            () if self.settings.model.is_none() => Now::NoModel,
            () if self.has_rival => Now::StenoTab,
            () if self.is_paused => Now::Paused,
            () => Now::Ready,
        };
        if self.settings.is_on && self.told.replace(doing) != Some(doing) {
            self.parts.tell(Update::Doing(doing));
        }
    }

    fn see(&mut self, seen: Seen, now: Duration) {
        let time = self.parts.time();
        if let Some(app) = seen.app.filter(|app| self.front.as_ref() != Some(&app.id)) {
            self.front = Some(app.id.clone());
            self.parts.tell(Update::Front(app));
        }
        let step = match seen.what {
            What::Nothing => {
                self.around = None;
                self.tab.read_failed(time)
            }
            What::Elsewhere => return self.leave(),
            What::Field { focus, around } => {
                self.around = Some(around);
                let is_new = self.place.as_ref().is_none_or(|(id, _)| *id != focus.id);
                if is_new {
                    self.preface = None;
                    self.stop_getting_ready();
                }
                self.place = Some((focus.id.clone(), focus.place.clone()));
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
            && let (Some((_, place)), Some(model), Some(around)) =
                (self.place.clone(), self.settings.model.clone(), &self.around)
        {
            let (before, after) = (around.before.clone(), around.after.clone());
            let prompt = self.prompt(&place, &before, &after);
            self.is_getting_ready = true;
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
        // What it read until now stays, and the question goes on from there.
        self.stop_getting_ready();
        let prompt = self.prompt(&place, &before, &after);
        self.parts.ask(id, model, prompt, MAX_TOKENS);
    }

    fn prompt(&mut self, place: &Place, before: &str, after: &str) -> String {
        let settings = self.settings.prompt.clone();
        let clipboard = if settings.clipboard { self.clipboard() } else { String::new() };
        let time = self.parts.time();
        let preface = self.preface.get_or_insert_with(|| {
            let recent = if settings.recent { recent(&self.passages, place, time) } else { Vec::new() };
            let latest = self.passages.iter().rev().take(LATEST).map(|passage| passage.text.as_str());
            let voice = settings.voice.then(|| describe_voice(latest)).flatten().unwrap_or_default();
            Preface { recent: recent.into_iter().cloned().collect(), voice }
        });
        let context = Context {
            place: place.clone(),
            clipboard: &clipboard,
            recent: preface.recent.iter().collect(),
            voice: &preface.voice,
            ..Context::default()
        };
        prompt(&settings, &context, before, after)
    }

    fn clipboard(&mut self) -> String {
        let text = self.parts.clipboard();
        if self.is_clipboard_closed.replace(text.is_err()) != Some(text.is_err()) {
            self.parts.tell(Update::ClipboardClosed(text.is_err()));
        }
        text.unwrap_or_default().unwrap_or_default()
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
        let field = self.place.as_ref().map(|(id, _)| id.clone());
        let Some((taken, field)) = taken.zip(field) else { return self.parts.give_back(key) };
        self.writing += 1;
        self.parts.write(taken.text, field, key);
        self.take(Step { ask: taken.ask, learned: Vec::new() }, now);
    }

    fn written(&mut self, result: Insertion, key: KeyPress) {
        self.writing = self.writing.saturating_sub(1);
        if result != Insertion::Confirmed {
            self.tab.write_failed();
            // A look can have shown the text, but nobody is sure that it came from this.
            let is_taken = |learned: &Learned| matches!(learned, Learned::Suggestion(it) if it.how == How::Taken);
            self.held.retain(|learned| !is_taken(learned));
        }
        // Nobody knows whether an uncertain text is there, and then a key on top of it could be one too many.
        if matches!(result, Insertion::Refused(_)) {
            self.parts.give_back(key);
        }
        if self.writing == 0 {
            let held = std::mem::take(&mut self.held);
            self.learn(held);
        }
        self.parts.look();
    }

    fn show(&mut self) {
        let text = self.around.is_some().then(|| self.tab.suggestion()).flatten();
        // The place can move while the text stays, so it is shown again after every look.
        let shown = text.zip(self.around.as_ref()).map(|(text, around)| (text.to_owned(), around.clone()));
        if shown.is_some() || self.is_shown {
            self.is_shown = shown.is_some();
            self.parts.show(shown);
        }
    }

    /// Keeps what the owner lets Tab learn from.
    fn learn(&mut self, learned: Vec<Learned>) {
        if self.writing > 0 {
            return self.held.extend(learned);
        }
        let mut is_new = false;
        for learned in learned {
            let is_allowed = match &learned {
                Learned::Wrote(_) => self.settings.learns_typing,
                Learned::Suggestion(_) => self.settings.learns_suggestions,
            };
            let passages = learned.passages();
            // An app that was turned off a moment ago counts too.
            let in_app = |last: &&Passage| last.place.app.as_ref().is_none_or(|app| self.settings.rules.allow(app));
            let Some(last) = passages.last().filter(|_| is_allowed).filter(in_app) else { continue };
            // What can't be deleted later may not be remembered either.
            if let Err(error) = self.store.add_learned(moment(last.at), &learned) {
                self.log.write(&format!("something to learn from isn't kept: {error}"));
                continue;
            }
            self.know(passages);
            is_new = true;
        }
        if is_new {
            self.parts.tell(Update::Learned(self.passages.len()));
        }
    }

    fn know(&mut self, passages: Vec<Passage>) {
        passages.iter().for_each(|passage| self.tab.words.learn(passage));
        self.passages.extend(passages);
    }

    /// Learns again from everything in the store, and from nothing else.
    fn remember(&mut self) {
        self.passages.clear();
        self.preface = None;
        self.tab.words = Default::default();
        match self.store.learned::<Learned>() {
            Ok(all) => all.into_iter().for_each(|(_, learned)| self.know(learned.passages())),
            Err(error) => self.log.write(&format!("what Tab learned can't be read: {error}")),
        }
        self.parts.tell(Update::Learned(self.passages.len()));
    }

    /// Nothing of it stays: not on the disk, not here, and not in the model, which remembers what it read last.
    fn forget(&mut self) {
        self.held.clear();
        let step = self.tab.leave();
        drop(step);
        self.leave();
        self.parts.unload();
        if let Err(error) = self.store.delete_all_learned() {
            self.log.write(&format!("what Tab learned isn't deleted: {error}"));
        }
        self.remember();
        self.parts.look();
    }
}

fn moment(time: f64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs_f64(time.max(0.))
}
