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
//! a rule about that queue. Muted sound never gets in. When memory is short, the queue waits. When the model fails, what it
//! didn't hear goes back in. And after a crash it begins with what is on the disk and not in the transcript yet, so a new
//! Call and one that goes on [start](Call::start) alike.

use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    time::Duration,
};

use crate::{
    SAMPLE_RATE, clean,
    transcript::{SourceId, SpeakerId, Turn, TurnId},
    word_lists::WordLists,
};

/// After this long without sound, a stream ends, and a steady Source counts as delivering nothing.
const PAUSE: Duration = Duration::from_secs(5);
/// Each stream takes memory. More Sources than this wait until somebody else is quiet.
const MOST_STREAMS: usize = 4;
/// A shorter hole in the sound isn't worth showing.
const HOLE: u64 = SAMPLE_RATE as u64;
/// How long a model may take for one piece of text, and for one request of the Notes.
const CLEANING: Duration = Duration::from_secs(30);
const NOTING: Duration = Duration::from_secs(5 * 60);
/// After this many failures in a row, the last pass ends without the rest of the Notes, and the Call without the rest of
/// the words.
const MOST_FAILURES: u32 = 3;
/// The longest time between two tries of the speech model during a Call.
const LONGEST_REST: Duration = Duration::from_secs(60);
/// How much of the text before a piece the model gets to see, in bytes.
const CONTEXT: usize = 500;

/// What a Call starts with. After a crash, everything in it comes from the store.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The ones that are there from the start, and after a crash all that there were. More can [join](Event::Joined).
    pub sources: Vec<Recorded>,
    /// The moment in the recording where it goes on now, or 0 for a new Call. When the owner stopped it, that moment.
    pub from: u64,
    /// The owner stopped it before the crash, so only the rest has to be done.
    pub is_stopped: bool,
    pub app_mute: AppMute,
    /// The last [`Status::muted_by`]. Keep it with the Call, because a crash must not end a mute.
    pub muted_by: Option<MutedBy>,
    pub room: Room,
    /// Whether to remind the owner to tell people. Not when a Call goes on.
    pub reminds: bool,
    /// Whether a model cleans the turns.
    pub cleans: bool,
    pub lists: WordLists,
    /// The finished turns without cleaned text.
    pub uncleaned: Vec<Turn>,
}

/// A Source, and what it has on the disk.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub source: SourceId,
    /// Whether it is the owner's own voice. Only that one can be muted.
    pub is_owner: bool,
    /// Whether it always gives sound, also when nobody talks, such as a microphone or an app. A person on a Discord server
    /// gives none then, and can come and go.
    pub is_steady: bool,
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

/// The mute of the call app itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMute {
    /// There is no app with a mute.
    NoApp,
    /// It can't be read.
    Unknown,
    Off,
    On,
}

/// What happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// There is sound in memory. Everything about a mute until its end has to come before it.
    Sound {
        source: SourceId,
        sound: Range<u64>,
    },
    /// Somebody came, or came back.
    Joined {
        source: SourceId,
        is_owner: bool,
    },
    /// They left, and all their sound came before this.
    Left {
        source: SourceId,
    },
    AppMute(AppMute),
    /// The owner used Steno's mute.
    Mute(bool),
    /// The owner dictates somewhere else, or stops doing that.
    Dictates(bool),
    /// The owner ends the Call.
    Stop,
    /// All sound until the end has come, and is on the disk.
    Stopped,
    /// This turn is finished, and stored.
    Turn(Turn),
    /// A stream has given its last words, and their turns came before this. When it broke, `missing_from` is the last safe
    /// moment: the one of the stored [`Checkpoint`](crate::transcript::Checkpoint). Everything since then is heard again.
    Ended {
        stream: u32,
        missing_from: Option<u64>,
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
    /// Nothing was recorded here, and not because of a mute. Keep and show it. Without a Source it is the whole Call,
    /// because Steno wasn't there.
    Missing {
        source: Option<SourceId>,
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
    /// Give it silence for a short time without sound. Never give it what was muted there.
    Silence {
        stream: u32,
        gap: Range<u64>,
    },
    /// The stream gets no more. [`Event::Ended`] comes after its last words.
    Finish {
        stream: u32,
    },
    /// The stream may not give anything any more. Its sound is heard again later.
    Forget {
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
    /// This is the last action. Store that nothing is left to do, but only when it `is_whole`. Otherwise some sound didn't
    /// become text, and the next start tries that again.
    Complete {
        is_whole: bool,
    },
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

/// Whose mute it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutedBy {
    App,
    Steno,
    /// The owner dictates, and Steno can't read whether the app is muted. A dictation is private until that is known.
    Dictation,
}

/// What the window shows beside the transcript and the Notes.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub phase: Phase,
    pub muted_by: Option<MutedBy>,
    /// Whether to show Steno's own mute: without one in the app, when that can't be read, and to turn it off again.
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
    sources: Vec<Source>,
    app_mute: AppMute,
    /// The owner used Steno's mute.
    own_mute: bool,
    /// The app was muted when its mute could be read for the last time.
    carried_mute: bool,
    dictates: bool,
    room: Room,
    reminds: bool,
    is_disk_full: bool,

    /// The number of the last stream, and the Sources of those that didn't end yet.
    last_stream: u32,
    streams: BTreeMap<u32, SourceId>,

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
    is_owner: bool,
    is_steady: bool,
    /// Sound that is on the disk and that no stream has yet.
    unheard: VecDeque<Range<u64>>,
    /// Sound that a stream got. When that breaks, it goes back.
    given: Vec<Range<u64>>,
    /// The stream that gets its sound now, and up to where it has it.
    stream: Option<(u32, u64)>,
    /// How often a stream broke without any new word, from which moment on, and when the next one may start.
    failures: u32,
    failed_at: u64,
    rests_until: Duration,
    /// Where its last sound ended, muted or not, and when that came. A hole after this is worth showing.
    until: u64,
    last_sound: Duration,
    is_silent: bool,
    lost: Option<Lost>,
}

/// A turn on its way through the model, piece by piece.
struct Cleaning {
    turn: Turn,
    /// Its text with the owner's own words, and how much of that is in `clean`.
    text: String,
    taken: usize,
    clean: String,
    /// Whether this is its last try.
    is_last: bool,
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
        let mut todo = Vec::new();
        let has_sound = plan.sources.iter().any(|source| !source.sound.is_empty());
        // When Steno stopped. Nothing was missed of somebody who was muted, so their sound doesn't tell.
        let tells = |source: &&Recorded| !(source.is_owner && plan.muted_by.is_some());
        let ends: Vec<_> =
            plan.sources.iter().filter(tells).filter_map(|has| Some((has.source, has.sound.last()?.end))).collect();
        let stopped = ends.iter().map(|(_, end)| *end).max();
        let sources: Vec<_> = plan.sources.into_iter().map(|has| Source::new(has, plan.from, now)).collect();
        if !plan.is_stopped {
            todo.extend(sources.iter().map(|source| Action::Record { source: source.id }));
        }
        let whole = stopped.map(|end| end..plan.from).filter(|gap| gap.end >= gap.start + HOLE);
        // The sound of one side can have been a little behind. What is missing for longer has another reason, such as a mute.
        let until = whole.as_ref().map_or(plan.from, |gap| gap.start);
        let behind = ends.into_iter().map(|(source, end)| (source, end..until.max(end)));
        let behind = behind.filter(|(_, gap)| (HOLE..PAUSE.as_secs() * HOLE).contains(&(gap.end - gap.start)));
        todo.extend(whole.map(|gap| Action::Missing { source: None, gap }));
        todo.extend(behind.map(|(source, gap)| Action::Missing { source: Some(source), gap }));
        let mut call = Self {
            phase: if plan.is_stopped { Phase::Hearing } else { Phase::Recording },
            app_mute: plan.app_mute,
            own_mute: plan.muted_by == Some(MutedBy::Steno),
            carried_mute: plan.muted_by == Some(MutedBy::App) && plan.app_mute == AppMute::Unknown,
            dictates: false,
            room: plan.room,
            reminds: plan.reminds,
            is_disk_full: false,
            last_stream: 0,
            streams: BTreeMap::new(),
            last_ask: 0,
            cleans: plan.cleans,
            lists: plan.lists,
            waiting: VecDeque::new(),
            cleaning: None,
            failed: Vec::new(),
            context: String::new(),
            speakers: Vec::new(),
            has_news: has_sound,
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
            (self.sources.iter().any(|source| source.failures > 0), Trouble::WordsMissing),
            (self.is_notes_unfinished, Trouble::NotesUnfinished),
        ];
        Status {
            phase: self.phase,
            muted_by: self.muted_by(),
            offers_mute: self.has_owner() && (is_unknown || self.app_mute == AppMute::NoApp || self.own_mute),
            reminds: self.reminds,
            room: self.room,
            trouble: lost.chain(others.into_iter().filter_map(|(is_so, trouble)| is_so.then_some(trouble))).collect(),
        }
    }

    /// When to send [`Event::Tick`], unless something else happens before.
    pub fn wake_at(&self) -> Option<Duration> {
        let listens = |source: &&Source| self.phase == Phase::Recording && !source.is_silent;
        let sound = self.sources.iter().filter(listens).map(|source| source.last_sound + PAUSE);
        let rests = self.sources.iter().filter(|source| source.waits_for_a_try(self.phase));
        let rests = rests.map(|source| source.rests_until).filter(|until| !until.is_zero());
        let cleaning = self.cleaning.iter().filter_map(|cleaning| Some(cleaning.asked.as_ref()?.0.until));
        sound.chain(rests).chain(cleaning).chain(self.noting.iter().map(|(asked, _)| asked.until)).min()
    }

    pub fn hear(&mut self, event: Event, now: Duration) -> Vec<Action> {
        let mut todo = Vec::new();
        if let Event::DiskFull(is_full) = event {
            self.is_disk_full = is_full;
        }
        if self.phase == Phase::Complete {
            return todo;
        }
        match event {
            Event::Sound { source, sound } => self.sound(source, sound, now, &mut todo),
            Event::Joined { source, is_owner } => self.join(source, is_owner, now, &mut todo),
            Event::Left { source } => {
                self.sources.iter_mut().filter(|there| there.id == source).for_each(|there| there.finish(&mut todo));
            }
            Event::AppMute(mute) => {
                // A mute goes on when it can't be read any more, so it only ends when somebody ends it.
                self.carried_mute = mute == AppMute::Unknown && (self.carried_mute || self.app_mute == AppMute::On);
                self.app_mute = mute;
            }
            Event::Mute(is_muted) => (self.own_mute, self.carried_mute) = (is_muted, false),
            Event::Dictates(dictates) => self.dictates = dictates,
            Event::Stop if self.phase == Phase::Recording => {
                self.phase = Phase::Stopping;
                // The microphone doesn't wait for a slow disk.
                todo.extend([Action::StopRecording, Action::SaveStopped]);
            }
            Event::Stopped if self.phase == Phase::Stopping => {
                self.phase = Phase::Hearing;
                // Whatever broke gets some more tries.
                self.sources.iter_mut().for_each(|source| source.failures = source.failures.min(1));
            }
            Event::Stop | Event::Stopped => {}
            Event::Turn(turn) => {
                self.has_news = true;
                let source = self.sources.iter_mut().find(|source| source.id == turn.id.source);
                source.filter(|source| turn.start >= source.failed_at).into_iter().for_each(|it| it.failures = 0);
                self.add_turn(turn);
            }
            Event::Ended { stream, missing_from } => self.ended(stream, missing_from, now, &mut todo),
            Event::Cleaned { ask, answer } => self.cleaned(ask, answer.as_deref()),
            Event::Noted { ask, noted } => self.noted(ask, noted, &mut todo),
            Event::Room(room) => self.room = room,
            Event::Lost { source, why } => {
                self.sources.iter_mut().filter(|there| there.id == source).for_each(|there| there.lost = why);
            }
            Event::Reminded => self.reminds = false,
            Event::DiskFull(_) | Event::Tick => {}
        }
        self.advance(now, &mut todo);
        todo
    }

    fn has_owner(&self) -> bool {
        self.sources.iter().any(|source| source.is_owner)
    }

    fn muted_by(&self) -> Option<MutedBy> {
        let by_app = self.carried_mute || self.app_mute == AppMute::On;
        let by = match () {
            () if self.own_mute => Some(MutedBy::Steno),
            () if by_app => Some(MutedBy::App),
            () => (self.dictates && self.is_mute_unknown()).then_some(MutedBy::Dictation),
        };
        by.filter(|_| self.has_owner())
    }

    /// Whether a dictation stays out of the Call: as long as nobody can say that the owner is muted there.
    pub fn leaves_dictations_out(&self) -> bool {
        self.is_mute_unknown()
    }

    fn is_mute_unknown(&self) -> bool {
        self.has_owner() && self.app_mute == AppMute::Unknown
    }

    fn join(&mut self, id: SourceId, is_owner: bool, now: Duration, todo: &mut Vec<Action>) {
        if self.phase != Phase::Recording {
            return;
        }
        todo.push(Action::Record { source: id });
        if self.sources.iter().all(|source| source.id != id) {
            let new = Recorded { source: id, is_owner, is_steady: false, sound: Vec::new(), heard_until: 0 };
            self.sources.push(Source::new(new, 0, now));
        }
    }

    fn sound(&mut self, id: SourceId, sound: Range<u64>, now: Duration, todo: &mut Vec<Action>) {
        let is_muted = self.muted_by().is_some();
        let is_recording = self.phase <= Phase::Stopping;
        let source = self.sources.iter_mut().find(|source| source.id == id).filter(|_| is_recording);
        let Some(source) = source else { return };
        (source.last_sound, source.is_silent) = (now, false);
        if source.is_steady && sound.start >= source.until + HOLE {
            todo.push(Action::Missing { source: Some(id), gap: source.until..sound.start });
        }
        source.until = sound.end;
        if source.is_owner && is_muted {
            return source.finish(todo);
        }
        todo.push(Action::Write { source: id, sound: sound.clone() });
        source.queue(sound);
    }

    fn ended(&mut self, stream: u32, missing_from: Option<u64>, now: Duration, todo: &mut Vec<Action>) {
        let Some(id) = self.streams.remove(&stream) else { return };
        let Some(source) = self.sources.iter_mut().find(|source| source.id == id) else { return };
        source.stream.take_if(|(current, _)| *current == stream);
        let Some(from) = missing_from else {
            source.failures = 0;
            return;
        };
        // A stream after this one would give its words too early.
        self.streams.retain(|stream, other| {
            let stays = *other != id;
            todo.extend((!stays).then_some(Action::Forget { stream: *stream }));
            stays
        });
        source.put_back(from);
        source.failures = if from > source.failed_at { 1 } else { source.failures + 1 };
        source.failed_at = from;
        let rest = Duration::from_secs(1 << source.failures.min(6)).min(LONGEST_REST);
        source.rests_until = now + rest;
    }

    fn add_turn(&mut self, turn: Turn) {
        let place = self.waiting.partition_point(|there| (there.start, there.id) < (turn.start, turn.id));
        self.waiting.insert(place, turn);
    }

    /// Does whatever has become possible.
    fn advance(&mut self, now: Duration, todo: &mut Vec<Action>) {
        self.time_out(now, todo);
        self.make_room(todo);
        self.listen(now, todo);
        let is_heard = self.streams.is_empty()
            && self.sources.iter().all(|source| source.unheard.is_empty() || source.failures >= MOST_FAILURES);
        if self.phase == Phase::Hearing && is_heard {
            self.phase = Phase::Tidying;
        }
        if self.phase == Phase::Tidying {
            std::mem::take(&mut self.failed).into_iter().for_each(|turn| self.add_turn(turn));
        }
        self.clean(now, todo);
        self.note(now, todo);
    }

    fn time_out(&mut self, now: Duration, todo: &mut Vec<Action>) {
        for source in &mut self.sources {
            if source.rests_until <= now {
                source.rests_until = Duration::ZERO;
            }
            if self.phase == Phase::Recording && source.last_sound + PAUSE <= now {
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

    /// Gives the speech model everything that waits. Whoever has waited longest gets the next free stream.
    fn listen(&mut self, now: Duration, todo: &mut Vec<Action>) {
        let phase = self.phase;
        let mut sources: Vec<_> = self.sources.iter_mut().collect();
        sources.sort_by_key(|source| source.unheard.front().map(|sound| sound.start));
        for source in sources {
            if self.room < Room::Speech {
                source.finish(todo);
                continue;
            }
            // A stream that runs already goes on until its end, whatever broke before it.
            let rests = source.rests_until > now || !source.waits_for_a_try(phase);
            if source.failures > 0 && source.stream.is_none() && rests {
                continue;
            }
            while let Some(sound) = source.unheard.front().cloned() {
                let Some((stream, until)) = &mut source.stream else {
                    if self.streams.len() == MOST_STREAMS {
                        break;
                    }
                    self.last_stream += 1;
                    self.streams.insert(self.last_stream, source.id);
                    source.stream = Some((self.last_stream, sound.start));
                    todo.push(Action::Listen { stream: self.last_stream, source: source.id, from: sound.start });
                    continue;
                };
                if sound.start > *until + PAUSE.as_secs() * u64::from(SAMPLE_RATE) {
                    source.finish(todo);
                    continue;
                }
                if sound.start > *until {
                    todo.push(Action::Silence { stream: *stream, gap: *until..sound.start });
                }
                *until = sound.end;
                add(&mut source.given, sound.clone());
                todo.push(Action::Hear { stream: *stream, sound });
                source.unheard.pop_front();
            }
            // Nothing follows for now, so its last words can come.
            if source.unheard.is_empty() && (source.is_silent || self.phase == Phase::Hearing) {
                source.finish(todo);
            }
        }
    }

    /// Goes on with the turn that is being cleaned, or with the next one, until the model has something to do.
    fn clean(&mut self, now: Duration, todo: &mut Vec<Action>) {
        while !self.cleans || self.room >= Room::CleanUp {
            if self.cleaning.is_none() {
                let is_last = self.phase == Phase::Tidying;
                self.cleaning = self.waiting.pop_front().map(|turn| {
                    let text = self.lists.correct(&turn.text);
                    Cleaning { turn, text, taken: 0, clean: String::new(), is_last, asked: None }
                });
            }
            let Some(cleaning) = self.cleaning.as_mut().filter(|cleaning| cleaning.asked.is_none()) else { return };
            let rest = &cleaning.text[cleaning.taken..];
            let Some((piece, _)) = clean::next_piece(rest, true) else {
                let Cleaning { turn, clean, .. } = self.cleaning.take().expect("just seen");
                let line = format!("{}\n", self.line(turn.speaker, &clean));
                self.context = end_of(&(std::mem::take(&mut self.context) + &line)).to_owned();
                todo.push(Action::SaveCleaned { turn: turn.id, text: clean });
                continue;
            };
            let (end, piece) = (cleaning.taken + piece.len(), piece.trim().to_owned());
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
            None if cleaning.is_last => cleaning.add(&piece, end),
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
            let is_whole = self.sources.iter().all(|source| source.unheard.is_empty());
            todo.push(Action::Complete { is_whole });
        }
    }
}

impl Source {
    fn new(has: Recorded, from: u64, now: Duration) -> Self {
        let mut source = Self {
            id: has.source,
            is_owner: has.is_owner,
            is_steady: has.is_steady,
            unheard: VecDeque::new(),
            given: Vec::new(),
            stream: None,
            failures: 0,
            failed_at: 0,
            rests_until: Duration::ZERO,
            until: from,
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

    /// Everything that a stream got since this moment waits again.
    fn put_back(&mut self, from: u64) {
        let given = std::mem::take(&mut self.given);
        let back = given.into_iter().map(|sound| sound.start.max(from)..sound.end).filter(|sound| !sound.is_empty());
        let waited = std::mem::take(&mut self.unheard);
        back.chain(waited).for_each(|sound| self.queue(sound));
        self.stream = None;
    }

    /// Whether a stream broke, and another try comes. After the Call there are only a few of those.
    fn waits_for_a_try(&self, phase: Phase) -> bool {
        self.failures > 0 && !self.unheard.is_empty() && (phase <= Phase::Stopping || self.failures < MOST_FAILURES)
    }

    /// Lets the stream give its last words now, because nothing follows on them.
    fn finish(&mut self, todo: &mut Vec<Action>) {
        todo.extend(self.stream.take().map(|(stream, _)| Action::Finish { stream }));
    }

    fn trouble(&self) -> Option<Lost> {
        self.lost.or((self.is_silent && self.is_steady).then_some(Lost::NoSound))
    }
}

impl Cleaning {
    fn add(&mut self, text: &str, end: usize) {
        let space = if self.clean.is_empty() || text.is_empty() { "" } else { " " };
        self.clean += &format!("{space}{text}");
        self.taken = end;
    }
}

/// Adds sound at the end, to the last stretch when it follows on that.
fn add(all: &mut Vec<Range<u64>>, sound: Range<u64>) {
    match all.last_mut().filter(|last| last.end == sound.start) {
        Some(last) => last.end = sound.end,
        None => all.push(sound),
    }
}

fn end_of(text: &str) -> &str {
    &text[text.ceil_char_boundary(text.len().saturating_sub(CONTEXT))..]
}
