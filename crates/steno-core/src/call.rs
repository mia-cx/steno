//! What happens during a Call, from the start until its Notes are done.
//!
//! [`Call`] hears events and answers with actions, in the order in which they have to happen. It has no clock: every event
//! comes with the time since some fixed moment, and [`wake_at`](Call::wake_at) says when it wants to hear [`Event::Tick`]
//! at the latest. Moments in the recording are samples, as everywhere.
//!
//! A Call goes through its [`Phase`]s in order, and never back:
//!
//! ```text
//! Recording --Stop--> Stopping --Stopped--> Hearing --all words are there--> Tidying --Notes are done--> Complete
//! ```
//!
//! Sound goes to the disk first. Then it waits in a queue for the speech model, and everything that can come in between is
//! a rule about that queue. Muted sound never gets in. When memory is short, the queue waits. And after a crash it begins
//! with what is on the disk and not in the transcript yet, so a new Call and one that goes on [start](Call::start) alike.

use std::{
    collections::{BTreeSet, VecDeque},
    ops::Range,
    time::Duration,
};

use crate::{
    SAMPLE_RATE, clean,
    transcript::{SourceId, SpeakerId, Turn, TurnId},
    word_lists::WordLists,
};

/// Without any sound for this long, not even silence, a Source counts as delivering nothing.
const NO_SOUND: Duration = Duration::from_secs(5);
/// A shorter hole in the sound isn't worth showing.
const HOLE: u64 = SAMPLE_RATE as u64;
/// How long a model may take for one piece of text, and for one request of the Notes.
const CLEANING: Duration = Duration::from_secs(30);
const NOTING: Duration = Duration::from_secs(5 * 60);
/// After this many failures in a row, the last pass ends without the rest of the Notes.
const MOST_FAILURES: u32 = 3;
/// How much of the text before a piece the model gets to see, in bytes.
const CONTEXT: usize = 500;

/// What a Call starts with. After a crash, everything in it comes from the store.
#[derive(Debug, Clone)]
pub struct Plan {
    pub mic: Recorded,
    /// The other side, when there is one.
    pub app: Option<Recorded>,
    /// The owner stopped it before the crash, so only the rest has to be done.
    pub is_stopped: bool,
    /// The app's own mute, see [`Event::AppMute`].
    pub app_mute: Option<bool>,
    /// The last [`Status::is_muted`]. Keep it with the Call, because a crash must not end a mute.
    pub was_muted: bool,
    pub room: Room,
    /// Whether to remind the owner to tell people. Not when a Call goes on.
    pub reminds: bool,
    /// Whether a model cleans the turns.
    pub cleans: bool,
    pub lists: WordLists,
    /// The finished turns without cleaned text.
    pub uncleaned: Vec<Turn>,
}

/// What a Source has on the disk.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub source: SourceId,
    /// The stretches with sound, in order.
    pub sound: Vec<Range<u64>>,
    /// Everything before this moment is in the transcript. It is the one of the stored
    /// [`Checkpoint`](crate::transcript::Checkpoint).
    pub heard_until: u64,
}

/// What there is memory for, from the most important to the least. Each one includes those before it.
///
/// The app decides it. It also gives less when speech falls behind, and on a small Mac while a Call listens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Room {
    Recording,
    Speech,
    CleanUp,
    /// Below this, Notes wait and Tab pauses.
    Everything,
}

/// What happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// There is sound in memory. Everything about a mute until its end has to come before it.
    Sound {
        source: SourceId,
        sound: Range<u64>,
    },
    /// The call app's own mute, or `None` when it can't be read.
    AppMute(Option<bool>),
    /// The owner used Steno's mute.
    Mute(bool),
    /// The owner ends the Call.
    Stop,
    /// All sound until the end has come, and is on the disk.
    Stopped,
    /// This turn is finished, and stored.
    Turn(Turn),
    /// A stream has given its last words, and their turns came before this. `is_whole` is false when some are missing.
    Ended {
        stream: u32,
        is_whole: bool,
    },
    /// The model's answer, or `None` when it had none.
    Cleaned {
        ask: u64,
        answer: Option<String>,
    },
    Noted {
        ask: u64,
        noted: Noted,
    },
    Room(Room),
    /// Something is wrong with a Source, or `None` when that is over.
    Lost {
        source: SourceId,
        why: Option<Lost>,
    },
    DiskFull(bool),
    /// The owner has seen the reminder.
    Reminded,
    Tick,
}

/// How a request of the Notes went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Noted {
    /// The model answered, also when that was no use.
    Answered,
    /// There was nothing to ask.
    Nothing,
    /// No model answered.
    Failed,
}

/// Why a Source gives no sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    /// Nobody knows why.
    NoSound,
    AppQuit,
    NoPermission,
}

/// What to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Record this Source, at the end of what it has.
    Record {
        source: SourceId,
    },
    /// [`Event::Stopped`] comes after the last sound.
    StopRecording,
    /// Write this sound to the disk. Sound without this may not be kept anywhere.
    Write {
        source: SourceId,
        sound: Range<u64>,
    },
    /// Nothing was recorded here, and not because of a mute. Keep and show it.
    Missing {
        source: SourceId,
        gap: Range<u64>,
    },
    /// Start a stream of the speech model.
    Listen {
        stream: u32,
        source: SourceId,
        from: u64,
    },
    /// Give it this sound, from memory or from the disk. It follows on what the stream had.
    Hear {
        stream: u32,
        sound: Range<u64>,
    },
    /// The stream gets no more. [`Event::Ended`] comes after its last words.
    Finish {
        stream: u32,
    },
    /// Ask the model to clean this piece, with [`clean::prompt`].
    Clean {
        ask: u64,
        context: String,
        piece: String,
    },
    StopCleaning {
        ask: u64,
    },
    SaveCleaned {
        turn: TurnId,
        text: String,
    },
    /// Let the Notes ask a model once. `is_last` is for the last pass over everything, which goes on until there is
    /// [`Nothing`](Noted::Nothing) to ask any more.
    Note {
        ask: u64,
        is_last: bool,
    },
    StopNoting {
        ask: u64,
    },
    /// Store that the owner stopped it.
    SaveStopped,
    /// Store that nothing is left to do. This is the last action.
    Complete,
}

/// How far a Call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    Recording,
    /// The last sound is on its way.
    Stopping,
    /// The speech model catches up.
    Hearing,
    /// The last pass of clean-up and Notes.
    Tidying,
    Complete,
}

/// What the window shows beside the transcript and the Notes.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub phase: Phase,
    pub is_muted: bool,
    /// Whether to show Steno's own mute: without an app, when the app's mute can't be read, and to turn it off again.
    pub offers_mute: bool,
    pub reminds: bool,
    pub room: Room,
    /// Everything that is wrong now, each thing once.
    pub trouble: Vec<Trouble>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    Lost(SourceId, Lost),
    MuteUnknown,
    DiskFull,
    /// Some sound didn't become text.
    WordsMissing,
    /// The last pass gave up on the Notes.
    NotesUnfinished,
}

pub struct Call {
    phase: Phase,
    /// The microphone comes first.
    sources: Vec<Source>,
    app_mute: Option<bool>,
    own_mute: bool,
    room: Room,
    reminds: bool,
    is_disk_full: bool,
    is_missing_words: bool,

    /// The number of the last stream, and those that didn't end yet.
    last_stream: u32,
    streams: BTreeSet<u32>,

    last_ask: u64,
    cleans: bool,
    lists: WordLists,
    /// Turns to clean, the earliest first.
    waiting: VecDeque<Turn>,
    cleaning: Option<Cleaning>,
    /// Turns whose clean-up failed. They get one more try in the last pass.
    failed: Vec<Turn>,
    /// The end of the cleaned text, with a line for each turn.
    context: String,
    speakers: Vec<SpeakerId>,

    /// Whether a turn has finished since the Notes last asked.
    has_news: bool,
    /// The request that is out, and whether it belongs to the last pass.
    noting: Option<(Asked, bool)>,
    failures: u32,
    is_notes_unfinished: bool,
}

struct Source {
    id: SourceId,
    /// Sound that is on the disk and that no stream has yet.
    unheard: VecDeque<Range<u64>>,
    /// The stream that gets its sound now, and up to where it has it.
    stream: Option<(u32, u64)>,
    /// Where its last sound ended, muted or not, and when that came.
    until: u64,
    last_sound: Duration,
    is_silent: bool,
    lost: Option<Lost>,
}

/// A turn on its way through the model, piece by piece.
struct Cleaning {
    turn: Turn,
    /// How much of its text is in `clean`.
    taken: usize,
    clean: String,
    /// What the model has now: the piece, and where it ends in the text.
    asked: Option<(Asked, String, usize)>,
}

struct Asked {
    ask: u64,
    /// When it has taken too long.
    until: Duration,
}

impl Call {
    pub fn start(plan: Plan, now: Duration) -> (Self, Vec<Action>) {
        let sources: Vec<_> = [plan.mic].into_iter().chain(plan.app).map(|has| Source::new(has, now)).collect();
        let mut todo = Vec::new();
        if !plan.is_stopped {
            todo.extend(sources.iter().map(|source| Action::Record { source: source.id }));
        }
        let mut call = Self {
            phase: if plan.is_stopped { Phase::Hearing } else { Phase::Recording },
            app_mute: plan.app_mute,
            own_mute: plan.was_muted && plan.app_mute != Some(true),
            room: plan.room,
            reminds: plan.reminds,
            is_disk_full: false,
            is_missing_words: false,
            last_stream: 0,
            streams: BTreeSet::new(),
            last_ask: 0,
            cleans: plan.cleans,
            lists: plan.lists,
            waiting: VecDeque::new(),
            cleaning: None,
            failed: Vec::new(),
            context: String::new(),
            speakers: Vec::new(),
            has_news: sources.iter().any(|source| source.until > 0),
            noting: None,
            failures: 0,
            is_notes_unfinished: false,
            sources,
        };
        plan.uncleaned.into_iter().for_each(|turn| call.add_turn(turn));
        call.advance(now, &mut todo);
        (call, todo)
    }

    pub fn status(&self) -> Status {
        let is_unknown = self.is_mute_unknown();
        let lost = self.sources.iter().filter_map(|source| Some(Trouble::Lost(source.id, source.trouble()?)));
        let others = [
            (is_unknown, Trouble::MuteUnknown),
            (self.is_disk_full, Trouble::DiskFull),
            (self.is_missing_words, Trouble::WordsMissing),
            (self.is_notes_unfinished, Trouble::NotesUnfinished),
        ];
        Status {
            phase: self.phase,
            is_muted: self.is_muted(),
            offers_mute: is_unknown || self.sources.len() == 1 || self.own_mute,
            reminds: self.reminds,
            room: self.room,
            trouble: lost.chain(others.into_iter().filter_map(|(is_so, trouble)| is_so.then_some(trouble))).collect(),
        }
    }

    /// When to send [`Event::Tick`], unless something else happens before.
    pub fn wake_at(&self) -> Option<Duration> {
        let listens = |source: &&Source| self.phase == Phase::Recording && !source.is_silent;
        let sound = self.sources.iter().filter(listens).map(|source| source.last_sound + NO_SOUND);
        let cleaning = self.cleaning.iter().filter_map(|cleaning| Some(cleaning.asked.as_ref()?.0.until));
        sound.chain(cleaning).chain(self.noting.iter().map(|(asked, _)| asked.until)).min()
    }

    pub fn hear(&mut self, event: Event, now: Duration) -> Vec<Action> {
        let mut todo = Vec::new();
        if self.phase == Phase::Complete {
            return todo;
        }
        match event {
            Event::Sound { source, sound } => self.sound(source, sound, now, &mut todo),
            Event::AppMute(mute) => {
                // Steno's mute takes over when the app was muted and can't be read any more, and gives it back later. So a
                // mute only ends when somebody ends it.
                match mute {
                    None => self.own_mute |= self.app_mute == Some(true),
                    Some(is_muted) => self.own_mute &= !is_muted,
                }
                self.app_mute = mute;
            }
            Event::Mute(is_muted) => self.own_mute = is_muted,
            Event::Stop if self.phase == Phase::Recording => {
                self.phase = Phase::Stopping;
                // Stored first, so that a crash doesn't start to record again after the owner ended it.
                todo.extend([Action::SaveStopped, Action::StopRecording]);
            }
            Event::Stopped if self.phase == Phase::Stopping => self.phase = Phase::Hearing,
            Event::Stop | Event::Stopped => {}
            Event::Turn(turn) => {
                self.has_news = true;
                self.add_turn(turn);
            }
            Event::Ended { stream, is_whole } => {
                let is_known = self.streams.remove(&stream);
                self.is_missing_words |= is_known && !is_whole;
                for source in &mut self.sources {
                    source.stream.take_if(|(current, _)| *current == stream);
                }
            }
            Event::Cleaned { ask, answer } => self.cleaned(ask, answer.as_deref()),
            Event::Noted { ask, noted } => self.noted(ask, noted, &mut todo),
            Event::Room(room) => self.room = room,
            Event::Lost { source, why } => {
                self.sources.iter_mut().filter(|there| there.id == source).for_each(|there| there.lost = why);
            }
            Event::DiskFull(is_full) => self.is_disk_full = is_full,
            Event::Reminded => self.reminds = false,
            Event::Tick => {}
        }
        self.advance(now, &mut todo);
        todo
    }

    fn is_muted(&self) -> bool {
        self.own_mute || self.app_mute == Some(true)
    }

    fn is_mute_unknown(&self) -> bool {
        self.sources.len() > 1 && self.app_mute.is_none()
    }

    fn sound(&mut self, id: SourceId, sound: Range<u64>, now: Duration, todo: &mut Vec<Action>) {
        let is_muted = self.is_muted();
        let is_recording = self.phase <= Phase::Stopping;
        let place = self.sources.iter().position(|source| source.id == id).filter(|_| is_recording);
        let Some(place) = place else { return };
        let source = &mut self.sources[place];
        (source.last_sound, source.is_silent) = (now, false);
        if sound.start >= source.until + HOLE {
            todo.push(Action::Missing { source: id, gap: source.until..sound.start });
        }
        source.until = sound.end;
        // Only the owner's own voice is muted, and not what the others say.
        if place == 0 && is_muted {
            return source.finish(todo);
        }
        todo.push(Action::Write { source: id, sound: sound.clone() });
        source.queue(sound);
    }

    fn add_turn(&mut self, turn: Turn) {
        let place = self.waiting.partition_point(|there| (there.start, there.id) < (turn.start, turn.id));
        self.waiting.insert(place, turn);
    }

    /// Does whatever has become possible.
    fn advance(&mut self, now: Duration, todo: &mut Vec<Action>) {
        self.time_out(now, todo);
        self.make_room(todo);
        self.listen(todo);
        let is_heard = self.streams.is_empty() && self.sources.iter().all(|source| source.unheard.is_empty());
        if self.phase == Phase::Hearing && is_heard {
            self.phase = Phase::Tidying;
            self.failed.drain(..).for_each(|turn| self.waiting.push_back(turn));
        }
        self.clean(now, todo);
        self.note(now, todo);
    }

    fn time_out(&mut self, now: Duration, todo: &mut Vec<Action>) {
        for source in &mut self.sources {
            if self.phase == Phase::Recording && source.last_sound + NO_SOUND <= now {
                source.is_silent = true;
                source.finish(todo);
            }
        }
        let cleaning = self.cleaning.as_ref().and_then(|cleaning| Some(&cleaning.asked.as_ref()?.0));
        if let Some(Asked { ask, .. }) = cleaning.filter(|asked| asked.until <= now) {
            let ask = *ask;
            todo.push(Action::StopCleaning { ask });
            self.cleaned(ask, None);
        }
        if let Some((Asked { ask, .. }, _)) = self.noting.as_ref().filter(|(asked, _)| asked.until <= now) {
            let ask = *ask;
            todo.push(Action::StopNoting { ask });
            self.noted(ask, Noted::Failed, todo);
        }
    }

    /// Stops what there is no memory for. It is asked again once there is.
    fn make_room(&mut self, todo: &mut Vec<Action>) {
        if self.room < Room::Everything
            && let Some((Asked { ask, .. }, _)) = self.noting.take()
        {
            self.has_news = true;
            todo.push(Action::StopNoting { ask });
        }
        if self.room < Room::CleanUp
            && let Some((Asked { ask, .. }, ..)) = self.cleaning.as_mut().and_then(|cleaning| cleaning.asked.take())
        {
            todo.push(Action::StopCleaning { ask });
        }
    }

    /// Gives the speech model everything that waits. After a gap it gets a new stream.
    fn listen(&mut self, todo: &mut Vec<Action>) {
        for source in &mut self.sources {
            if self.room < Room::Speech {
                source.finish(todo);
                continue;
            }
            while let Some(sound) = source.unheard.pop_front() {
                if source.stream.is_some_and(|(_, until)| until != sound.start) {
                    source.finish(todo);
                }
                let (stream, until) = source.stream.get_or_insert_with(|| {
                    self.last_stream += 1;
                    self.streams.insert(self.last_stream);
                    todo.push(Action::Listen { stream: self.last_stream, source: source.id, from: sound.start });
                    (self.last_stream, sound.start)
                });
                *until = sound.end;
                todo.push(Action::Hear { stream: *stream, sound });
            }
            if self.phase == Phase::Hearing {
                source.finish(todo);
            }
        }
    }

    /// Goes on with the turn that is being cleaned, or with the next one, until the model has something to do.
    fn clean(&mut self, now: Duration, todo: &mut Vec<Action>) {
        while !self.cleans || self.room >= Room::CleanUp {
            if self.cleaning.is_none() {
                let turn = self.waiting.pop_front();
                self.cleaning = turn.map(|turn| Cleaning { turn, taken: 0, clean: String::new(), asked: None });
            }
            let Some(cleaning) = self.cleaning.as_mut().filter(|cleaning| cleaning.asked.is_none()) else { return };
            let rest = &cleaning.turn.text[cleaning.taken..];
            let Some((piece, _)) = clean::next_piece(rest, true) else {
                let Cleaning { turn, clean, .. } = self.cleaning.take().expect("just seen");
                let line = format!("{}\n", self.line(turn.speaker, &clean));
                self.context = end_of(&(std::mem::take(&mut self.context) + &line)).to_owned();
                todo.push(Action::SaveCleaned { turn: turn.id, text: clean });
                continue;
            };
            let (end, piece) = (cleaning.taken + piece.len(), self.lists.correct(piece.trim()));
            if !self.cleans || piece.is_empty() {
                cleaning.add(&piece, end);
                continue;
            }
            self.last_ask += 1;
            let ask = self.last_ask;
            cleaning.asked = Some((Asked { ask, until: now + CLEANING }, piece.clone(), end));
            let (speaker, before) = (cleaning.turn.speaker, cleaning.clean.clone());
            let context = self.context.clone() + &self.line(speaker, &before);
            todo.push(Action::Clean { ask, context: end_of(&context).to_owned(), piece });
        }
    }

    /// Takes the model's answer as far as it is allowed. Without one, the turn waits for the last pass. When that fails too,
    /// the text stays as it was heard, with the owner's own words in it.
    fn cleaned(&mut self, ask: u64, answer: Option<&str>) {
        let Some(cleaning) = &mut self.cleaning else { return };
        let Some((_, piece, end)) = cleaning.asked.take_if(|(asked, ..)| asked.ask == ask) else { return };
        match answer {
            Some(answer) => cleaning.add(&clean::check(&self.lists, &piece, answer).text, end),
            None if self.phase == Phase::Tidying => cleaning.add(&piece, end),
            None => self.failed.extend(self.cleaning.take().map(|cleaning| cleaning.turn)),
        }
    }

    /// Something like "Speaker 1: Hello", because the names belong to the owner.
    fn line(&mut self, speaker: SpeakerId, text: &str) -> String {
        let place = self.speakers.iter().position(|there| *there == speaker).unwrap_or_else(|| {
            self.speakers.push(speaker);
            self.speakers.len() - 1
        });
        format!("Speaker {}: {text}", place + 1)
    }

    /// Lets the Notes ask once after a turn. They decide themselves whether it is time and worth it.
    fn note(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let is_last = self.phase == Phase::Tidying && self.waiting.is_empty() && self.cleaning.is_none();
        let is_wanted = is_last || self.phase == Phase::Recording && self.has_news;
        if self.noting.is_some() || self.room < Room::Everything || !is_wanted {
            return;
        }
        self.has_news = false;
        self.last_ask += 1;
        self.noting = Some((Asked { ask: self.last_ask, until: now + NOTING }, is_last));
        todo.push(Action::Note { ask: self.last_ask, is_last });
    }

    fn noted(&mut self, ask: u64, noted: Noted, todo: &mut Vec<Action>) {
        let Some((_, true)) = self.noting.take_if(|(asked, _)| asked.ask == ask) else { return };
        self.failures = if noted == Noted::Failed { self.failures + 1 } else { 0 };
        self.is_notes_unfinished = self.failures == MOST_FAILURES;
        if noted == Noted::Nothing || self.is_notes_unfinished {
            self.phase = Phase::Complete;
            todo.push(Action::Complete);
        }
    }
}

impl Source {
    fn new(has: Recorded, now: Duration) -> Self {
        let mut source = Self {
            id: has.source,
            unheard: VecDeque::new(),
            stream: None,
            until: has.sound.last().map_or(0, |sound| sound.end),
            last_sound: now,
            is_silent: false,
            lost: None,
        };
        let unheard = has.sound.into_iter().map(|sound| sound.start.max(has.heard_until)..sound.end);
        unheard.filter(|sound| !sound.is_empty()).for_each(|sound| source.queue(sound));
        source
    }

    fn queue(&mut self, sound: Range<u64>) {
        match self.unheard.back_mut().filter(|last| last.end == sound.start) {
            Some(last) => last.end = sound.end,
            None => self.unheard.push_back(sound),
        }
    }

    /// Lets the stream give its last words now, because nothing follows on them.
    fn finish(&mut self, todo: &mut Vec<Action>) {
        todo.extend(self.stream.take().map(|(stream, _)| Action::Finish { stream }));
    }

    fn trouble(&self) -> Option<Lost> {
        self.lost.or(self.is_silent.then_some(Lost::NoSound))
    }
}

impl Cleaning {
    fn add(&mut self, text: &str, end: usize) {
        let space = if self.clean.is_empty() || text.is_empty() { "" } else { " " };
        self.clean += &format!("{space}{text}");
        self.taken = end;
    }
}

fn end_of(text: &str) -> &str {
    &text[text.ceil_char_boundary(text.len().saturating_sub(CONTEXT))..]
}
