//! What Talk does, from the key press to the text at the cursor.
//!
//! [`Talk`] hears events and answers with actions. It has no clock: every event comes with the time since some fixed
//! moment, and [`wake_at`](Talk::wake_at) says when it wants to hear [`Event::Tick`] at the latest.
//!
//! Live words are only for the bar. What gets written comes from the sound between two pauses, once that is finished,
//! because a speech model makes fewer mistakes with that and takes the dictionary. Each piece is cleaned at once, so
//! at the release only the last one is left.

mod cutter;
mod draft;
mod field;

use std::time::Duration;

pub use cutter::Cutter;
pub use draft::Draft;
pub use field::{changes, fit};

use crate::{transcript::Token, word_lists::WordLists};

/// A press that is shorter is a tap.
const TAP: Duration = Duration::from_millis(300);
/// How long after a tap the second press may come.
const TWICE: Duration = Duration::from_millis(400);
/// The bar waits this long, so that a tap doesn't make it flash.
const SHOW_AFTER: Duration = Duration::from_millis(150);
/// How long the model may go on cleaning once everything is heard. After this the rest goes in as it was heard.
const CLEANING: Duration = Duration::from_millis(2_500);
/// Somebody forgot that it was on.
const LONGEST: Duration = Duration::from_secs(60 * 60);
/// After this long without a dictation, the speech model leaves memory.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// Below this, hearing nothing is no surprise.
const WORTH_TELLING: Duration = Duration::from_secs(1);
/// The bar shows the end of what was said, in bytes. It has room for less.
const SHOWN: usize = 400;

/// Names a dictation. The caller gives it.
pub type Id = u64;

/// What happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Event<'a> {
    /// The key went down, with what the owner set for the app in front.
    Pressed(Press),
    Released,
    /// The owner throws the dictation away.
    Escaped,
    /// New sound was recorded.
    Sound(&'a [f32]),
    /// All sound until the release has come, of the recording with this number.
    Stopped(u32),
    /// Live words, new and final.
    Live(Vec<Token>),
    /// The live words start afresh here, after a pause or after a crash. Words from this moment on come again.
    LiveAfresh(u64),
    /// No more live words come.
    LiveEnded,
    /// The microphone delivers nothing, or something again.
    Deaf(bool),
    /// A finished piece as text, or `None` when that failed.
    Heard {
        id: Id,
        piece: usize,
        text: Option<String>,
    },
    /// The model's answer, or `None` when it had none.
    Cleaned {
        ask: u64,
        answer: Option<String>,
    },
    /// Where the cursor was, or why there is no place to write.
    Place {
        id: Id,
        place: Result<Around, Why>,
    },
    /// How writing ended.
    Written {
        id: Id,
        result: Result<(), Why>,
    },
    /// Something is wrong that the owner should know.
    Trouble(Notice),
    /// The recording couldn't start.
    NoSound(Notice),
    /// The owner made this change for the second time.
    Noticed {
        from: String,
        to: String,
    },
    /// The owner closed the bar, or answered its question.
    Closed,
    /// Talk was turned on, so the first dictation doesn't have to wait for the model.
    TurnedOn,
    TurnedOff,
    Tick,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Press {
    /// Names the dictation, in case this press starts one.
    pub id: Id,
    pub lists: WordLists,
    /// Whether a model cleans it.
    pub cleans: bool,
}

/// The text right beside the cursor, as far as the app tells.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Around {
    pub before: String,
    pub after: String,
}

/// Why a text wasn't written, or may not be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    NoField,
    NoPermission,
    Password,
    /// The app, the field or the cursor isn't the same any more.
    Moved,
    /// The owner held a key such as Option, so nothing was written.
    KeysHeld,
    /// macOS or the app didn't let Steno.
    Refused,
    /// It may be there. Writing it again could put it there twice.
    Unsure,
    /// A part of the sound didn't become text.
    Incomplete,
}

/// A short message in the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    HeardNothing,
    /// The sound is kept, and becomes text at the next start.
    NoText,
    NoMicrophonePermission,
    NoMicrophone,
    ModelNotThere,
    SpeechBroken,
    /// The disk is full, so the sound of this dictation isn't kept.
    DiskFull,
    /// The database can't be opened, so nothing is kept.
    NothingKept,
}

/// What the bar shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Bar {
    Listening {
        words: String,
        is_deaf: bool,
    },
    Finishing {
        words: String,
    },
    Done,
    NotWritten {
        why: Why,
        text: String,
    },
    Notice(Notice),
    /// Whether to always write `to` for `from`.
    Ask {
        from: String,
        to: String,
    },
}

/// What to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Put the speech model in memory, or take it out.
    Load,
    Unload,
    /// Record from the microphone, at the end of what this dictation has already. This recording has a number.
    Record {
        id: Id,
        recording: u32,
    },
    /// [`Event::Stopped`] comes after its last sound.
    StopRecording,
    /// Hear live words, from this moment on.
    Listen {
        id: Id,
        from: u64,
    },
    /// Give the last live words, and then [`Event::LiveEnded`].
    FinishLive,
    StopLive,
    /// Turn the sound between these moments into text, with the word lists.
    Transcribe {
        id: Id,
        piece: usize,
        from: u64,
        until: u64,
    },
    /// Ask the model for this text of the dictation, see [`Talk::draft`].
    Clean {
        ask: u64,
        piece: String,
    },
    StopCleaning {
        ask: u64,
    },
    /// Remember where the cursor is.
    FindPlace {
        id: Id,
    },
    /// Keep the text. Do this before anything that follows.
    Save {
        id: Id,
        raw: String,
        cleaned: String,
    },
    /// Write the text at the place of this dictation, once.
    Write {
        id: Id,
        text: String,
    },
    /// The text is in the field.
    Landed {
        ids: Vec<Id>,
        text: String,
    },
    /// Forget the dictation and its sound.
    Delete {
        id: Id,
    },
    /// Whether Escape throws something away now.
    Escape(bool),
    Show(Option<Bar>),
}

#[derive(Default)]
pub struct Talk {
    is_loaded: bool,
    last_used: Duration,
    recordings: u32,
    asks: u64,
    current: Option<Dictation>,
    /// The dictation that is being written now.
    writing: Option<(Vec<Id>, String)>,
    bar: Option<Bar>,
    /// When the bar goes away by itself.
    bar_until: Option<Duration>,
}

/// From the press until its text is on its way.
struct Dictation {
    id: Id,
    began: Duration,
    key: Key,
    /// The second press during the finish made it go on.
    goes_on: bool,
    is_shown: bool,
    recording: u32,
    is_recorded: bool,
    is_deaf: bool,
    cutter: Cutter,
    pieces: Vec<Piece>,
    /// How many of the pieces are in the draft.
    drafted: usize,
    draft: Draft,
    is_incomplete: bool,
    live: Vec<Token>,
    live_state: Live,
    place: Place,
    /// What the model has now.
    ask: Option<u64>,
    clean_until: Option<Duration>,
    /// Earlier text that couldn't be written because this one had begun, so it goes in front.
    carried: Option<(Vec<Id>, String)>,
    trouble: Option<Notice>,
}

#[derive(Clone, Copy, PartialEq)]
enum Key {
    Held {
        since: Duration,
    },
    /// It was a tap, and the second one may come until this moment.
    Tapped {
        until: Duration,
    },
    /// Goes on until the next press.
    HandsFree,
    Up,
}

#[derive(PartialEq)]
enum Live {
    On,
    Finishing,
    Ended,
}

struct Piece {
    from: u64,
    until: u64,
    text: Text,
}

enum Text {
    Waiting,
    Failed,
    Heard(String),
}

enum Place {
    /// An earlier text is still being written there.
    NotAsked,
    Asked,
    Known(Result<Around, Why>),
}

impl Dictation {
    fn live_words(&self, piece: &Piece) -> String {
        let is_inside = |token: &&Token| (piece.from..piece.until).contains(&token.start);
        self.live.iter().filter(is_inside).map(|token| token.text.as_str()).collect::<String>().trim().to_owned()
    }

    /// What was said so far, as well as it is known now.
    fn words(&self) -> String {
        let from = self.drafted.checked_sub(1).map_or(0, |last| self.pieces[last].until);
        let live: String =
            self.live.iter().filter(|token| token.start >= from).map(|token| token.text.as_str()).collect();
        let words = draft::join(self.draft.raw(), live.trim());
        let start = words.ceil_char_boundary(words.len().saturating_sub(SHOWN));
        words[start..].to_owned()
    }

    fn bar(&self) -> Bar {
        let words = self.words();
        if self.key == Key::Up { Bar::Finishing { words } } else { Bar::Listening { words, is_deaf: self.is_deaf } }
    }

    fn is_drafted(&self) -> bool {
        self.is_recorded && self.drafted == self.pieces.len()
    }
}

impl Talk {
    /// Whether a dictation is going on or still has to be written.
    pub fn is_busy(&self) -> bool {
        self.current.is_some() || self.writing.is_some()
    }

    /// The text of the dictation that is going on, for the prompt to its model.
    pub fn draft(&self) -> Option<&Draft> {
        self.current.as_ref().map(|dictation| &dictation.draft)
    }

    /// When to send [`Event::Tick`], unless something else happens before.
    pub fn wake_at(&self) -> Option<Duration> {
        let idle = (self.is_loaded && !self.is_busy()).then_some(self.last_used + IDLE);
        let bar = self.bar_until.filter(|_| self.bar.is_some());
        let dictation = self.current.as_ref().map(|dictation| {
            let is_tapped = matches!(dictation.key, Key::Tapped { .. });
            let show = (!dictation.is_shown && !is_tapped).then_some(dictation.began + SHOW_AFTER);
            let key = match dictation.key {
                Key::Tapped { until } => Some(until),
                Key::Held { .. } | Key::HandsFree => Some(dictation.began + LONGEST),
                Key::Up => None,
            };
            [show, key, dictation.clean_until].into_iter().flatten().min()
        });
        [idle, bar, dictation.flatten()].into_iter().flatten().min()
    }

    pub fn hear(&mut self, event: Event, now: Duration) -> Vec<Action> {
        let mut todo = Vec::new();
        match event {
            Event::Pressed(press) => self.pressed(press, now, &mut todo),
            Event::Released => self.released(now, &mut todo),
            Event::Escaped => self.throw_away(now, &mut todo),
            Event::NoSound(notice) => {
                self.throw_away(now, &mut todo);
                self.notice(notice, now, &mut todo);
            }
            Event::Trouble(notice) => match &mut self.current {
                Some(dictation) => dictation.trouble = Some(notice),
                None => self.notice(notice, now, &mut todo),
            },
            Event::Written { id, result } => self.written(id, result, now, &mut todo),
            Event::Noticed { from, to } => {
                if !self.is_busy() && matches!(self.bar, None | Some(Bar::Done)) {
                    self.show(Bar::Ask { from, to }, Some(now + Duration::from_secs(15)), &mut todo);
                }
            }
            Event::Closed => {
                if self.current.is_none() {
                    self.hide(&mut todo);
                }
            }
            Event::TurnedOn => self.load(now, &mut todo),
            Event::TurnedOff => {
                self.throw_away(now, &mut todo);
                self.unload(&mut todo);
            }
            Event::Tick => self.tick(now, &mut todo),
            event => {
                if let Some(dictation) = &mut self.current {
                    dictation.hear(event, &mut todo);
                }
            }
        }
        self.advance(now, &mut todo);
        todo
    }

    fn pressed(&mut self, press: Press, now: Duration, todo: &mut Vec<Action>) {
        self.load(now, todo);
        match &mut self.current {
            None => {}
            Some(dictation) => {
                match dictation.key {
                    Key::Held { .. } => {}
                    Key::Tapped { .. } => dictation.key = Key::HandsFree,
                    Key::HandsFree => dictation.let_go(todo),
                    // Its text isn't written yet, so what comes now belongs to it.
                    Key::Up => {
                        self.recordings += 1;
                        dictation.go_on(self.recordings, now, todo);
                    }
                }
                return;
            }
        }
        self.recordings += 1;
        // Nothing may come before the recording, because the first word is already on its way.
        todo.push(Action::Record { id: press.id, recording: self.recordings });
        let place = if self.writing.is_none() { Place::Asked } else { Place::NotAsked };
        if matches!(place, Place::Asked) {
            todo.push(Action::FindPlace { id: press.id });
        }
        todo.extend([Action::Listen { id: press.id, from: 0 }, Action::Escape(true)]);
        self.current = Some(Dictation {
            id: press.id,
            began: now,
            key: Key::Held { since: now },
            goes_on: false,
            is_shown: false,
            recording: self.recordings,
            is_recorded: false,
            is_deaf: false,
            cutter: Cutter::default(),
            pieces: Vec::new(),
            drafted: 0,
            draft: Draft::new(press.lists, press.cleans),
            is_incomplete: false,
            live: Vec::new(),
            live_state: Live::On,
            place,
            ask: None,
            clean_until: None,
            carried: None,
            trouble: None,
        });
    }

    fn released(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let Some(dictation) = &mut self.current else { return };
        if let Key::Held { since } = dictation.key {
            if now.saturating_sub(since) < TAP {
                dictation.key = Key::Tapped { until: now + TWICE };
            } else {
                dictation.let_go(todo);
            }
        }
    }

    fn throw_away(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let Some(dictation) = self.current.take() else { return };
        self.last_used = now;
        if !dictation.is_recorded {
            todo.push(Action::StopRecording);
        }
        if dictation.live_state != Live::Ended {
            todo.push(Action::StopLive);
        }
        if let Some(ask) = dictation.ask {
            todo.push(Action::StopCleaning { ask });
        }
        todo.extend([Action::Escape(false), Action::Delete { id: dictation.id }]);
        self.hide(todo);
    }

    fn tick(&mut self, now: Duration, todo: &mut Vec<Action>) {
        if self.bar_until.is_some_and(|until| until <= now) {
            self.hide(todo);
        }
        if let Some(dictation) = &mut self.current {
            match dictation.key {
                Key::Tapped { until } if until <= now => {
                    if !dictation.goes_on {
                        return self.throw_away(now, todo);
                    }
                    dictation.let_go(todo);
                }
                Key::Held { .. } | Key::HandsFree if dictation.began + LONGEST <= now => dictation.let_go(todo),
                _ => {}
            }
        } else if self.is_loaded && !self.is_busy() && self.last_used + IDLE <= now {
            self.unload(todo);
        }
    }

    fn load(&mut self, now: Duration, todo: &mut Vec<Action>) {
        self.last_used = now;
        if !std::mem::replace(&mut self.is_loaded, true) {
            todo.push(Action::Load);
        }
    }

    fn unload(&mut self, todo: &mut Vec<Action>) {
        if std::mem::take(&mut self.is_loaded) {
            todo.push(Action::Unload);
        }
    }

    /// Does whatever has become possible.
    fn advance(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let Some(dictation) = &mut self.current else { return };
        dictation.add_to_draft(todo);
        if dictation.clean_until.take_if(|until| *until <= now).is_some() {
            dictation.draft.stop_cleaning();
            if let Some(ask) = dictation.ask.take() {
                todo.push(Action::StopCleaning { ask });
            }
        }
        if dictation.ask.is_none()
            && let Some(piece) = dictation.draft.next_piece()
        {
            self.asks += 1;
            dictation.ask = Some(self.asks);
            todo.push(Action::Clean { ask: self.asks, piece: piece.to_owned() });
        }
        if dictation.is_drafted() {
            if dictation.live_state != Live::Ended {
                dictation.live_state = Live::Ended;
                todo.push(Action::StopLive);
            }
            if dictation.draft.is_clean() {
                return self.finish(now, todo);
            }
            dictation.clean_until.get_or_insert(now + CLEANING);
        }
        // After a tap it is only a dictation when the second one comes.
        dictation.is_shown |= dictation.began + SHOW_AFTER <= now && !matches!(dictation.key, Key::Tapped { .. });
        if dictation.is_shown {
            let bar = dictation.bar();
            self.show(bar, None, todo);
        }
    }

    /// Everything is heard and cleaned. The text is kept first, and then it goes to its place once that is known.
    fn finish(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let Some(dictation) = &mut self.current else { return };
        let text = dictation.draft.text();
        let is_empty = text.trim().is_empty();
        if is_empty && dictation.carried.is_none() {
            return self.finish_without_text(now, todo);
        }
        let around = match &dictation.place {
            Place::Known(place) => place.clone(),
            // It is a matter of tenths of a second.
            Place::Asked | Place::NotAsked => return,
        };
        let dictation = self.current.take().expect("it was there");
        self.last_used = now;
        todo.push(Action::Escape(false));
        if is_empty {
            todo.push(Action::Delete { id: dictation.id });
        } else {
            let raw = dictation.draft.raw().to_owned();
            todo.push(Action::Save { id: dictation.id, raw, cleaned: text.clone() });
        }
        let (mut ids, carried) = dictation.carried.unwrap_or_default();
        ids.push(dictation.id);
        let text = draft::join(&carried, &text);
        if let Some(notice) = dictation.trouble {
            self.notice(notice, now, todo);
        }
        match around {
            Ok(_) if dictation.is_incomplete => self.not_written(Why::Incomplete, text, now, todo),
            Ok(around) => {
                let fitted = fit(&text, &around.before, &around.after);
                self.writing = Some((ids, text));
                todo.push(Action::Write { id: dictation.id, text: fitted });
            }
            Err(why) => self.not_written(why, text, now, todo),
        }
    }

    fn finish_without_text(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let dictation = self.current.take().expect("somebody dictated");
        self.last_used = now;
        todo.push(Action::Escape(false));
        self.hide(todo);
        if dictation.is_incomplete {
            // Without text, the next start finds its sound.
            return self.notice(Notice::NoText, now, todo);
        }
        todo.push(Action::Delete { id: dictation.id });
        if let Some(notice) = dictation.trouble {
            self.notice(notice, now, todo);
        } else if now.saturating_sub(dictation.began) >= WORTH_TELLING {
            self.notice(Notice::HeardNothing, now, todo);
        }
    }

    fn written(&mut self, id: Id, result: Result<(), Why>, now: Duration, todo: &mut Vec<Action>) {
        let is_this = |(ids, _): &mut (Vec<Id>, String)| ids.last() == Some(&id);
        let Some((ids, text)) = self.writing.take_if(is_this) else { return };
        self.last_used = now;
        match result {
            Ok(()) => {
                todo.push(Action::Landed { ids, text });
                if self.current.is_none() && !matches!(self.bar, Some(Bar::Notice(_))) {
                    self.show(Bar::Done, Some(now + Duration::from_millis(1_200)), todo);
                }
            }
            // The key of the next dictation was in the way, and nothing was written. So both go in together.
            Err(Why::KeysHeld) if self.current.is_some() => {
                self.current.as_mut().expect("just seen").carried = Some((ids, text));
            }
            Err(why) if self.current.is_none() => self.not_written(why, text, now, todo),
            Err(_) => {}
        }
        if let Some(dictation) = self.current.as_mut().filter(|dictation| matches!(dictation.place, Place::NotAsked)) {
            dictation.place = Place::Asked;
            todo.push(Action::FindPlace { id: dictation.id });
        }
    }

    fn not_written(&mut self, why: Why, text: String, now: Duration, todo: &mut Vec<Action>) {
        // A text that is most likely there needs less time than one that surely isn't.
        let seconds = if why == Why::Unsure { 6 } else { 20 };
        self.show(Bar::NotWritten { why, text }, Some(now + Duration::from_secs(seconds)), todo);
    }

    fn notice(&mut self, notice: Notice, now: Duration, todo: &mut Vec<Action>) {
        self.show(Bar::Notice(notice), Some(now + Duration::from_secs(5)), todo);
    }

    fn show(&mut self, bar: Bar, until: Option<Duration>, todo: &mut Vec<Action>) {
        self.bar_until = until;
        if self.bar.as_ref() != Some(&bar) {
            self.bar = Some(bar.clone());
            todo.push(Action::Show(Some(bar)));
        }
    }

    fn hide(&mut self, todo: &mut Vec<Action>) {
        self.bar_until = None;
        if self.bar.take().is_some() {
            todo.push(Action::Show(None));
        }
    }
}

impl Dictation {
    /// Everything that only touches this dictation.
    fn hear(&mut self, event: Event, todo: &mut Vec<Action>) {
        match event {
            Event::Sound(samples) => {
                let piece = self.cutter.hear(samples);
                self.add_piece(piece, todo);
            }
            Event::Stopped(recording) if recording == self.recording && self.key == Key::Up => {
                self.is_recorded = true;
                let piece = self.cutter.finish();
                self.add_piece(piece, todo);
            }
            Event::Live(tokens) => self.live.extend(tokens),
            Event::LiveAfresh(at) => {
                self.live.retain(|token| token.start < at);
                if !self.is_recorded {
                    let piece = self.cutter.cut(at);
                    self.add_piece(piece, todo);
                }
            }
            Event::LiveEnded => self.live_state = Live::Ended,
            Event::Deaf(is_deaf) => self.is_deaf = is_deaf,
            Event::Heard { id, piece, text } if id == self.id => {
                if let Some(piece) = self.pieces.get_mut(piece) {
                    piece.text = text.map_or(Text::Failed, Text::Heard);
                }
            }
            Event::Cleaned { ask, answer } if self.ask == Some(ask) => {
                self.ask = None;
                self.draft.answer(answer.as_deref());
            }
            Event::Place { id, place } if id == self.id => self.place = Place::Known(place),
            _ => {}
        }
    }

    fn add_piece(&mut self, piece: Option<std::ops::Range<u64>>, todo: &mut Vec<Action>) {
        let Some(std::ops::Range { start: from, end: until }) = piece else { return };
        todo.push(Action::Transcribe { id: self.id, piece: self.pieces.len(), from, until });
        self.pieces.push(Piece { from, until, text: Text::Waiting });
    }

    fn let_go(&mut self, todo: &mut Vec<Action>) {
        self.key = Key::Up;
        self.is_shown = true;
        todo.push(Action::StopRecording);
    }

    fn go_on(&mut self, recording: u32, now: Duration, todo: &mut Vec<Action>) {
        (self.key, self.goes_on) = (Key::Held { since: now }, true);
        (self.recording, self.is_recorded, self.clean_until) = (recording, false, None);
        todo.push(Action::Record { id: self.id, recording });
        if self.live_state != Live::On {
            self.live_state = Live::On;
            todo.push(Action::Listen { id: self.id, from: self.cutter.heard() });
        }
    }

    /// Takes over the pieces that became text, in order.
    fn add_to_draft(&mut self, todo: &mut Vec<Action>) {
        while let Some(piece) = self.pieces.get(self.drafted) {
            let (heard, is_failed) = match &piece.text {
                Text::Waiting => return,
                Text::Failed => ("", true),
                Text::Heard(text) => (text.trim(), false),
            };
            let is_last = self.is_recorded && self.drafted + 1 == self.pieces.len();
            if heard.is_empty() && is_last && self.live_state != Live::Ended {
                // The live words are about a second behind.
                if self.live_state == Live::On {
                    self.live_state = Live::Finishing;
                    todo.push(Action::FinishLive);
                }
                return;
            }
            // One of the two can miss words that the other one has.
            let text = if heard.is_empty() { self.live_words(piece) } else { heard.to_owned() };
            self.is_incomplete |= text.is_empty() && is_failed;
            self.draft.add(&text);
            self.drafted += 1;
        }
    }
}
