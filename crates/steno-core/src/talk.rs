//! What Talk does, from the key press to the text at the cursor.
//!
//! [`Talk`] hears events and answers with actions. It has no clock: every event comes with the time since some fixed
//! moment, and [`wake_at`](Talk::wake_at) says when it wants to hear [`Event::Tick`] at the latest.
//!
//! Live words are only for the bar. What gets written comes from the sound between two pauses, once that is finished,
//! because a speech model makes fewer mistakes with that and takes the dictionary. Each piece is cleaned at once, so
//! at the release only the last one is left.
//!
//! Every press of the key is a dictation of its own, with its own place, because the owner can be in another app by then.
//! Several can be on their way at once. Their texts go out one after the other, in the order of the presses.

mod cutter;
mod draft;
mod field;

use std::{collections::VecDeque, time::Duration};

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
const CLEANING: Duration = Duration::from_millis(1_500);
/// Somebody forgot that it was on.
const LONGEST: Duration = Duration::from_secs(60 * 60);
/// After this long without a dictation, the speech model leaves memory.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// Below this, hearing nothing is no surprise.
const WORTH_TELLING: Duration = Duration::from_secs(1);

/// Names a dictation. The caller gives it.
pub type Id = u64;

/// What happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Event<'a> {
    /// The key went down, with what the owner set for the app in front.
    Pressed(Press),
    Released,
    /// Another key came right after this one, so the press was for that key. No release comes after it.
    Combined,
    /// The owner throws the dictation away.
    Escaped,
    /// The owner ends hands-free without the key, and wants the text.
    Ended,
    /// New sound was recorded.
    Sound {
        id: Id,
        samples: &'a [f32],
    },
    /// All sound until the release has come.
    Stopped {
        id: Id,
    },
    /// Live words, new and final.
    Live {
        id: Id,
        tokens: Vec<Token>,
    },
    /// The live words start afresh here, after a pause or after a crash. Words from this moment on come again.
    LiveAfresh {
        id: Id,
        at: u64,
    },
    /// No more live words come.
    LiveEnded {
        id: Id,
    },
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
    /// Where the cursor was at the press, or why there is no place to write. It comes again when an earlier text went in
    /// right there, with the cursor behind that.
    Place {
        id: Id,
        place: Result<Around, Why>,
    },
    /// The text goes out now, so Escape can't stop it any more.
    Writing {
        id: Id,
    },
    /// Escape came in time, so nothing was written and nothing will be.
    NotWritten {
        id: Id,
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
    /// Names the dictation, in case this press [starts one](Talk::starts_new).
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
    /// A key such as Option stayed down, so nothing was written.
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

/// What somebody said so far. The second part comes right after the first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    /// As it will be inserted.
    pub settled: String,
    /// Live words, and what the model hasn't cleaned yet.
    pub loose: String,
}

impl Said {
    pub fn is_empty(&self) -> bool {
        self.settled.is_empty() && self.loose.is_empty()
    }
}

/// What the bar shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Bar {
    Listening {
        said: Said,
        is_deaf: bool,
        /// It goes on without the key, so the owner needs another way to end it.
        is_hands_free: bool,
    },
    Finishing(Said),
    /// This text was inserted.
    Done(String),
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
    /// Record from the microphone.
    Record {
        id: Id,
    },
    /// [`Event::Stopped`] comes after its last sound.
    StopRecording,
    /// Hear live words, from this moment on.
    Listen {
        id: Id,
        from: u64,
    },
    /// Give the last live words, and then [`Event::LiveEnded`].
    FinishLive {
        id: Id,
    },
    StopLive {
        id: Id,
    },
    /// Turn the sound between these moments into text, with the word lists.
    Transcribe {
        id: Id,
        piece: usize,
        from: u64,
        until: u64,
    },
    /// Ask the model for this text, see [`Talk::draft`].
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
    /// Keep the text. Do this before anything that follows. Without `is_whole`, some of the sound isn't in it.
    Save {
        id: Id,
        raw: String,
        cleaned: String,
        is_whole: bool,
    },
    /// The sound became no text. Keep it for another try.
    Keep {
        id: Id,
    },
    /// Write the text at the place of this dictation, once.
    Write {
        id: Id,
        text: String,
    },
    /// Don't write the text of this dictation, if that is still possible. [`Event::NotWritten`] says that it was.
    StopWriting {
        id: Id,
    },
    /// The text is in the field.
    Landed {
        id: Id,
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
    asks: u64,
    /// The dictations whose text isn't on its way yet, the oldest first. Only the last one can still be spoken.
    dictations: VecDeque<Dictation>,
    /// The text that is being written now.
    writing: Option<Writing>,
    /// A text that couldn't be written, for the bar once nobody dictates.
    left: Option<(Why, String)>,
    is_escape_on: bool,
    bar: Option<Bar>,
    /// When the bar goes away by itself.
    bar_until: Option<Duration>,
}

struct Writing {
    id: Id,
    text: String,
    /// It has gone out, or may have.
    is_out: bool,
}

/// From the press until its text is on its way.
struct Dictation {
    id: Id,
    began: Duration,
    key: Key,
    is_shown: bool,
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
    /// The second one, which is still down.
    TappedTwice,
    /// Goes on until the next press.
    HandsFree,
    /// The press that ends it, as long as no other key comes.
    Ending,
    Up,
}

impl Key {
    fn is_hands_free(self) -> bool {
        matches!(self, Self::TappedTwice | Self::HandsFree | Self::Ending)
    }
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
    Asked,
    Known(Result<Around, Why>),
}

impl Dictation {
    fn live_words(&self, piece: &Piece) -> String {
        let is_inside = |token: &&Token| (piece.from..piece.until).contains(&token.start);
        self.live.iter().filter(is_inside).map(|token| token.text.as_str()).collect::<String>().trim().to_owned()
    }

    /// What was said so far, as well as it is known now.
    fn said(&self) -> Said {
        let from = self.drafted.checked_sub(1).map_or(0, |last| self.pieces[last].until);
        let live: String =
            self.live.iter().filter(|token| token.start >= from).map(|token| token.text.as_str()).collect();
        Said { settled: self.draft.settled().to_owned(), loose: draft::join(self.draft.loose(), live.trim()) }
    }

    fn bar(&self) -> Bar {
        let said = self.said();
        if self.key == Key::Up {
            return Bar::Finishing(said);
        }
        Bar::Listening { said, is_deaf: self.is_deaf, is_hands_free: self.key.is_hands_free() }
    }

    fn is_drafted(&self) -> bool {
        self.is_recorded && self.drafted == self.pieces.len()
    }
}

impl Talk {
    /// Whether a dictation is going on or still has to be written.
    pub fn is_busy(&self) -> bool {
        !self.dictations.is_empty() || self.writing.is_some()
    }

    /// Whether something still becomes text without the owner, such as right before the app quits.
    pub fn is_finishing(&self) -> bool {
        self.writing.is_some() || self.dictations.iter().any(|dictation| dictation.key == Key::Up)
    }

    /// Whether the next press starts a dictation, and doesn't belong to the one that is spoken now.
    pub fn starts_new(&self) -> bool {
        self.spoken().is_none()
    }

    /// The dictations whose text isn't on its way yet.
    pub fn ids(&self) -> impl Iterator<Item = Id> {
        self.dictations.iter().map(|dictation| dictation.id)
    }

    /// The text that the model has for this question, for the prompt.
    pub fn draft(&self, ask: u64) -> Option<&Draft> {
        self.dictations.iter().find(|dictation| dictation.ask == Some(ask)).map(|dictation| &dictation.draft)
    }

    /// The dictation that somebody speaks now.
    fn spoken(&self) -> Option<&Dictation> {
        self.dictations.back().filter(|dictation| dictation.key != Key::Up)
    }

    fn spoken_mut(&mut self) -> Option<&mut Dictation> {
        self.dictations.back_mut().filter(|dictation| dictation.key != Key::Up)
    }

    /// When to send [`Event::Tick`], unless something else happens before.
    pub fn wake_at(&self) -> Option<Duration> {
        let idle = (self.is_loaded && !self.is_busy()).then_some(self.last_used + IDLE);
        let bar = self.bar_until.filter(|_| self.bar.is_some());
        let dictations = self.dictations.iter().filter_map(|dictation| {
            let is_tapped = matches!(dictation.key, Key::Tapped { .. });
            let show = (!dictation.is_shown && !is_tapped).then_some(dictation.began + SHOW_AFTER);
            let key = match dictation.key {
                Key::Tapped { until } => Some(until),
                Key::Up => None,
                _ => Some(dictation.began + LONGEST),
            };
            [show, key, dictation.clean_until].into_iter().flatten().min()
        });
        dictations.chain(idle).chain(bar).min()
    }

    pub fn hear(&mut self, event: Event, now: Duration) -> Vec<Action> {
        let mut todo = Vec::new();
        match event {
            Event::Pressed(press) => self.pressed(press, now, &mut todo),
            Event::Released => self.released(now, &mut todo),
            Event::Combined => self.combined(now, &mut todo),
            Event::Escaped => self.escaped(now, &mut todo),
            Event::Ended => {
                if let Some(dictation) = self.spoken_mut().filter(|dictation| dictation.key.is_hands_free()) {
                    dictation.let_go(&mut todo);
                }
            }
            Event::Writing { id } => {
                self.writing.iter_mut().filter(|writing| writing.id == id).for_each(|writing| writing.is_out = true);
            }
            Event::NotWritten { id } => {
                if self.writing.take_if(|writing| writing.id == id).is_some() {
                    self.last_used = now;
                    todo.push(Action::Delete { id });
                    self.hide(&mut todo);
                }
            }
            Event::NoSound(notice) => {
                if self.spoken().is_some() {
                    self.throw_away(now, &mut todo);
                }
                self.notice(notice, now, &mut todo);
            }
            Event::Trouble(notice) => match self.dictations.back_mut() {
                Some(dictation) => dictation.trouble = Some(notice),
                None => self.notice(notice, now, &mut todo),
            },
            Event::Written { id, result } => self.written(id, result, now, &mut todo),
            Event::Noticed { from, to } => {
                if !self.is_busy() && matches!(self.bar, None | Some(Bar::Done(_))) {
                    self.show(Bar::Ask { from, to }, Some(now + Duration::from_secs(15)), &mut todo);
                }
            }
            Event::Closed => {
                if self.dictations.is_empty() {
                    self.hide(&mut todo);
                }
            }
            Event::TurnedOn => self.load(now, &mut todo),
            Event::TurnedOff => {
                while !self.dictations.is_empty() {
                    self.throw_away(now, &mut todo);
                }
                self.unload(&mut todo);
            }
            Event::Tick => self.tick(now, &mut todo),
            event => self.dictations.iter_mut().for_each(|dictation| dictation.hear(&event, &mut todo)),
        }
        self.advance(now, &mut todo);
        if !self.is_busy()
            && let Some((why, text)) = self.left.take()
        {
            self.not_written(why, text, now, &mut todo);
        }
        let can_escape = !self.dictations.is_empty() || self.writing.as_ref().is_some_and(|writing| !writing.is_out);
        if std::mem::replace(&mut self.is_escape_on, can_escape) != can_escape {
            todo.push(Action::Escape(can_escape));
        }
        todo
    }

    fn pressed(&mut self, press: Press, now: Duration, todo: &mut Vec<Action>) {
        self.load(now, todo);
        if let Some(dictation) = self.spoken_mut() {
            match dictation.key {
                Key::Tapped { .. } => dictation.key = Key::TappedTwice,
                Key::HandsFree => dictation.key = Key::Ending,
                _ => {}
            }
            return;
        }
        let id = press.id;
        // Nothing may come before the recording, because the first word is already on its way. And the owner can be
        // anywhere a moment later.
        todo.extend([Action::Record { id }, Action::FindPlace { id }, Action::Listen { id, from: 0 }]);
        self.dictations.push_back(Dictation {
            id,
            began: now,
            key: Key::Held { since: now },
            is_shown: false,
            is_recorded: false,
            is_deaf: false,
            cutter: Cutter::default(),
            pieces: Vec::new(),
            drafted: 0,
            draft: Draft::new(press.lists, press.cleans),
            is_incomplete: false,
            live: Vec::new(),
            live_state: Live::On,
            place: Place::Asked,
            ask: None,
            clean_until: None,
            trouble: None,
        });
    }

    fn released(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let Some(dictation) = self.spoken_mut() else { return };
        match dictation.key {
            Key::Held { since } if now.saturating_sub(since) < TAP => {
                dictation.key = Key::Tapped { until: now + TWICE };
            }
            Key::Held { .. } | Key::Ending => dictation.let_go(todo),
            Key::TappedTwice => dictation.key = Key::HandsFree,
            _ => {}
        }
    }

    fn combined(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let Some(dictation) = self.spoken_mut() else {
            // The press said why it can't start a dictation, but nobody wanted one.
            if matches!(self.bar, Some(Bar::Notice(_))) {
                self.hide(todo);
            }
            return;
        };
        match dictation.key {
            Key::Ending => dictation.key = Key::HandsFree,
            Key::Held { .. } | Key::TappedTwice => self.throw_away(now, todo),
            _ => {}
        }
    }

    /// Throws away the newest one that is still possible.
    fn escaped(&mut self, now: Duration, todo: &mut Vec<Action>) {
        if !self.dictations.is_empty() {
            self.throw_away(now, todo);
        } else if let Some(Writing { id, .. }) = self.writing {
            todo.push(Action::StopWriting { id });
        }
    }

    /// Forgets the last dictation.
    fn throw_away(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let Some(dictation) = self.dictations.pop_back() else { return };
        let id = dictation.id;
        self.last_used = now;
        if dictation.key != Key::Up {
            todo.push(Action::StopRecording);
        }
        if dictation.live_state != Live::Ended {
            todo.push(Action::StopLive { id });
        }
        if let Some(ask) = dictation.ask {
            todo.push(Action::StopCleaning { ask });
        }
        todo.push(Action::Delete { id });
        if !self.dictations.iter().any(|dictation| dictation.is_shown) {
            self.hide(todo);
        }
    }

    fn tick(&mut self, now: Duration, todo: &mut Vec<Action>) {
        if self.bar_until.is_some_and(|until| until <= now) {
            self.hide(todo);
        }
        if let Some(dictation) = self.spoken_mut() {
            match dictation.key {
                Key::Tapped { until } if until <= now => self.throw_away(now, todo),
                Key::Tapped { .. } => {}
                _ if dictation.began + LONGEST <= now => dictation.let_go(todo),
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
        for dictation in &mut self.dictations {
            dictation.advance(&mut self.asks, now, todo);
        }
        while self.writing.is_none() && self.dictations.front().is_some_and(Dictation::is_done) {
            self.finish(now, todo);
        }
        if let Some(bar) = self.dictations.iter().rfind(|dictation| dictation.is_shown).map(Dictation::bar) {
            self.show(bar, None, todo);
        }
    }

    /// The oldest one is heard and cleaned, and its place is known. The text is kept first, and then it goes there.
    fn finish(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let dictation = self.dictations.pop_front().expect("just seen");
        self.last_used = now;
        let text = dictation.draft.text();
        if text.trim().is_empty() {
            return self.finish_without_text(&dictation, now, todo);
        }
        let (id, raw, is_whole) = (dictation.id, dictation.draft.raw().to_owned(), !dictation.is_incomplete);
        todo.push(Action::Save { id, raw, cleaned: text.clone(), is_whole });
        if let Some(notice) = dictation.trouble {
            self.notice(notice, now, todo);
        }
        match dictation.place {
            Place::Known(Ok(_)) if dictation.is_incomplete => self.not_written(Why::Incomplete, text, now, todo),
            Place::Known(Ok(around)) => {
                let fitted = fit(&text, &around.before, &around.after);
                self.writing = Some(Writing { id, text, is_out: false });
                todo.push(Action::Write { id, text: fitted });
            }
            Place::Known(Err(why)) => self.not_written(why, text, now, todo),
            Place::Asked => unreachable!("it is only done with a place"),
        }
    }

    fn finish_without_text(&mut self, dictation: &Dictation, now: Duration, todo: &mut Vec<Action>) {
        self.hide(todo);
        if dictation.is_incomplete {
            todo.push(Action::Keep { id: dictation.id });
            return self.notice(dictation.trouble.unwrap_or(Notice::NoText), now, todo);
        }
        todo.push(Action::Delete { id: dictation.id });
        if let Some(notice) = dictation.trouble {
            self.notice(notice, now, todo);
        } else if now.saturating_sub(dictation.began) >= WORTH_TELLING {
            self.notice(Notice::HeardNothing, now, todo);
        }
    }

    fn written(&mut self, id: Id, result: Result<(), Why>, now: Duration, todo: &mut Vec<Action>) {
        let Some(writing) = self.writing.take_if(|writing| writing.id == id) else { return };
        self.last_used = now;
        match result {
            Ok(()) => {
                todo.push(Action::Landed { id, text: writing.text.clone() });
                if self.dictations.is_empty() && !matches!(self.bar, Some(Bar::Notice(_))) {
                    self.show(Bar::Done(writing.text), Some(now + Duration::from_millis(1_200)), todo);
                }
            }
            Err(why) => self.not_written(why, writing.text, now, todo),
        }
    }

    /// Shows the text with Copy, or keeps it for the bar until nobody dictates any more.
    fn not_written(&mut self, why: Why, text: String, now: Duration, todo: &mut Vec<Action>) {
        if self.is_busy() {
            self.left = Some((why, text));
            return;
        }
        self.left = None;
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
    /// Whether nothing is left to do except to write the text.
    fn is_done(&self) -> bool {
        // Without a text, its place doesn't matter.
        let is_empty = || self.draft.text().trim().is_empty();
        self.is_drafted() && self.draft.is_clean() && (matches!(self.place, Place::Known(_)) || is_empty())
    }

    /// Everything that only touches this dictation.
    fn hear(&mut self, event: &Event, todo: &mut Vec<Action>) {
        match event {
            Event::Sound { id, samples } if *id == self.id => {
                let piece = self.cutter.hear(samples);
                self.add_piece(piece, todo);
            }
            Event::Stopped { id } if *id == self.id && self.key == Key::Up => {
                self.is_recorded = true;
                let piece = self.cutter.finish();
                self.add_piece(piece, todo);
            }
            Event::Live { id, tokens } if *id == self.id => self.live.extend_from_slice(tokens),
            Event::LiveAfresh { id, at } if *id == self.id => {
                self.live.retain(|token| token.start < *at);
                if !self.is_recorded {
                    let piece = self.cutter.cut(*at);
                    self.add_piece(piece, todo);
                }
            }
            Event::LiveEnded { id } if *id == self.id => self.live_state = Live::Ended,
            Event::Deaf(is_deaf) if self.key != Key::Up => self.is_deaf = *is_deaf,
            Event::Heard { id, piece, text } if *id == self.id => {
                if let Some(piece) = self.pieces.get_mut(*piece) {
                    piece.text = text.clone().map_or(Text::Failed, Text::Heard);
                }
            }
            Event::Cleaned { ask, answer } if self.ask == Some(*ask) => {
                self.ask = None;
                self.draft.answer(answer.as_deref());
            }
            Event::Place { id, place } if *id == self.id => self.place = Place::Known(place.clone()),
            _ => {}
        }
    }

    /// Does what became possible for this one: the draft grows, and the model gets the next piece of it.
    fn advance(&mut self, asks: &mut u64, now: Duration, todo: &mut Vec<Action>) {
        self.add_to_draft(todo);
        if self.clean_until.take_if(|until| *until <= now).is_some() {
            self.draft.stop_cleaning();
            if let Some(ask) = self.ask.take() {
                todo.push(Action::StopCleaning { ask });
            }
        }
        if self.ask.is_none()
            && let Some(piece) = self.draft.next_piece()
        {
            *asks += 1;
            self.ask = Some(*asks);
            todo.push(Action::Clean { ask: *asks, piece: piece.to_owned() });
        }
        if self.is_drafted() {
            if self.live_state != Live::Ended {
                self.live_state = Live::Ended;
                todo.push(Action::StopLive { id: self.id });
            }
            if !self.draft.is_clean() {
                self.clean_until.get_or_insert(now + CLEANING);
            }
        }
        // After a tap it is only a dictation when the second one comes.
        self.is_shown |= self.began + SHOW_AFTER <= now && !matches!(self.key, Key::Tapped { .. });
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
                    todo.push(Action::FinishLive { id: self.id });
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
