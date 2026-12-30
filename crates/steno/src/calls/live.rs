//! The Call that is live: it records, or its last words and Notes are still being made.
use super::{
    Change, Desk, Failure, IN_ROOM, Input, Now, Parts, Pressure, Question, Update, Wish, samples, sound::Sound,
};
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    time::Duration,
};
use steno_core::{
    SAMPLE_RATE,
    call::{Action, AppMute, Call, Event, Lost, MutedBy, Noted, Phase, Plan, Recorded, Room, Status},
    clean,
    transcript::{self, SourceId, TurnChange},
    turns::Turns,
};
use steno_mac::{call, microphone};
use steno_notes::{Notes, Request, Said};
use steno_store::{Audio, CallId, CallState, Error, NewSource, Store};

/// What the store knows the microphone by. An app has its bundle ID.
const MICROPHONE: &str = "microphone";
/// How often it looks how much memory there is.
const LOOK: Duration = Duration::from_secs(2);
/// After a full disk, it tries again this often.
const RETRY: Duration = Duration::from_secs(1);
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
    /// The moment in the recording where this part of it began, and when that was.
    from: u64,
    began: Duration,
    is_recording: bool,
    sounds: BTreeMap<SourceId, Sound>,
    turns: BTreeMap<SourceId, Turns>,
    streams: BTreeMap<u32, Stream>,
    /// When the owner muted and unmuted, for sound that is still on its way.
    mutes: VecDeque<(u64, bool)>,
    /// What the disk had no room for yet, and the streams that ended after it.
    unsaved: VecDeque<(SourceId, transcript::Update)>,
    ended: Vec<(u32, bool)>,
    is_disk_full: bool,
    noting: Option<(u64, Request)>,
    cleaning: Option<u64>,
    status: Status,
    room: Room,
    looks_at: Duration,
    has_news: bool,
    is_complete: bool,
}

struct Stream {
    source: SourceId,
    heard_until: u64,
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
            (Ok(id), Ok(())) => Self::go(id, desk.settings.reminds, desk, now),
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

    fn go<P: Parts>(id: CallId, reminds: bool, desk: &mut Desk<P>, now: Duration) -> Option<Self> {
        if !desk.open(id) {
            return None;
        }
        let (stored, sources, uncleaned) =
            desk.write("a Call can't go on", |store| Ok((store.call(id)?, store.recorded(id)?, store.uncleaned(id)?)))?;
        let is_stopped = stored.state != CallState::Running;
        let end = sources.iter().filter_map(|source| Some(source.sound.last()?.end)).max().unwrap_or(0);
        let since = desk.parts.time().duration_since(stored.started_at).unwrap_or_default();
        let from = if is_stopped { end } else { samples(since).max(end) };
        let app = stored.sources.iter().find(|source| !source.is_owner && source.is_steady).map(|app| app.key.clone());
        desk.epoch += 1;
        let page = &desk.pages[&id];
        let turns = stored.sources.iter().map(|source| {
            let turns = if page.is_alone(source) { Turns::one_person(source.id) } else { Turns::new(source.id) };
            let known = page.transcripts.get(&source.id).map_or(&[][..], |transcript| &transcript.turns);
            (source.id, if known.is_empty() { turns } else { turns.resume(known, source.resume_from) })
        });
        let turns = turns.collect();
        let sound = |source: &Recorded| {
            let written = source.sound.last().map_or(0, |sound| sound.end);
            (source.source, Sound { written, end: written, ..Sound::default() })
        };
        let sounds = sources.iter().map(sound).collect();
        let room = if is_stopped { Room::Everything } else { most_room(desk) };
        let plan = Plan {
            sources,
            from,
            is_stopped,
            // Nobody can read the mute of an app yet.
            app_mute: if app.is_some() { AppMute::Unknown } else { AppMute::NoApp },
            muted_by: stored.muted_by,
            room,
            reminds,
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
            began: now,
            is_recording: false,
            sounds,
            turns,
            streams: BTreeMap::new(),
            mutes: VecDeque::new(),
            unsaved: VecDeque::new(),
            ended: Vec::new(),
            is_disk_full: false,
            noting: None,
            cleaning: None,
            room,
            looks_at: now + LOOK,
            has_news: false,
            is_complete: false,
        };
        live.perform(todo, desk, now);
        live.status = live.rules.status();
        desk.change(id, Change::Status(Some(live.status.clone())));
        Some(live)
    }

    pub fn wake_at(&self) -> Duration {
        self.rules.wake_at().map_or(self.looks_at, |wake_at| wake_at.min(self.looks_at))
    }

    pub fn phase(&self) -> Phase {
        self.status.phase
    }

    pub fn is_recording(&self) -> bool {
        self.is_recording
    }

    pub fn is_over(&self) -> bool {
        self.is_complete
    }

    pub fn has_room_for_papers(&self) -> bool {
        self.room == Room::Everything && self.phase() != Phase::Hearing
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
        let asks = self.noting.take().map(|(ask, _)| ask).into_iter().chain(self.cleaning.take());
        asks.for_each(|ask| desk.parts.stop(self.tag(ask)));
        if std::mem::take(&mut self.is_recording) {
            desk.parts.stop_recording();
        }
        self.finish_recorders(desk);
    }

    fn finish_recorders<P>(&mut self, desk: &Desk<P>) {
        for recorder in self.sounds.values_mut().filter_map(|sound| sound.recorder.as_mut()) {
            if let Err(error) = recorder.finish() {
                desk.log.write(&format!("the end of the sound of a Call isn't kept: {error}"));
            }
        }
    }

    /// Keeps the numbers of this Call apart from those of another.
    fn tag(&self, number: u64) -> u64 {
        self.epoch << 32 | number
    }

    fn untag(&self, tagged: u64) -> Option<u64> {
        (tagged >> 32 == self.epoch).then_some(tagged & u64::from(u32::MAX))
    }

    /// Where the recording is now.
    fn position(&self, now: Duration) -> u64 {
        self.from + samples(now.saturating_sub(self.began))
    }

    pub fn hear<P: Parts>(&mut self, input: Input, desk: &mut Desk<P>, now: Duration) {
        match input {
            Input::Wish(Wish::Stop) => self.tell(Event::Stop, desk, now),
            Input::Wish(Wish::Reminded) => self.tell(Event::Reminded, desk, now),
            Input::Wish(Wish::Mute(is_muted)) if self.phase() == Phase::Recording => {
                if is_muted {
                    // At once, because a crash must not end a mute.
                    self.save_mute(Some(MutedBy::Steno), desk);
                }
                self.mutes.push_back((self.position(now), is_muted));
            }
            Input::Sound(event) => self.sound(event, desk, now),
            Input::Stopped => {
                self.is_recording = false;
                self.mute_until(u64::MAX, desk, now);
                self.finish_recorders(desk);
                self.tell(Event::Stopped, desk, now);
            }
            Input::Heard { stream, heard } => {
                let Some(stream) = self.untag(stream).and_then(|stream| self.streams.get_mut(&(stream as u32))) else {
                    return;
                };
                (stream.heard_until, _) = (heard.heard_until, ());
                let source = stream.source;
                let updates = self.turns.get_mut(&source).map(|turns| heard.tell(turns)).unwrap_or_default();
                self.unsaved.extend(updates.into_iter().map(|update| (source, update)));
                self.save(desk, now);
            }
            Input::Ended { stream, is_whole } => {
                let Some(number) = self.untag(stream).map(|stream| stream as u32) else { return };
                let Some(Stream { source, heard_until }) = self.streams.remove(&number) else { return };
                if let Some(turns) = self.turns.get_mut(&source) {
                    // No word follows on the last one, so its turn is over. The next stream starts afresh.
                    let until = heard_until.max(self.sounds[&source].end) + 5 * u64::from(SAMPLE_RATE);
                    let updates = [turns.hear_words(&[], until), turns.hear_voices(&[], until)];
                    self.unsaved.extend(updates.map(|update| (source, update)));
                }
                self.ended.push((number, is_whole));
                self.save(desk, now);
            }
            Input::Cleaned { ask, answer } => {
                if let Some(ask) = self.untag(ask) {
                    self.cleaning.take_if(|cleaning| *cleaning == ask);
                    self.tell(Event::Cleaned { ask, answer }, desk, now);
                }
            }
            Input::Answered { ask, answer } => {
                if let Some((ask, request)) =
                    self.untag(ask).and_then(|ask| self.noting.take_if(|(noting, _)| *noting == ask))
                {
                    let noted = self.noted(&request, answer, desk);
                    self.tell(Event::Noted { ask, noted }, desk, now);
                }
            }
            Input::Tick => {
                self.look(desk, now);
                self.save(desk, now);
                // When the microphone gives nothing, no sound tells that the time of a mute has come.
                self.mute_until(self.position(now).saturating_sub(u64::from(SAMPLE_RATE)), desk, now);
                self.tell(Event::Tick, desk, now);
            }
            _ => {}
        }
        self.show(desk);
    }

    /// Shows what is different now.
    fn show<P: Parts>(&mut self, desk: &mut Desk<P>) {
        let mut status = self.rules.status();
        // The button answers at once.
        if let Some((_, is_muted)) = self.mutes.back() {
            status.muted_by = is_muted.then_some(MutedBy::Steno);
        }
        if status == self.status {
            return;
        }
        if status.muted_by != self.status.muted_by {
            self.save_mute(status.muted_by, desk);
        }
        self.status = status.clone();
        desk.change(self.id, Change::Status(Some(status)));
    }

    fn save_mute<P: Parts>(&self, muted_by: Option<MutedBy>, desk: &mut Desk<P>) {
        desk.write("a mute isn't kept", |store| store.set_muted_by(self.id, muted_by));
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
                match desk.parts.record(self.app.as_deref()) {
                    Ok(()) => self.is_recording = true,
                    Err(error) => {
                        use steno_mac::Error::*;
                        desk.log.write(&format!("a Call can't be heard: {error}"));
                        let is_forbidden = matches!(error, NoMicrophonePermission | NoAppSoundPermission);
                        let why = Some(if is_forbidden { Lost::NoPermission } else { Lost::NoSound });
                        return Some(Event::Lost { source, why });
                    }
                }
            }
            Action::StopRecording if self.is_recording => desk.parts.stop_recording(),
            Action::StopRecording => return Some(Event::Stopped),
            Action::Write { source, sound } => return self.write(source, &sound, desk),
            Action::Missing { source, gap } => {
                let gap = steno_store::Gap { source, gap };
                desk.write("a gap isn't kept", |store| store.add_gap(self.id, &gap));
                desk.change(self.id, Change::Gap(gap));
            }
            Action::Listen { stream, source, from } => {
                let page = &desk.pages[&self.id];
                let is_alone = page.source(source).is_some_and(|source| page.is_alone(source));
                self.streams.insert(stream, Stream { source, heard_until: from });
                desk.parts.listen(self.tag(stream.into()), (self.id, source), is_alone, from);
            }
            Action::Hear { stream, sound } => self.give(stream, sound, desk),
            Action::Silence { stream, gap } => {
                let silence = vec![0.; (gap.end - gap.start) as usize];
                desk.parts.hear(self.tag(stream.into()), &silence);
            }
            Action::Finish { stream } => desk.parts.finish(self.tag(stream.into())),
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
                desk.write("a cleaned turn isn't kept", |store| store.save_cleaned(self.id, turn, &text));
                desk.change(self.id, Change::Cleaned(turn, text));
            }
            Action::Note { ask, is_last } => return self.note(ask, is_last, desk),
            Action::StopNoting { ask } => {
                self.noting = None;
                desk.parts.stop(self.tag(ask));
            }
            Action::SaveStopped => {
                let at = desk.parts.time();
                desk.write("a Call isn't stopped", |store| store.stop_call(self.id, at));
            }
            Action::Complete => {
                self.is_complete = true;
                desk.write("a Call isn't complete", |store| store.complete_call(self.id));
            }
        }
        None
    }

    fn write<P: Parts>(&mut self, source: SourceId, range: &Range<u64>, desk: &mut Desk<P>) -> Option<Event> {
        let sound = self.sounds.entry(source).or_default();
        let result = match &sound.recorder {
            Some(_) => Ok(()),
            None => desk.store.record(Audio::Call(self.id, source)).map(|recorder| sound.recorder = Some(recorder)),
        };
        let result = result.and_then(|()| sound.write(range));
        let is_full = result.is_err();
        if let Err(error) = result
            && !self.is_disk_full
        {
            desk.log.write(&format!("the sound of a Call isn't kept: {error}"));
        }
        (std::mem::replace(&mut self.is_disk_full, is_full) != is_full).then_some(Event::DiskFull(is_full))
    }

    /// Gives this sound to the models, from memory or else from the disk.
    fn give<P: Parts>(&self, stream: u32, range: Range<u64>, desk: &mut Desk<P>) {
        let Some(source) = self.streams.get(&stream).map(|stream| stream.source) else { return };
        let mut at = range.start;
        while at < range.end {
            let piece = at..range.end.min(at + PIECE);
            at = piece.end;
            let found = self.sounds.get(&source).and_then(|sound| sound.clear.read(&piece));
            let samples = found.unwrap_or_else(|| {
                let read =
                    desk.write("the sound of a Call can't be read", |store| read(store, self.id, source, &piece));
                read.unwrap_or_else(|| vec![0.; (piece.end - piece.start) as usize])
            });
            desk.parts.hear(self.tag(stream.into()), &samples);
        }
    }

    fn sound<P: Parts>(&mut self, event: call::Event, desk: &mut Desk<P>, now: Duration) {
        let from = self.from;
        let placed = |chunk: microphone::Chunk| microphone::Chunk { at: from + chunk.at, ..chunk };
        let ids =
            |is_owner| desk.pages[&self.id].sources.iter().find(|source| source.is_owner == is_owner).map(|it| it.id);
        let (microphone, app) = (ids(true), ids(false));
        match event {
            call::Event::Microphone(microphone::Event::Audio(chunk)) => {
                let Some(sound) = microphone.map(|id| self.sounds.entry(id).or_default()) else { return };
                // It comes again a moment later, without echo. Then it is known whether it was muted.
                sound.raw.add(placed(chunk));
            }
            call::Event::Voice(chunk) => {
                if let Some(id) = microphone {
                    self.arrived(id, placed(chunk), desk, now);
                }
            }
            call::Event::App(microphone::Event::Audio(chunk)) => {
                let Some(id) = app else { return };
                let chunk = placed(chunk);
                self.sounds.entry(id).or_default().raw.add(chunk.clone());
                self.arrived(id, chunk, desk, now);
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

    /// Gives new sound to the rules, piece by piece when the owner muted or unmuted in the middle of it.
    fn arrived<P: Parts>(&mut self, source: SourceId, chunk: microphone::Chunk, desk: &mut Desk<P>, now: Duration) {
        let (mut at, end) = (chunk.at, chunk.end());
        let is_owner = desk.pages[&self.id].source(source).is_some_and(|source| source.is_owner);
        self.sounds.entry(source).or_default().clear.add(chunk);
        while is_owner && let Some((moment, _)) = self.mutes.front().filter(|(moment, _)| *moment < end) {
            let moment = (*moment).max(at);
            self.pass(source, at..moment, desk, now);
            at = moment;
            self.mute_until(moment, desk, now);
        }
        self.pass(source, at..end, desk, now);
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
            sound.raw.remove(&range);
            sound.clear.remove(&range);
        }
        sound.forget_old();
    }

    /// Mutes and unmutes as the owner did until this moment.
    fn mute_until<P: Parts>(&mut self, moment: u64, desk: &mut Desk<P>, now: Duration) {
        while let Some((_, is_muted)) = self.mutes.pop_front_if(|(at, _)| *at <= moment) {
            self.tell(Event::Mute(is_muted), desk, now);
        }
    }

    /// Stores the words that came, in order. The rules only hear about a turn that is stored.
    fn save<P: Parts>(&mut self, desk: &mut Desk<P>, now: Duration) {
        while let Some((source, update)) = self.unsaved.pop_front() {
            let known = desk.pages[&self.id].transcripts.get(&source);
            let is_same = known.is_some_and(|known| known.pending == update.pending) && update.changes.is_empty();
            if let Err(error) = desk.store.save_heard(self.id, source, &update) {
                self.unsaved.push_front((source, update));
                self.looks_at = now + RETRY;
                desk.log.write(&format!("words aren't kept: {error}"));
                if matches!(error, Error::DiskFull) && !std::mem::replace(&mut self.is_disk_full, true) {
                    self.tell(Event::DiskFull(true), desk, now);
                }
                return;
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
                let turns = desk.pages[&self.id].transcripts.get(&source).map(|transcript| &transcript.turns);
                let turn = turns.and_then(|turns| turns.iter().rev().find(|turn| turn.id == id)).cloned();
                if let Some(turn) = turn {
                    self.tell(Event::Turn(turn), desk, now);
                }
            }
        }
        for (stream, is_whole) in std::mem::take(&mut self.ended) {
            self.tell(Event::Ended { stream, is_whole }, desk, now);
        }
    }

    fn note<P: Parts>(&mut self, ask: u64, is_last: bool, desk: &mut Desk<P>) -> Option<Event> {
        let nothing = Some(Event::Noted { ask, noted: Noted::Nothing });
        let Some(model) = desk.settings.notes.clone() else { return nothing };
        let page = &desk.pages[&self.id];
        let mut notes = page.notes.clone();
        let now = page.end();
        let request =
            desk.with_call(self.id, |call, _| if is_last { notes.after(call) } else { notes.during(call, now) });
        if notes != desk.pages[&self.id].notes {
            desk.save_notes(self.id, notes);
        }
        let Some(request) = request else { return nothing };
        let question = Question {
            system: request.system.clone(),
            text: desk.hide(self.id, &model, request.text.clone()),
            schema: request.schema.clone(),
            max_tokens: request.max_tokens,
        };
        self.noting = Some((ask, request));
        desk.parts.ask(self.tag(ask), &model, question);
        None
    }

    fn noted<P: Parts>(
        &mut self,
        request: &Request,
        answer: Result<super::Answer, Failure>,
        desk: &mut Desk<P>,
    ) -> Noted {
        let Some(model) = desk.settings.notes.clone() else { return Noted::Failed };
        let text = match answer {
            Ok(answer) => desk.restore(self.id, &model, &answer.text),
            // An empty answer makes the next question shorter.
            Err(Failure::TooLong) => String::new(),
            Err(Failure::Other) => return Noted::Failed,
        };
        let mut notes = desk.pages[&self.id].notes.clone();
        if let Err(error) = notes.take(request, &text) {
            desk.log.write(&format!("an answer for the Notes is of no use: {error}"));
        }
        desk.save_notes(self.id, notes);
        self.has_news = true;
        Noted::Answered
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

/// This part of a recording, with silence where there is none.
pub fn read(store: &Store, call: CallId, source: SourceId, range: &Range<u64>) -> steno_store::Result<Vec<f32>> {
    let mut samples = vec![0.; (range.end - range.start) as usize];
    if let Some(mut listener) = store.listen(Audio::Call(call, source))? {
        // A damaged second doesn't hide the others.
        for piece in listener.pieces_from(range.start).flatten().take_while(|piece| piece.start < range.end) {
            let at = (piece.start - range.start) as usize;
            let count = piece.samples.len().min(samples.len() - at);
            samples[at..at + count].copy_from_slice(&piece.samples[..count]);
        }
    }
    Ok(samples)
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
