//! The Call that is live: it records, or its last words and Notes are still being made.
use super::{
    Change, Desk, Failure, IN_ROOM, Input, Now, Parts, Pressure, Question, Update, Wish,
    gate::{Allowed, Gate, View},
    samples,
    sound::{Sound, read},
};
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    time::{Duration, SystemTime},
};
use steno_core::{
    SAMPLE_RATE,
    call::{Action, AppMute, Call, Event, Lost, MutedBy, Noted, Phase, Plan, Recorded, Room, Status, Trouble},
    clean,
    transcript::{self, Checkpoint, SourceId, Transcript, TurnChange},
    turns::Turns,
};
use steno_mac::{call, microphone};
use steno_notes::{Notes, Request, Said};
use steno_redact::Session;
use steno_store::{Audio, CallId, CallState, Gap, NewSource};

/// What the store knows the microphone by. An app has its bundle ID.
const MICROPHONE: &str = "microphone";
/// How far a sample can hold a little of the ones around it, because every device and the echo canceller blend them: 10
/// milliseconds. A mute, a dictation and the end take that much more on each side.
pub const EDGE: u64 = SAMPLE_RATE as u64 / 100;
/// How often it looks how much memory there is.
const LOOK: Duration = Duration::from_secs(2);
/// After a full disk, it tries again this often.
const RETRY: Duration = Duration::from_secs(1);
/// How often it looks whether sound that waits may be let through.
const PEEK: Duration = Duration::from_millis(20);
/// With less memory than this in GB, Notes wait until the Call is over.
const ENOUGH: u64 = 16;
/// When speech is this far behind, everything else waits until it has nearly caught up.
const BEHIND: u64 = 20 * SAMPLE_RATE as u64;
const CAUGHT_UP: u64 = 5 * SAMPLE_RATE as u64;
/// Sound goes from the disk to the models in pieces of this length.
const PIECE: u64 = 10 * SAMPLE_RATE as u64;
/// How many tokens a question for the Notes takes together with its answer. The prompts are made for this.
pub const TOKENS: usize = 4096;

pub struct Live {
    pub id: CallId,
    rules: Call,
    epoch: u64,
    /// The app that is heard, by its bundle ID.
    app: Option<String>,
    /// The place in the Call where this part of the recording began, and that moment on the clock of the recording.
    from: u64,
    began: u64,
    is_recording: bool,
    /// The recording is over, but not all of its sound was let through yet.
    is_draining: bool,
    sounds: BTreeMap<SourceId, Sound>,
    /// When to look again whether sound may be let through.
    peeks_at: Option<Duration>,
    /// What the rules know of the owner's mute and dictations.
    told: Allowed,
    turns: BTreeMap<SourceId, Turns>,
    streams: BTreeMap<u32, Stream>,

    /// Whose mute the store knows, and whether the owner ended the Call. `None` when that isn't certain.
    kept: Option<(Option<MutedBy>, bool)>,
    stopped_at: Option<SystemTime>,
    /// What the disk had no room for yet, and the streams that ended after it. One that broke has the last safe moment.
    unsaved: VecDeque<(SourceId, transcript::Update)>,
    ended: Vec<(u32, SourceId, Option<Checkpoint>)>,
    is_disk_full: bool,
    saves_at: Duration,
    /// Only the Notes are left, of a Call that was complete already.
    pub is_only_notes: bool,
    /// They can't be made, because there is no model for them.
    lacks_notes: bool,
    /// Everything is done, except that the store doesn't know it. With whether all of it became text.
    completes: Option<bool>,
    is_complete: bool,

    /// The question that is out, and the way back to the private details in it.
    noting: Option<(u64, Request, Option<Session>)>,
    cleaning: Option<u64>,
    status: Status,
    room: Room,
    looks_at: Duration,
    has_news: bool,
}

struct Stream {
    source: SourceId,
    heard_until: u64,
}

/// What happens to the sound from some place on.
#[derive(Clone, Copy)]
enum Door {
    Open(Allowed),
    /// The key to talk went down, and nobody knows yet what for.
    Waits,
    /// The owner ended the Call.
    Shut,
}

impl Live {
    pub fn start<P: Parts>(app: Option<(String, String)>, desk: &mut Desk<P>, now: Duration) -> Option<Self> {
        let title = app.as_ref().map_or(IN_ROOM, |(_, name)| name);
        let at = desk.parts.time();
        let id = desk.store.start_call(title, at);
        let add = |id: &CallId| {
            let microphone = NewSource { key: MICROPHONE, name: "Microphone", is_owner: true, is_steady: true };
            desk.store.add_source(*id, microphone)?;
            match &app {
                Some((key, name)) => {
                    desk.store.add_source(*id, NewSource { key, name, is_owner: false, is_steady: true }).map(drop)
                }
                None => Ok(()),
            }
        };
        let added = id.as_ref().map_or(Ok(()), add);
        match (id, added) {
            (Ok(id), Ok(())) => Self::go(id, true, desk, now),
            (id, added) => {
                // Half a Call would keep every other one from starting.
                if let Ok(id) = id {
                    let _ = desk.store.stop_call(id, at).and_then(|()| desk.store.delete_call(id));
                }
                let error = id.err().or(added.err()).expect("one of both failed");
                desk.log.write(&format!("a Call can't start: {error}"));
                desk.parts.show(Update::NotStarted(error));
                None
            }
        }
    }

    /// Goes on with a Call from the store.
    pub fn go_on<P: Parts>(id: CallId, desk: &mut Desk<P>, now: Duration) -> Option<Self> {
        Self::go(id, false, desk, now)
    }

    fn go<P: Parts>(id: CallId, is_new: bool, desk: &mut Desk<P>, now: Duration) -> Option<Self> {
        if !desk.open(id) {
            return None;
        }
        let stored = desk.write("a Call can't go on", |store| store.call(id))?;
        // Nobody goes on with a turn that was growing. The next one gets another number.
        for source in &stored.sources {
            let growing = desk.pages[&id].transcripts.get(&source.id).and_then(|there| there.growing.as_ref());
            let Some(turn) = growing.map(|turn| turn.id) else { continue };
            let changes = vec![TurnChange::Finished(turn)];
            let update = transcript::Update { changes, pending: String::new(), resume_from: source.resume_from };
            desk.write("a turn can't be finished", |store| store.save_heard(id, source.id, &update))?;
            desk.change(id, Change::Heard(source.id, update));
        }
        let is_only_notes = matches!(stored.state, CallState::Complete(_));
        let ((mut sources, damaged), uncleaned) =
            desk.write("a Call can't go on", |store| Ok((store.recorded(id)?, store.uncleaned(id)?)))?;
        if is_only_notes {
            // All of it is text already.
            sources.iter_mut().for_each(|source| source.sound.clear());
        } else {
            damaged.into_iter().for_each(|gap| desk.miss(id, gap));
        }
        let end = sources.iter().filter_map(|source| Some(source.sound.last()?.end)).max().unwrap_or(0);
        let is_muted = stored.muted_by == Some(MutedBy::Steno);
        // When the last click may be missing in the store, the microphone stays off. Also when Steno was gone for too long,
        // whether the store knows that or not, and when the owner did something just now.
        let goes_on = |desk: &mut Desk<P>| {
            desk.sure.is_sure(id) && !desk.is_over(stored.started_at + super::time(end)) && desk.gate.go_on(is_muted)
        };
        let is_running = stored.state == CallState::Running && (is_new || goes_on(desk));
        let place = |at: SystemTime| samples(at.duration_since(stored.started_at).unwrap_or_default());
        let is_known = |gap: &Gap| gap.source.is_none() && gap.gap.start + u64::from(SAMPLE_RATE) > end;
        let from = match stored.state {
            _ if is_running => place(desk.parts.time()).max(end),
            // It died before the last sound was on the disk. Behind a mute, nobody knows what is missing.
            CallState::Stopped(at) if stored.muted_by.is_none() && !desk.pages[&id].gaps.iter().any(is_known) => {
                place(at).max(end)
            }
            _ => end,
        };
        let app = stored.sources.iter().find(|source| !source.is_owner && source.is_steady).map(|app| app.key.clone());
        desk.epoch += 1;
        let page = &desk.pages[&id];
        let turns = stored.sources.iter().map(|source| {
            let known = page.transcripts.get(&source.id).map_or(&[][..], |transcript| &transcript.turns);
            let turns = new_turns(page.is_alone(source), source.id);
            (source.id, if known.is_empty() { turns } else { turns.resume(known, source.resume_from) })
        });
        let turns = turns.collect();
        let sound = |source: &Recorded| (source.source, Sound::after(source.sound.last().map_or(0, |sound| sound.end)));
        let sounds = sources.iter().map(sound).collect();
        let room = if is_running { most_room(desk) } else { Room::Everything };
        let plan = Plan {
            sources,
            from,
            is_stopped: !is_running,
            // Nobody can read the mute of an app yet.
            app_mute: if app.is_some() { AppMute::Unknown } else { AppMute::NoApp },
            muted_by: stored.muted_by,
            room,
            reminds: is_new && desk.settings.reminds,
            cleans: desk.settings.cleans,
            lists: desk.settings.lists.clone(),
            uncleaned,
        };
        let (rules, todo) = Call::start(plan, now);
        let mut live = Self {
            id,
            status: rules.status(),
            rules,
            epoch: desk.epoch,
            app,
            from,
            began: desk.gate.time(),
            is_recording: false,
            is_draining: false,
            sounds,
            peeks_at: None,
            told: Allowed { is_muted, ..Allowed::default() },
            turns,
            streams: BTreeMap::new(),
            kept: (stored.state != CallState::Running).then_some((stored.muted_by, true)),
            stopped_at: Some(stored.started_at + super::time(end)),
            unsaved: VecDeque::new(),
            ended: Vec::new(),
            is_disk_full: false,
            saves_at: now,
            is_only_notes,
            lacks_notes: false,
            completes: None,
            is_complete: false,
            noting: None,
            cleaning: None,
            room,
            looks_at: now + LOOK,
            has_news: false,
        };
        live.perform(todo, desk, now);
        live.status = live.shown(desk);
        live.save(desk, now);
        desk.change(id, Change::Status(Some(live.status.clone())));
        Some(live)
    }

    pub fn wake_at(&self) -> Duration {
        let saves_at = self.is_disk_full.then_some(self.saves_at);
        let others = [self.rules.wake_at(), saves_at, self.peeks_at];
        others.into_iter().flatten().fold(self.looks_at, Duration::min)
    }

    pub fn phase(&self) -> Phase {
        self.status.phase
    }

    /// Whether its Notes still have to be made some other time.
    pub fn wants_notes(&self) -> bool {
        self.lacks_notes || self.rules.status().trouble.contains(&Trouble::NotesUnfinished)
    }

    /// Whether some of its sound is still on its way.
    pub fn is_recording(&self) -> bool {
        self.is_recording || self.is_draining
    }

    /// Whether another Call can take its place without a loss.
    pub fn can_wait(&self) -> bool {
        !self.is_recording() && self.unsaved.is_empty() && !self.has_unsaved_sound()
    }

    pub fn has_unsaved_sound(&self) -> bool {
        self.sounds.values().any(Sound::is_unsaved)
    }

    pub fn is_over(&self) -> bool {
        self.is_complete
    }

    pub fn has_room_for_papers(&self) -> bool {
        self.room == Room::Everything && self.phase() != Phase::Hearing
    }

    /// Whether there is too little memory for Tab beside this. On a small Mac, the Notes need it for themselves.
    pub fn needs_memory<P>(&self, desk: &Desk<P>) -> bool {
        desk.settings.memory < ENOUGH || self.room < Room::Everything
    }

    /// Its number when the Notes grew since the last time that somebody asked.
    pub fn take_news(&mut self) -> Option<CallId> {
        std::mem::take(&mut self.has_news).then_some(self.id)
    }

    pub fn now<P>(&self, desk: &Desk<P>) -> Option<Now> {
        let page = desk.pages.get(&self.id)?;
        let Status { phase, muted_by, offers_mute, .. } = self.status;
        Some(Now { id: self.id, title: page.title.clone(), started_at: page.started_at, phase, muted_by, offers_mute })
    }

    /// Leaves the Call as it is. It can go on from the store at any time.
    pub fn let_go<P: Parts>(&mut self, desk: &mut Desk<P>) {
        self.streams.keys().for_each(|stream| desk.parts.forget(self.tag(u64::from(*stream))));
        let asks = self.noting.take().map(|(ask, ..)| ask).into_iter().chain(self.cleaning.take());
        asks.for_each(|ask| desk.parts.stop(self.tag(ask)));
        if std::mem::take(&mut self.is_recording) {
            desk.parts.stop_recording(desk.gate.time());
        }
        self.is_draining = false;
        self.save_sound(desk).unwrap_or_else(|error| {
            desk.log.write(&format!("the end of the sound of a Call isn't kept: {error}"));
        });
    }

    /// Keeps the numbers of this Call apart from those of another.
    fn tag(&self, number: u64) -> u64 {
        self.epoch << 32 | number
    }

    fn untag(&self, tagged: u64) -> Option<u64> {
        (tagged >> 32 == self.epoch).then_some(tagged & u64::from(u32::MAX))
    }

    /// The place in the Call of a moment on the clock of the recording.
    fn place(&self, moment: u64) -> u64 {
        self.from + call::place(self.began, moment)
    }

    pub fn hear<P: Parts>(&mut self, input: Input, desk: &mut Desk<P>, now: Duration) {
        match input {
            Input::Wish(Wish::Reminded) => self.tell(Event::Reminded, desk, now),
            Input::Sound { call, event } if call == self.epoch => self.sound(event, desk, now),
            Input::Stopped(call) if call == self.epoch => (self.is_recording, self.is_draining) = (false, true),
            Input::Heard { stream, heard } => {
                let number = self.untag(stream).map(|stream| stream as u32);
                if let Some(stream) = number.and_then(|number| self.streams.get_mut(&number)) {
                    stream.heard_until = heard.heard_until;
                    let source = stream.source;
                    let updates = self.turns.get_mut(&source).map(|turns| heard.tell(turns)).unwrap_or_default();
                    self.unsaved.extend(updates.into_iter().map(|update| (source, update)));
                }
            }
            Input::Ended { stream, is_whole } => self.stream_ended(stream, is_whole),
            Input::Cleaned { ask, answer } => {
                if let Some(ask) = self.untag(ask) {
                    self.cleaning.take_if(|cleaning| *cleaning == ask);
                    self.tell(Event::Cleaned { ask, answer }, desk, now);
                }
            }
            Input::Answered { ask, answer } => {
                let asked = self.untag(ask).and_then(|ask| self.noting.take_if(|(noting, ..)| *noting == ask));
                if let Some((ask, request, way_back)) = asked {
                    let noted = self.noted(&request, way_back.as_ref(), answer, desk);
                    self.tell(Event::Noted { ask, noted }, desk, now);
                }
            }
            Input::Tick => {
                self.look(desk, now);
                self.tell(Event::Tick, desk, now);
            }
            _ => {}
        }
        // A click changed the gate already, and what comes in here only wakes this up.
        if self.phase() == Phase::Recording && self.ended_at(&desk.gate).is_some() {
            self.tell(Event::Stop, desk, now);
        }
        self.let_through(desk, now);
        if self.is_draining && self.peeks_at.is_none() {
            self.is_draining = false;
            self.tell(Event::Stopped, desk, now);
        }
        self.save(desk, now);
        self.show(desk);
    }

    /// When the owner ended the Call.
    fn ended_at(&self, gate: &Gate) -> Option<u64> {
        let View { first, changes, .. } = gate.since(self.began);
        if first.is_on { changes.iter().find(|(_, then)| !then.is_on).map(|(at, _)| *at) } else { Some(self.began) }
    }

    fn stream_ended(&mut self, stream: u64, is_whole: bool) {
        let Some(number) = self.untag(stream).map(|stream| stream as u32) else { return };
        let Some(Stream { source, .. }) = self.streams.remove(&number) else { return };
        if !is_whole {
            // As after a crash: what is certain stays, and the rest is heard again from there.
            let safe = self.turns.remove(&source).map(Turns::break_off);
            let from = safe.as_ref().map(|update| update.resume_from);
            self.unsaved.extend(safe.map(|update| (source, update)));
            self.ended.push((number, source, from));
            return;
        }
        if let Some(turns) = self.turns.get_mut(&source) {
            // No word follows on the last one, so its turn is over. The next stream starts afresh.
            self.unsaved.push_back((source, turns.finish()));
        }
        self.ended.push((number, source, None));
    }

    /// What the window shows. The button answers at once, also when the sound from before the click is still on its way.
    fn shown<P>(&self, desk: &Desk<P>) -> Status {
        let mut status = self.rules.status();
        if status.phase == Phase::Recording {
            let Allowed { is_muted, dictates, .. } = desk.gate.now();
            status.muted_by = match status.muted_by {
                _ if is_muted => Some(MutedBy::Steno),
                Some(MutedBy::App) => Some(MutedBy::App),
                _ => (dictates && self.rules.leaves_dictations_out()).then_some(MutedBy::Dictation),
            };
        }
        status
    }

    fn show<P: Parts>(&mut self, desk: &mut Desk<P>) {
        let status = self.shown(desk);
        if status != self.status {
            self.status = status.clone();
            desk.change(self.id, Change::Status(Some(status)));
        }
    }

    fn tell<P: Parts>(&mut self, event: Event, desk: &mut Desk<P>, now: Duration) {
        let todo = self.rules.hear(event, now);
        self.perform(todo, desk, now);
    }

    /// Does everything in order. What goes wrong at once comes after the rest.
    fn perform<P: Parts>(&mut self, todo: Vec<Action>, desk: &mut Desk<P>, now: Duration) {
        let events: Vec<_> = todo.into_iter().filter_map(|action| self.act(action, desk)).collect();
        for event in events {
            self.tell(event, desk, now);
        }
    }

    fn act<P: Parts>(&mut self, action: Action, desk: &mut Desk<P>) -> Option<Event> {
        match action {
            Action::Record { source } => {
                // One recording has both sides.
                if self.is_recording {
                    return None;
                }
                // The owner ended it before it began. The next thing that comes in here finds that.
                if !desk.gate.now().is_on {
                    return Some(Event::Lost { source, why: Some(Lost::NoSound) });
                }
                match desk.parts.record(self.epoch, self.app.as_deref()) {
                    Ok(began) => (self.is_recording, self.began) = (true, began),
                    Err(error) => {
                        use steno_mac::Error::*;
                        desk.log.write(&format!("a Call can't be heard: {error}"));
                        let is_forbidden = matches!(error, NoMicrophonePermission | NoAppSoundPermission);
                        let why = Some(if is_forbidden { Lost::NoPermission } else { Lost::NoSound });
                        return Some(Event::Lost { source, why });
                    }
                }
            }
            Action::StopRecording if self.is_recording => {
                desk.parts.stop_recording(self.ended_at(&desk.gate).unwrap_or(desk.gate.time()));
            }
            Action::StopRecording => return Some(Event::Stopped),
            Action::Write { source, sound } => self.sounds.entry(source).or_default().keep(&sound),
            Action::Missing { source, gap } => desk.miss(self.id, Gap { source, gap }),
            Action::Listen { stream, source, from } => {
                let page = &desk.pages[&self.id];
                let is_alone = page.source(source).is_some_and(|source| page.is_alone(source));
                // Without the Speakers model, everybody would be the same person.
                let is_several = !is_alone && desk.parts.tells_people_apart();
                self.turns.get_mut(&source).into_iter().for_each(|turns| turns.leave_open(!is_alone && !is_several));
                self.streams.insert(stream, Stream { source, heard_until: from });
                desk.parts.listen(self.tag(stream.into()), (self.id, source), is_several, from);
            }
            Action::Hear { stream, sound } => self.give(stream, sound, desk),
            Action::Silence { stream, gap } => {
                let silence = vec![0.; (gap.end - gap.start) as usize];
                desk.parts.hear(self.tag(stream.into()), &silence);
            }
            Action::Finish { stream } => desk.parts.finish(self.tag(stream.into())),
            Action::Forget { stream } => {
                self.streams.remove(&stream);
                desk.parts.forget(self.tag(stream.into()));
            }
            Action::Clean { ask, context, piece } => {
                let language = desk.parts.language(&piece);
                let prompt = clean::prompt(&desk.settings.lists, &context, &piece, language.as_deref());
                self.cleaning = Some(ask);
                desk.parts.clean(self.tag(ask), prompt);
            }
            Action::StopCleaning { ask } => {
                self.cleaning = None;
                desk.parts.stop(self.tag(ask));
            }
            Action::SaveCleaned { turn, text } => {
                let (id, cleaned) = (self.id, text.clone());
                desk.keep(id, format!("cleaned {turn:?}"), move |store| store.save_cleaned(id, turn, &cleaned));
                desk.change(self.id, Change::Cleaned(turn, text));
            }
            Action::Note { ask, is_last } => return self.note(ask, is_last, desk),
            Action::StopNoting { ask } => {
                self.noting = None;
                desk.parts.stop(self.tag(ask));
            }
            Action::SaveStopped => self.stopped_at = Some(desk.parts.time()),
            Action::Complete { is_whole } => self.completes = Some(is_whole),
        }
        None
    }

    /// Keeps everything that isn't in the store yet. What the disk refuses stays in memory, and is tried again.
    fn save<P: Parts>(&mut self, desk: &mut Desk<P>, now: Duration) {
        if self.is_disk_full && self.saves_at > now {
            return;
        }
        let (state, sound, words) = (self.save_state(desk), self.save_sound(desk), self.save_words(desk, now));
        let mut result = state.and(sound).and(words);
        if let Some(is_whole) = self.completes.filter(|_| result.is_ok() && !desk.is_late(self.id)) {
            // Words that still come can need Notes as well.
            let has_notes = is_whole && !self.wants_notes();
            let notes = if has_notes { desk.store.set_has_notes(self.id) } else { Ok(()) };
            let complete =
                |()| if is_whole { desk.store.complete_call(self.id) } else { desk.store.set_misses_words(self.id) };
            result = notes.and_then(complete);
            self.is_complete = result.is_ok();
        }
        self.saves_at = now + RETRY;
        let is_full = result.is_err();
        if std::mem::replace(&mut self.is_disk_full, is_full) != is_full {
            if let Err(error) = result {
                desk.log.write(&format!("a Call isn't kept: {error}"));
            }
            self.tell(Event::DiskFull(is_full), desk, now);
        }
    }

    /// Whether it is still on, and whose mute holds. A crash may never undo a click.
    fn save_state<P: Parts>(&mut self, desk: &mut Desk<P>) -> steno_store::Result<()> {
        let muted_by = self.shown(desk).muted_by.filter(|by| *by != MutedBy::Dictation);
        let is_stopped = self.phase_now() > Phase::Recording;
        if self.kept == Some((muted_by, is_stopped)) || self.kept.is_some_and(|(_, was_stopped)| was_stopped) {
            return Ok(());
        }
        self.kept = None;
        // As long as this mark is gone, a restart leaves the microphone off.
        let doubted = desk.gate.doubt();
        desk.store.set_muted_by(self.id, muted_by)?;
        if is_stopped {
            desk.store.stop_call(self.id, self.stopped_at.unwrap_or_else(|| desk.parts.time()))?;
            doubted?;
        } else {
            desk.gate.vouch(self.id, self.began, muted_by == Some(MutedBy::Steno))?;
        }
        self.kept = Some((muted_by, is_stopped));
        Ok(())
    }

    fn phase_now(&self) -> Phase {
        self.rules.status().phase
    }

    fn save_sound<P: Parts>(&mut self, desk: &mut Desk<P>) -> steno_store::Result<()> {
        let mut result = Ok(());
        for (source, sound) in self.sounds.iter_mut().filter(|(_, sound)| sound.is_unsaved()) {
            let open = || desk.store.record(Audio::Call(self.id, *source));
            let written = if self.is_recording { sound.write(open) } else { sound.finish(open) };
            if written.is_ok() {
                let lost = sound.take_lost().into_iter();
                lost.for_each(|gap| desk.miss(self.id, Gap { source: Some(*source), gap }));
            }
            result = result.and(written);
        }
        result
    }

    /// Gives this sound to the models, from memory or else from the disk.
    fn give<P: Parts>(&self, stream: u32, range: Range<u64>, desk: &mut Desk<P>) {
        let Some(source) = self.streams.get(&stream).map(|stream| stream.source) else { return };
        let mut at = range.start;
        while at < range.end {
            let piece = at..range.end.min(at + PIECE);
            at = piece.end;
            let found = self.sounds.get(&source).and_then(|sound| sound.clear.read(&piece));
            let (samples, damaged) = found.map(|samples| (samples, Vec::new())).unwrap_or_else(|| {
                let clear = |microphone: &[f32], app: &[f32]| desk.parts.clear_again(microphone, app);
                let read = read(&desk.store, self.id, source, &piece, clear);
                let read = read.inspect_err(|error| {
                    desk.log.write(&format!("the sound of a Call can't be read: {error}"));
                });
                read.unwrap_or_else(|_| (vec![0.; (piece.end - piece.start) as usize], vec![piece.clone()]))
            });
            damaged.into_iter().for_each(|gap| desk.miss(self.id, Gap { source: Some(source), gap }));
            desk.parts.hear(self.tag(stream.into()), &samples);
        }
    }

    fn sound<P: Parts>(&mut self, event: call::Event, desk: &mut Desk<P>, now: Duration) {
        let from = self.from;
        let placed = |chunk: microphone::Chunk| microphone::Chunk { at: from + chunk.at, ..chunk };
        let ids =
            |is_owner| desk.pages[&self.id].sources.iter().find(|source| source.is_owner == is_owner).map(|it| it.id);
        let (microphone, app) = (ids(true), ids(false));
        let sounds = &mut self.sounds;
        fn side(sounds: &mut BTreeMap<SourceId, Sound>, source: Option<SourceId>) -> Option<&mut Sound> {
            Some(sounds.entry(source?).or_default())
        }
        match event {
            call::Event::Microphone(microphone::Event::Audio(chunk)) => {
                // It comes again a moment later, without echo.
                if let Some(sound) = side(sounds, microphone) {
                    sound.raw.add(placed(chunk));
                }
            }
            call::Event::Voice(chunk) => {
                if let Some(sound) = side(sounds, microphone) {
                    sound.come(placed(chunk));
                }
            }
            call::Event::App(microphone::Event::Audio(chunk)) => {
                if let Some(sound) = side(sounds, app) {
                    sound.raw.add(placed(chunk.clone()));
                    sound.come(placed(chunk));
                }
            }
            call::Event::Microphone(microphone::Event::Device(name)) => {
                let why = name.is_none().then_some(Lost::NoSound);
                self.lost(microphone, why, desk, now);
            }
            call::Event::App(microphone::Event::Device(name)) => {
                let is_open = self.app.as_ref().is_some_and(|app| desk.parts.is_open(app));
                let why = name.is_none().then_some(if is_open { Lost::NoSound } else { Lost::AppQuit });
                self.lost(app, why, desk, now);
            }
            call::Event::IsTooQuiet(_) => {}
        }
    }

    fn lost<P: Parts>(&mut self, source: Option<SourceId>, why: Option<Lost>, desk: &mut Desk<P>, now: Duration) {
        if let Some(source) = source {
            self.tell(Event::Lost { source, why }, desk, now);
        }
    }

    /// What happens to the sound of one side, from which place on. The first one is about the start.
    fn doors(&self, is_owner: bool, gate: &Gate) -> Vec<(u64, Door)> {
        let leaves_dictations_out = self.rules.leaves_dictations_out();
        let View { first, changes, unknown_from } = gate.since(self.began);
        let mut doors = Vec::new();
        for (at, allowed) in std::iter::once((self.began, first)).chain(changes) {
            doors.push((self.place(at), if allowed.is_on { Door::Open(allowed) } else { Door::Shut }));
            // What was allowed after the end is about the next Call.
            if !allowed.is_on {
                break;
            }
        }
        if let Some(at) = unknown_from.map(|at| self.place(at)).filter(|_| is_owner && leaves_dictations_out) {
            // Talk may have begun at the same moment, and that also waits.
            doors.retain(|(place, _)| *place < at);
            doors.push((at, Door::Waits));
        }
        let is_closed = |door: Door| match door {
            Door::Open(allowed) => is_owner && (allowed.is_muted || allowed.dictates && leaves_dictations_out),
            Door::Waits | Door::Shut => true,
        };
        let (mut last, mut was_closed) = (0, false);
        for (place, door) in &mut doors {
            *place = match (was_closed, is_closed(*door)) {
                (false, true) => place.saturating_sub(EDGE),
                (true, false) => *place + EDGE,
                _ => *place,
            };
            *place = last.max(*place);
            (last, was_closed) = (*place, is_closed(*door));
        }
        doors[0].0 = 0;
        doors
    }

    /// Gives new sound to the rules, piece by piece, as far as the owner let it be heard.
    fn let_through<P: Parts>(&mut self, desk: &mut Desk<P>, now: Duration) {
        self.peeks_at = None;
        let sides: Vec<_> = desk.pages[&self.id].sources.iter().map(|source| (source.id, source.is_owner)).collect();
        for (source, is_owner) in sides {
            if self.sounds.get(&source).is_none_or(|sound| sound.coming.is_empty()) {
                continue;
            }
            let doors = self.doors(is_owner, &desk.gate);
            while let Some(range) = self.sounds.get_mut(&source).and_then(|sound| sound.coming.pop_front()) {
                let next = doors.partition_point(|(from, _)| *from <= range.start);
                let part = range.start..doors.get(next).map_or(range.end, |(from, _)| range.end.min(*from));
                let sound = self.sounds.entry(source).or_default();
                match doors[next - 1].1 {
                    Door::Waits => {
                        sound.coming.push_front(range);
                        self.peeks_at = Some(now + PEEK);
                        break;
                    }
                    Door::Shut => sound.drop(&part),
                    Door::Open(allowed) => {
                        if is_owner && allowed.is_muted != self.told.is_muted {
                            self.tell(Event::Mute(allowed.is_muted), desk, now);
                        }
                        if is_owner && allowed.dictates != self.told.dictates {
                            self.tell(Event::Dictates(allowed.dictates), desk, now);
                        }
                        self.told = if is_owner { allowed } else { self.told };
                        self.pass(source, part.clone(), desk, now);
                    }
                }
                if part.end < range.end {
                    self.sounds.entry(source).or_default().coming.push_front(part.end..range.end);
                }
            }
        }
    }

    fn pass<P: Parts>(&mut self, source: SourceId, range: Range<u64>, desk: &mut Desk<P>, now: Duration) {
        if range.is_empty() {
            return;
        }
        let todo = self.rules.hear(Event::Sound { source, sound: range.clone() }, now);
        let is_kept = todo.iter().any(|action| matches!(action, Action::Write { .. }));
        self.perform(todo, desk, now);
        let sound = self.sounds.entry(source).or_default();
        sound.end = range.end;
        if !is_kept {
            // It was muted, so it stays nowhere.
            sound.drop(&range);
        }
        sound.forget_old();
    }

    /// Stores the words that came, in order. The rules only hear about a turn that is stored.
    fn save_words<P: Parts>(&mut self, desk: &mut Desk<P>, now: Duration) -> steno_store::Result<()> {
        while let Some((source, update)) = self.unsaved.pop_front() {
            let known = desk.pages[&self.id].transcripts.get(&source);
            let is_same = known.is_some_and(|known| known.pending == update.pending) && update.changes.is_empty();
            if let Err(error) = desk.store.save_heard(self.id, source, &update) {
                self.unsaved.push_front((source, update));
                return Err(error);
            }
            if is_same {
                continue;
            }
            let finished = update.changes.iter().filter_map(|change| match change {
                TurnChange::Finished(id) => Some(*id),
                _ => None,
            });
            let finished: Vec<_> = finished.collect();
            desk.change(self.id, Change::Heard(source, update));
            for id in finished {
                if let Some(turn) = desk.pages[&self.id].turn(id).cloned() {
                    self.tell(Event::Turn(turn), desk, now);
                }
            }
        }
        for (stream, source, broke_at) in std::mem::take(&mut self.ended) {
            if let Some(safe) = broke_at {
                let page = &desk.pages[&self.id];
                let is_alone = page.source(source).is_some_and(|source| page.is_alone(source));
                let known = page.transcripts.get(&source).map_or(&[][..], |Transcript { turns, .. }| turns);
                self.turns.insert(source, new_turns(is_alone, source).resume(known, safe));
            }
            self.tell(Event::Ended { stream, missing_from: broke_at.map(|safe| safe.moment) }, desk, now);
        }
        Ok(())
    }

    fn note<P: Parts>(&mut self, ask: u64, is_last: bool, desk: &mut Desk<P>) -> Option<Event> {
        let nothing = Some(Event::Noted { ask, noted: Noted::Nothing });
        let page = &desk.pages[&self.id];
        let Some(model) = desk.settings.notes.clone() else {
            self.lacks_notes = !page.turns().is_empty();
            return nothing;
        };
        self.lacks_notes = false;
        let mut notes = page.notes.clone();
        let now = page.end();
        let request =
            desk.with_call(self.id, |call, _| if is_last { notes.after(call) } else { notes.during(call, now) });
        if notes != desk.pages[&self.id].notes {
            desk.save_notes(self.id, notes);
        }
        let Some(request) = request else { return nothing };
        let (text, way_back) = desk.hide(self.id, &model, &request.text, &[]);
        let question = Question {
            system: request.system.clone(),
            text,
            schema: request.schema.clone(),
            max_tokens: request.max_tokens,
            project: None,
        };
        self.noting = Some((ask, request, way_back));
        desk.parts.ask(self.tag(ask), &model, question);
        None
    }

    fn noted<P: Parts>(
        &mut self,
        request: &Request,
        way_back: Option<&Session>,
        answer: Result<super::Answer, Failure>,
        desk: &mut Desk<P>,
    ) -> Noted {
        let text = match answer {
            Ok(answer) => super::restore(way_back, &answer.text).0,
            // An empty answer makes the next question shorter.
            Err(Failure::TooLong) => String::new(),
            Err(why) => {
                self.notes_failed(Some(why), desk);
                return Noted::Failed;
            }
        };
        self.notes_failed(None, desk);
        let mut notes = desk.pages[&self.id].notes.clone();
        if let Err(error) = notes.take(request, &text) {
            desk.log.write(&format!("an answer for the Notes is of no use: {error}"));
        }
        desk.save_notes(self.id, notes);
        self.has_news = true;
        Noted::Answered
    }

    fn notes_failed<P: Parts>(&self, why: Option<Failure>, desk: &mut Desk<P>) {
        if desk.pages[&self.id].notes_failed != why {
            desk.change(self.id, Change::NotesFailed(why));
        }
    }

    /// Another model makes the Notes from now on. The one from before stops at once, and what it was asked is asked again.
    pub fn stop_noting<P: Parts>(&mut self, desk: &mut Desk<P>, now: Duration) {
        self.notes_failed(None, desk);
        if let Some((ask, ..)) = self.noting.take() {
            desk.parts.stop(self.tag(ask));
            self.tell(Event::Noted { ask, noted: Noted::Answered }, desk, now);
        }
    }

    /// Looks how much memory there is, and how far speech is.
    fn look<P: Parts>(&mut self, desk: &mut Desk<P>, now: Duration) {
        if self.looks_at > now {
            return;
        }
        self.looks_at = now + LOOK;
        let behind = |stream: &Stream| self.sounds[&stream.source].end.saturating_sub(stream.heard_until);
        let behind = self.streams.values().map(behind).max().unwrap_or(0);
        let is_behind = behind > if self.room <= Room::Speech { CAUGHT_UP } else { BEHIND };
        let most = if self.phase() == Phase::Recording { most_room(desk) } else { Room::Everything };
        let most = match desk.parts.pressure() {
            Pressure::None => most,
            Pressure::Some => most.min(Room::CleanUp),
            Pressure::Much => most.min(Room::Speech),
        };
        let room = if is_behind { most.min(Room::Speech) } else { most };
        if std::mem::replace(&mut self.room, room) != room {
            self.tell(Event::Room(room), desk, now);
        }
    }
}

fn most_room<P>(desk: &Desk<P>) -> Room {
    if desk.settings.memory >= ENOUGH { Room::Everything } else { Room::CleanUp }
}

fn new_turns(is_alone: bool, source: SourceId) -> Turns {
    if is_alone { Turns::one_person(source) } else { Turns::new(source) }
}

impl<P: Parts> Desk<P> {
    /// Shows a Call to those who ask models about it.
    pub(super) fn with_call<T>(&mut self, call: CallId, ask: impl FnOnce(&steno_notes::Call, &Notes) -> T) -> T {
        let page = &self.pages[&call];
        let turns = page.turns();
        let names: Vec<_> = turns.iter().map(|turn| page.name(turn.speaker)).collect();
        let said = turns.iter().zip(&names).map(|(turn, name)| Said {
            turn: turn.id,
            start: turn.start,
            speaker: name,
            text: page.cleaned.get(&turn.id).unwrap_or(&turn.text),
        });
        let said: Vec<_> = said.collect();
        let text = said.iter().map(|said| said.text).collect::<Vec<_>>().join("\n");
        let language = self.parts.language(&text).unwrap_or("the language of the conversation".into());
        let language = Some(language.as_str());
        ask(&steno_notes::Call { turns: &said, lists: &self.settings.lists, language, room: TOKENS }, &page.notes)
    }
}
