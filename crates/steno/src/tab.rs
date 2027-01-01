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

pub use parts::{KeyPress, Parts, Pressed, Seen, Settings, Update, What};

use crate::{engine::Log, state::Now};
use std::{
    collections::VecDeque,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant, SystemTime},
};
use steno_mac::{Around, Destination, Insertion, Line, Take};
use steno_store::{Error, Store, Written};
use steno_tab::{
    Context, Field, How, Kind, Learned, MAX_TOKENS, PAUSE, Passage, Place, Question, Step, Style, Tab, WordModel,
    around, clean, names, prompt, recent,
};

/// The question that only gets the model ready. Its answer goes nowhere.
const READY: u64 = u64::MAX;
/// How many of the latest texts are in memory. More of them hardly change what is suggested.
const MOST: usize = 5_000;
/// An accepted text that is deleted within this many seconds was a mistake.
const UNDONE: f64 = 5.;
/// A key waits no longer than this for the write and the look before it, and then nothing shows and the keys are free.
const HANGS: Duration = Duration::from_millis(500);
/// How often it looks whether there is memory, and whether StenoTab runs.
const LOOK: Duration = Duration::from_secs(2);
/// Tab only comes back when nobody needed its memory for this long. Its own model leaving can be what made room.
const CALM: Duration = Duration::from_secs(30);

/// Without a letter for this long, the owner pauses. The model reads new text from the window then, because that takes it half a
/// second, and the next suggestion would wait for it.
const PAUSES: Duration = Duration::from_millis(700);
/// The first letter after so long begins something new.
const RESTS: Duration = Duration::from_secs(3);
/// What was read from the window so long ago can be old by then. The model reads for half a second after every look.
const OLD: Duration = Duration::from_secs(30);

/// Everything that the Engine of Tab hears about. `P` is a place with the cursor, which only the Mac knows how to use.
pub enum Input<P = Destination> {
    Settings(Box<Settings>),
    /// A Call needs the memory, or doesn't any more.
    CallNeedsMemory(bool),
    Seen(Seen<P>),
    Pressed(Pressed),
    /// The text in the window around the field with this name.
    Window {
        field: String,
        lines: Vec<Line>,
    },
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
    /// What was too old is deleted from the store.
    Cleared,
    /// What the owner wrote with StenoTab, and the number of the import.
    BringOver(Vec<Written>, u64),
    /// The owner wants to see the words that it learned. The answer has the same number.
    ShowWords(u64),
    /// Deletes everything that it learned.
    Forget,
    Tick,
    Quit,
}

/// Everything that takes time carries a number, and nobody listens to an old one: a look has its own, and a suggestion
/// and the key that takes it have the one of the text that they are for.
pub struct Tabs<P: Parts> {
    parts: P,
    store: Store,
    settings: Settings,
    log: Log,
    tab: Tab,
    /// What was learned lately, the oldest first, and only in apps where Tab may work.
    passages: Vec<Passage>,
    /// How much there is in the store.
    count: usize,
    /// Accepted texts that the owner can still undo.
    taken: Vec<Passage>,
    /// The whole text of the field, from the last time that there was any.
    text: String,

    /// Looks from before this one don't count. They began before a change of the settings, or before a write was over.
    since: u64,
    /// Goes up when the field holds something else than Tab expects.
    turn: u64,
    around: Option<Box<Around>>,
    /// Where the cursor is, for one write.
    spot: Option<P::Place>,
    /// The only write that is out. No other one begins, and no look counts, before it is certain how that went.
    writing: Option<Writing>,
    /// Keys that wait for it and for the look after it, and until when.
    pressed: VecDeque<KeyPress>,
    waits_until: Option<Duration>,
    /// The suggestion isn't for what is in the field now, or nobody knows. The next look tells.
    is_hidden: bool,

    /// The place of the field with the cursor, and its name.
    place: Option<(String, Place)>,
    /// What the model gets to know before the text in this field. It stays the same for as long as the cursor is there,
    /// because the model only has to read again what comes after the first difference.
    preface: Option<Preface>,
    window: Window,
    asking: Vec<Asking>,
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
}

/// What stands around the field with the cursor. It is only ever in memory, and goes when the cursor does.
#[derive(Default)]
struct Window {
    /// What the model has.
    text: String,
    /// What it gets at the next pause.
    new: Option<String>,
    /// When it was looked at last. `None` when what was there is gone by now.
    looked_at: Option<Duration>,
    typed_at: Option<Duration>,
}

/// A text on its way into a field.
struct Writing {
    field: String,
    /// What is in the field without it and with it.
    texts: [Field; 2],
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
    /// The field is read once more with this look, so that no letter for a password gets to the model.
    Looks(u64),
    Runs,
}

impl<P: Parts> Tabs<P> {
    pub fn new(parts: P, store: Store, settings: Settings, log: Log) -> Self {
        let mut tab = Tab::default();
        tab.reads_only = true;
        tab.lists = settings.lists.clone();
        Self {
            parts,
            store,
            settings,
            log,
            tab,
            passages: Vec::new(),
            count: 0,
            taken: Vec::new(),
            text: String::new(),
            since: 0,
            turn: 0,
            around: None,
            spot: None,
            writing: None,
            pressed: VecDeque::new(),
            waits_until: None,
            is_hidden: false,
            place: None,
            preface: None,
            window: Window::default(),
            asking: Vec::new(),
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
        self.look_around(now);
        self.follow();
        self.tell();
    }

    /// Runs until [`Input::Quit`].
    pub fn run(mut self, inbox: &Receiver<Input<P::Place>>) {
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
        waits
            .chain(self.waits_until)
            .chain(self.window.pauses_at())
            .chain(self.is_wanted().then_some(self.looks_at))
            .min()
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
        self.since = self.parts.follow(rules);
        if is_off {
            self.leave();
            self.parts.unload();
        }
        self.remember();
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

    /// The cursor went away, so what was written there is done.
    fn leave(&mut self) {
        let step = self.tab.leave();
        self.learn(step.learned);
        self.keep_taken(f64::INFINITY);
        self.let_go();
    }

    /// Forgets the field with the cursor, and everything that is on its way because of it.
    fn let_go(&mut self) {
        drop(self.tab.leave());
        self.taken.clear();
        self.text.clear();
        (self.around, self.spot, self.place, self.preface) = (None, None, None, None);
        (self.window, self.tab.names) = (Window::default(), Vec::new());
        self.turn += 1;
        self.parts.call_off();
        for asking in self.asking.drain(..).filter(|asking| asking.step == Asked::Runs) {
            self.parts.stop(asking.question.id);
        }
        self.parts.stop(READY);
    }

    pub fn hear(&mut self, input: Input<P::Place>, now: Duration) {
        match input {
            Input::Settings(settings) => self.set(*settings, now),
            Input::CallNeedsMemory(needs) => {
                (self.call_needs_memory, self.looks_at) = (needs, now);
            }
            Input::Seen(seen) if seen.number < self.since || !self.is_working() => {}
            Input::Seen(seen) => self.see(seen, now),
            Input::Window { field, lines } => self.see_window(&field, &lines),
            Input::Pressed(pressed) => self.pressed.extend(pressed.take()),
            Input::Written { result, key } => self.written(result, key),
            Input::Answer { ask, piece } => self.answer(ask, piece, now),
            Input::Words { half, words } => {
                let theirs = |asking: &&mut Asking| asking.question.half_word.as_ref() == Some(&half);
                self.asking.iter_mut().filter(theirs).for_each(|asking| asking.words.clone_from(&words));
            }
            // It looks at every start, and mostly nothing was too old.
            Input::Cleared if self.store.count_learned().is_ok_and(|count| count == self.count) => {}
            Input::Cleared => self.start_over(),
            Input::BringOver(texts, import) => self.bring_over(texts, import),
            Input::ShowWords(number) => self.show_words(number),
            Input::Forget => self.forget(),
            Input::Tick | Input::Quit => {}
        }
        if self.look_around(now) {
            self.follow();
        }
        if self.waits_until.take_if(|until| *until <= now).is_some() {
            // Nobody who pressed a key so long ago still means this place.
            self.pressed.clear();
            self.is_hidden = true;
        }
        self.write(now);
        self.go_on(now);
        self.read_window(now);
        self.show();
        self.tell();
    }

    fn set(&mut self, new: Settings, now: Duration) {
        let old = std::mem::replace(&mut self.settings, new);
        let new = &self.settings;
        self.tab.lists = new.lists.clone();
        let asks_for_it = new.prompt.clipboard && !old.prompt.clipboard;
        if old.servers != new.servers {
            self.parts.use_servers(new.servers.clone());
        }
        let is_other_place = (old.is_on, &old.model, &old.rules) != (new.is_on, &new.model, &new.rules);
        // What was open began under the old settings, and nobody knows whether it is allowed by the new ones.
        self.let_go();
        if is_other_place {
            self.parts.unload();
            self.looks_at = now;
            self.look_around(now);
            self.follow();
        } else if self.is_working() {
            self.since = self.parts.look();
        }
        if old.removed_words != self.settings.removed_words {
            self.start_over();
        }
        if asks_for_it && self.is_working() {
            // The owner wants to know now whether that works.
            self.clipboard();
        }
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

    fn see(&mut self, seen: Seen<P::Place>, now: Duration) {
        let time = self.parts.time();
        if let Some(app) = seen.app.filter(|app| self.front.as_ref() != Some(&app.id)) {
            self.front = Some(app.id.clone());
            self.parts.tell(Update::Front(app));
        }
        let (focus, around, place) = match seen.what {
            What::Elsewhere => return self.leave(),
            What::Nothing => {
                self.turn += 1;
                (self.around, self.spot) = (None, None);
                let step = self.tab.read_failed(time);
                return self.take(step, now);
            }
            What::Field { focus, around, place } => (focus, around, place),
        };
        if let Some(writing) = &mut self.writing {
            if writing.field != focus.id || !writing.texts.contains(&focus.field) {
                self.is_hidden = true;
                self.turn += 1;
                self.parts.call_off();
            }
            return;
        }
        let is_new = self.place.as_ref().is_none_or(|(id, _)| *id != focus.id);
        if is_new {
            self.leave();
        }
        let old = self.tab.focus().map(|old| &old.field);
        // A field that is emptied all at once was sent, and the answer to that isn't in what was read.
        let is_over = old.is_some_and(|old| !old.text().trim().is_empty()) && focus.field.text().trim().is_empty();
        if old.is_none_or(|old| *old != focus.field) {
            self.turn += 1;
        }
        let is_typed = old.is_some_and(|old| *old != focus.field);
        self.look_around_at(now, is_new, is_typed, is_over);
        (self.around, self.spot) = (Some(around), Some(place));
        (self.waits_until, self.is_hidden) = (None, false);
        self.place = Some((focus.id.clone(), focus.place.clone()));
        let text = focus.field.text();
        let step = self.tab.read(*focus, time);
        // A question gets the model ready as well.
        let gets_ready = is_new && step.ask.is_none();
        self.take(step, now);
        if gets_ready {
            self.get_ready();
        }
        // A field that is emptied all at once was sent.
        let is_sent = text.trim().is_empty();
        if !is_sent {
            self.text = text;
        }
        self.keep_taken(if is_sent { f64::INFINITY } else { time - UNDONE });
        // This was the last look before these go out, unless the field said something else.
        for index in 0..self.asking.len() {
            let asking = &self.asking[index];
            if matches!(asking.step, Asked::Looks(number) if number <= seen.number)
                && self.tab.wants(asking.question.id)
            {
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
        if self.asking.iter().any(|asking| is_due(&asking.step)) {
            let number = self.parts.look();
            self.asking.iter_mut().filter(|asking| is_due(&asking.step)).for_each(|asking| {
                asking.step = Asked::Looks(number);
            });
        }
    }

    /// The model reads everything that comes before the text now. That takes longer than typing a word, so it can't wait for
    /// one.
    fn get_ready(&mut self) {
        let (Some((_, place)), Some(model), Some(around)) =
            (self.place.clone(), self.settings.model.clone(), &self.around)
        else {
            return;
        };
        let (before, after) = (around.before.clone(), around.after.clone());
        let prompt = self.prompt(&place, &before, &after);
        self.parts.ask(READY, model, prompt, 1);
    }

    /// Looks at the window when the cursor comes to a field, and when the owner begins to type again after a while.
    fn look_around_at(&mut self, now: Duration, is_new: bool, is_typed: bool, is_sent: bool) {
        let window = &mut self.window;
        let rested = is_typed && window.typed_at.is_none_or(|at| at + RESTS <= now);
        let is_old = window.looked_at.is_none_or(|at| at + OLD <= now);
        if is_typed {
            window.typed_at = Some(now);
        }
        if is_sent {
            window.looked_at = None;
        } else if self.settings.prompt.screen && (is_new || rested && is_old) {
            window.looked_at = Some(now);
            self.parts.look_around();
        }
    }

    fn see_window(&mut self, field: &str, lines: &[Line]) {
        if !self.settings.prompt.screen || self.place.as_ref().is_none_or(|(id, _)| id != field) {
            return;
        }
        let lines: Vec<_> = lines.iter().map(|line| (line.text.clone(), line.distance)).collect();
        let text = around(&lines, &self.tab.focus().map(|focus| focus.field.text()).unwrap_or_default());
        self.tab.names = names(&text);
        self.window.new = Some(text).filter(|text| *text != self.window.text);
    }

    /// Lets the model read it while the owner pauses.
    fn read_window(&mut self, now: Duration) {
        if self.window.pauses_at().is_some_and(|at| at <= now)
            && let Some(text) = self.window.new.take()
        {
            self.window.text = text;
            // It still reads the text without this, right after the cursor came.
            self.parts.stop(READY);
            self.get_ready();
        }
    }

    fn ask(&mut self, index: usize) {
        let Some(model) = self.settings.model.clone() else { return };
        let Asking { question, place, .. } = &self.asking[index];
        let (id, place) = (question.id, place.clone());
        let (before, after) = (question.before.clone(), question.after.clone());
        self.asking[index].step = Asked::Runs;
        // What it read until now stays, and the question goes on from there.
        self.parts.stop(READY);
        let prompt = self.prompt(&place, &before, &after);
        self.parts.ask(id, model, prompt, MAX_TOKENS);
    }

    fn prompt(&mut self, place: &Place, before: &str, after: &str) -> String {
        let settings = self.settings.prompt.clone();
        let clipboard = if settings.clipboard { self.clipboard() } else { String::new() };
        let time = self.parts.time();
        let preface = self.preface.get_or_insert_with(|| {
            let recent = if settings.recent { recent(&self.passages, place, time) } else { Vec::new() };
            Preface { recent: recent.into_iter().cloned().collect() }
        });
        let context = Context {
            place: place.clone(),
            screen: &self.window.text,
            clipboard: &clipboard,
            recent: preface.recent.iter().collect(),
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

    /// Writes for the next key, once it is certain how the last one went and where the cursor is now. A key that was for
    /// another text goes back to the app.
    fn write(&mut self, now: Duration) {
        let time = self.parts.time();
        while let Some(key) = self.pressed.pop_front() {
            let is_for_this = key.number == self.turn && self.around.is_some() && !self.is_hidden;
            let focus = self.tab.focus().filter(|_| is_for_this && !key.text.is_empty());
            let Some((field, old)) = focus.map(|focus| (focus.id.clone(), focus.field.clone())) else {
                self.parts.give_back(key);
                continue;
            };
            // A write uses the place up, and the look after it brings the next one.
            let Some(place) = self.spot.take() else { return self.pressed.push_front(key) };
            let Some(taken) = self.tab.take_shown(&key.text, key.take == Take::All, time) else {
                // A key before it took those words. It was pressed for them, and a Tab that comes now would go to another
                // field, so nobody gets it.
                self.spot = Some(place);
                continue;
            };
            self.waits_until = Some(now + HANGS);
            // Somebody quick pressed the next one while this word still showed.
            self.pressed.retain_mut(|key| match key.text.strip_prefix(&taken.text) {
                Some(rest) => {
                    key.text = rest.into();
                    !key.text.is_empty()
                }
                None => true,
            });
            let new = self.tab.focus().map_or_else(|| old.clone(), |focus| focus.field.clone());
            self.writing = Some(Writing { field, texts: [old, new] });
            self.parts.write(taken.text, place, key);
            self.take(Step { ask: taken.ask, learned: Vec::new() }, now);
        }
    }

    fn written(&mut self, result: Insertion, key: KeyPress) {
        let Some(writing) = self.writing.take() else { return };
        if result != Insertion::Confirmed {
            self.turn += 1;
        }
        match result {
            Insertion::Confirmed => self.tab.write_confirmed(),
            Insertion::Refused(_) => {
                self.tab.write_failed();
                self.parts.give_back(key);
            }
            // A key on top of a text that is there could be one too many.
            Insertion::Uncertain => {
                let step = self.tab.write_unsure(&writing.field);
                self.learn(step.learned);
            }
        }
        self.since = self.parts.look();
    }

    fn show(&mut self) {
        let around = self.around.as_ref().filter(|_| !self.is_hidden);
        // The place can move while the text stays, so it is shown again after every look.
        let shown = self.tab.suggestion().zip(around).map(|(text, around)| (text.to_owned(), around.clone()));
        if shown.is_some() || self.is_shown {
            self.is_shown = shown.is_some();
            self.parts.show(shown, self.turn);
        }
    }

    /// Keeps what the owner lets Tab learn from.
    fn learn(&mut self, learned: Vec<Learned>) {
        for learned in learned {
            let learned = match learned {
                Learned::Suggestion(passage) if passage.how == How::Taken => {
                    self.taken.push(passage);
                    continue;
                }
                // It only takes the accepted text away. Nobody typed that.
                Learned::Suggestion(passage) if passage.how == How::Undone => {
                    self.taken.pop_if(|last| last.text == passage.text);
                    continue;
                }
                Learned::Suggestion(passage) => Learned::Suggestion(passage),
                Learned::Wrote(episode) => Learned::Wrote(episode.only_typed()),
            };
            if self.settings.learns_typing {
                self.keep(&learned);
            }
        }
    }

    /// Keeps the texts that were accepted before this moment and are still there.
    fn keep_taken(&mut self, before: f64) {
        let count = self.taken.partition_point(|passage| passage.at <= before);
        for passage in self.taken.drain(..count).collect::<Vec<_>>() {
            let is_there = self.text.contains(&[passage.before.as_str(), &passage.text].concat());
            if is_there && self.settings.learns_suggestions {
                self.keep(&Learned::Suggestion(passage));
            }
        }
    }

    fn keep(&mut self, learned: &Learned) {
        let passages = self.allowed(learned);
        let Some(last) = passages.last() else { return };
        // What can't be deleted later may not be remembered either.
        if let Err(error) = self.store.add_learned(moment(last.at), learned) {
            return self.log.write(&format!("something to learn from isn't kept: {error}"));
        }
        self.know(passages);
        self.count += 1;
        self.parts.tell(Update::Learned(self.count));
        if self.passages.len() > 2 * MOST {
            self.remember();
        }
    }

    /// What there is to learn, unless it is from a private browser window or the owner keeps Tab out of the app.
    fn allowed(&self, learned: &Learned) -> Vec<Passage> {
        let mut passages = learned.passages();
        passages.retain(|Passage { place, .. }| {
            !place.is_private && place.app.as_ref().is_some_and(|app| self.settings.rules.allow(app))
        });
        passages
    }

    fn know(&mut self, passages: Vec<Passage>) {
        passages.iter().for_each(|passage| self.tab.words.learn(passage));
        self.passages.extend(passages.into_iter().filter(|passage| !self.tab.words.is_removed(passage)));
    }

    /// Learns again from the last things in the store, and from nothing else. While Tab doesn't work, it knows nothing.
    fn remember(&mut self) {
        self.passages = Vec::new();
        self.preface = None;
        self.tab.words = WordModel::without(&self.settings.removed_words);
        let read = || Ok((self.store.count_learned()?, self.store.last_learned::<Learned>(MOST)?));
        let (count, all) =
            match if self.is_working() { read() } else { self.store.count_learned().map(|it| (it, vec![])) } {
                Ok(all) => all,
                Err(error) => return self.log.write(&format!("what Tab learned can't be read: {error}")),
            };
        let mut passages: Vec<_> = all.iter().flat_map(|(_, learned)| self.allowed(learned)).collect();
        passages.drain(..passages.len().saturating_sub(MOST));
        self.know(passages);
        self.count = count;
        self.parts.tell(Update::Learned(count));
    }

    /// Reads them from the store, because Tab knows none while it doesn't work.
    fn show_words(&mut self, number: u64) {
        let all = match self.store.last_learned::<Learned>(MOST) {
            Ok(all) => all,
            Err(error) => return self.log.write(&format!("the words that Tab learned can't be read: {error}")),
        };
        let mut words = WordModel::without(&self.settings.removed_words);
        all.iter().flat_map(|(_, learned)| self.allowed(learned)).for_each(|passage| words.learn(&passage));
        self.parts.tell(Update::Words(number, words.vocabulary().into_iter().map(|word| word.text).collect()));
    }

    /// Keeps all of it or nothing. What is there already doesn't come twice.
    fn bring_over(&mut self, texts: Vec<Written>, import: u64) {
        let seconds = |at: SystemTime| at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        let learned = texts.into_iter().filter_map(|text| {
            let at = text.parts.last()?.at;
            let kind = kind_in_stenotab(text.kind.as_deref());
            let place = Place { app: text.app, app_name: None, website: text.website, kind, is_private: false };
            let parts = text.parts.into_iter().map(|part| (part.before, part.text, seconds(part.at))).collect();
            let learned = Learned::from_before(text.is_typed, parts, place)?;
            (!self.allowed(&learned).is_empty()).then_some((at, learned))
        });
        let learned: Vec<_> = learned.collect();
        let result = self.store.add_all_learned(learned);
        if result.is_ok() {
            self.remember();
        }
        self.parts.tell(Update::BroughtOver(result, import));
    }

    /// Something that it learned is gone from the disk, so nothing of it may stay: not here, not on its way, and not in
    /// the model, which remembers what it read last.
    fn start_over(&mut self) {
        self.let_go();
        self.parts.unload();
        self.remember();
        self.since = self.parts.look();
    }

    fn forget(&mut self) {
        match self.store.delete_all_learned() {
            // The app empties that log in a minute.
            Ok(()) | Err(Error::StillInLog) => {}
            Err(error) => self.parts.tell(Update::NotDeleted(error)),
        }
        self.start_over();
    }
}

impl Window {
    /// The end of the pause that the new text waits for.
    fn pauses_at(&self) -> Option<Duration> {
        self.new.as_ref().map(|_| self.typed_at.map_or(Duration::ZERO, |at| at + PAUSES))
    }
}

/// StenoTab wrote its guess in words. The rest of those only repeats what macOS calls the field.
fn kind_in_stenotab(kind: Option<&str>) -> Kind {
    match kind {
        Some("comment") => Kind::Comment,
        Some("reply") => Kind::Reply,
        Some("message") => Kind::Message,
        Some("search") => Kind::Search,
        Some("email") => Kind::Email,
        Some("post") => Kind::Post,
        Some("document" | "multi-line text area") => Kind::Document,
        Some("code") => Kind::Code,
        _ => Kind::Text,
    }
}

fn moment(time: f64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs_f64(time.max(0.))
}
