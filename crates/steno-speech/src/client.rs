use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{self, Write},
    ops::Range,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use steno_core::{
    SAMPLE_RATE,
    transcript::{SourceId, Token},
};

use crate::{
    Beginning, Company, Heard, Settings, Words,
    message::{self, FromHelper, ToHelper, VERSION},
    sound::Sound,
    words::WARM_UP,
};

const SECOND: u64 = SAMPLE_RATE as u64;
/// The most sound in one message, and how far the client sends ahead of what the helper has heard. This keeps the queues
/// between them short.
const PIECE: u64 = SECOND / 2;
const AHEAD: u64 = 5 * SECOND;
/// The same for a whole recording, which the helper only collects.
const RECORDING_PIECE: u64 = 10 * SECOND;
const RECORDING_AHEAD: u64 = 60 * SECOND;
/// How much audio from before the last fresh start a new Speakers model hears, to recognise everybody again.
const RECOGNISE: u64 = 60 * SECOND;
/// How often a whole recording or a model may take the helper down before it counts as the cause.
const TRIES: u32 = 3;
/// The same for a stream that only has to finish. One that still records goes on trying forever.
const TRIES_TO_FINISH: u32 = 6;

/// The helper program, and how long it may be silent while it has work.
#[derive(Debug, Clone)]
pub struct Helper {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub patience: Duration,
    /// While it loads a model. The very first time, macOS then prepares the graphics code too.
    pub loading_patience: Duration,
}

impl Helper {
    pub fn new(program: PathBuf) -> Self {
        let (patience, loading_patience) = (Duration::from_secs(10), Duration::from_secs(60));
        Self { program, arguments: Vec::new(), patience, loading_patience }
    }
}

/// One live stream or one whole recording, from the call that starts it to its last event. It stays the same when the
/// helper crashes, and no later job of the same [`Client`] gets it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(u64);

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Loading(PathBuf),
    Loaded(PathBuf),
    LoadFailed {
        model: PathBuf,
        reason: String,
    },
    Heard {
        job: JobId,
        heard: Heard,
    },
    /// This stream has given its last words.
    Finished {
        job: JobId,
        source: SourceId,
    },
    Transcribed {
        job: JobId,
        source: SourceId,
        tokens: Vec<Token>,
    },
    /// This stream or recording has ended without its remaining words.
    Failed {
        job: JobId,
        source: SourceId,
        reason: String,
    },
    /// The helper is from another version of the app. Nothing works until the app is installed again, so every job fails
    /// after this.
    WrongHelper,
}

/// Starts the helper and keeps it going. When it crashes or hangs, the client starts it again and sends the audio that
/// had no final words yet, so the app only notices a delay.
///
/// Dropping it stops the helper.
pub struct Client {
    inbox: Sender<Inbox>,
    jobs: AtomicU64,
    sounds: Sounds,
}

/// Keeps a model ready for whoever holds this. Others can want the same one, and it leaves memory with the last of them.
#[must_use]
pub struct Ready {
    model: PathBuf,
    number: u64,
    inbox: Sender<Inbox>,
}

impl Ready {
    pub fn model(&self) -> &Path {
        &self.model
    }
}

impl Drop for Ready {
    fn drop(&mut self) {
        let _ = self.inbox.send(Inbox::Unload(std::mem::take(&mut self.model), self.number));
    }
}

/// The sound of every stream. The caller adds to it directly, so that nothing piles up while the client is busy.
type Sounds = Arc<Mutex<HashMap<JobId, Sound>>>;

enum Inbox {
    /// Each has the number of who wants it.
    Load(PathBuf, u64),
    Unload(PathBuf, u64),
    Listen {
        job: JobId,
        source: SourceId,
        settings: Settings,
        from: u64,
        earliest: u64,
    },
    /// There is more sound for some stream, or it is complete.
    MoreSound,
    StartAfresh(JobId, u64),
    Cancel(JobId),
    Transcribe(JobId, Recording),
    /// What the helper with this number said.
    Helper(u64, FromHelper),
    HelperGone {
        number: u64,
        wrong_version: bool,
    },
    /// Everything that was in the inbox when a deadline passed has been read.
    CheckDeadlines,
    Quit,
}

impl Client {
    /// `older` reads audio of a stream back from disk, when the client hasn't kept it: when the helper is far behind, and
    /// the last minute before the app itself stopped. Where nothing was recorded it gives silence. Both functions run on
    /// the client's own thread, so they shouldn't take long.
    pub fn start(
        helper: Helper,
        older: impl FnMut(JobId, SourceId, Range<u64>) -> io::Result<Vec<f32>> + Send + 'static,
        events: impl FnMut(Event) + Send + 'static,
    ) -> Self {
        let (inbox, messages) = channel();
        let sounds = Sounds::default();
        let supervisor = Supervisor {
            helper,
            older,
            events,
            inbox: inbox.clone(),
            sounds: sounds.clone(),
            connection: None,
            started: 0,
            runs: 0,
            crashes: 0,
            connect_at: Instant::now(),
            models: BTreeMap::new(),
            streams: BTreeMap::new(),
            recordings: BTreeMap::new(),
        };
        thread::spawn(move || supervisor.run(&messages));
        Self { inbox, jobs: AtomicU64::new(0), sounds }
    }

    /// Gets a model ready before it is needed, and keeps it ready as long as somebody holds what this gives. Streams and
    /// recordings also work without it, and then start later. [`Event::Loaded`] comes every time, also when it was ready
    /// already.
    pub fn load(&self, model: PathBuf) -> Ready {
        let JobId(number) = self.new_job();
        self.send(Inbox::Load(model.clone(), number));
        Ready { model, number, inbox: self.inbox.clone() }
    }

    /// Listens to a Source. The words begin at `from`, and so does the audio that follows. When an earlier stream of the
    /// same Source isn't finished or cancelled yet, this one waits for it.
    ///
    /// `earliest` is the first moment that the caller has audio of. To go on after the app itself stopped, `from` is the
    /// moment of the stored [`Checkpoint`](steno_core::transcript::Checkpoint). The client then reads up to a minute
    /// before that too, to recognise the Speakers.
    pub fn listen(&self, source: SourceId, settings: Settings, from: u64, earliest: u64) -> JobId {
        let job = self.new_job();
        locked(&self.sounds).insert(job, Sound::starting_at(from));
        self.send(Inbox::Listen { job, source, settings, from, earliest });
        job
    }

    /// The next audio of a stream, without gaps. After a gap, [`finish`](Self::finish) it and start another.
    pub fn hear(&self, job: JobId, samples: &[f32]) {
        self.change(job, |sound| sound.add(samples));
    }

    /// Makes the words so far final, and lets the model forget them. Do this in a silence.
    pub fn start_afresh(&self, job: JobId) {
        let now = locked(&self.sounds).get(&job).map(Sound::end);
        if let Some(now) = now {
            self.send(Inbox::StartAfresh(job, now));
        }
    }

    /// The audio of this stream ends here. [`Event::Finished`] comes after its last words.
    pub fn finish(&self, job: JobId) {
        self.change(job, Sound::complete);
    }

    /// Stops a stream or a recording at once, without its remaining words. An event that is on its way can still arrive.
    pub fn cancel(&self, job: JobId) {
        self.send(Inbox::Cancel(job));
    }

    /// Turns a whole recording into words, with times from its start. Recordings go one at a time, in this order, and live
    /// streams go on meanwhile. The rest is as for [`RecordingModel::transcribe`](crate::RecordingModel::transcribe).
    pub fn transcribe(
        &self,
        source: SourceId,
        model: PathBuf,
        spoken: Vec<String>,
        terms: Vec<String>,
        voice: Option<PathBuf>,
        samples: Vec<f32>,
    ) -> JobId {
        let job = self.new_job();
        let recording = Recording {
            source,
            model,
            spoken,
            terms,
            voice,
            samples,
            run: None,
            sent: 0,
            received: 0,
            told_finish: false,
            last_sign: Instant::now(),
            crashes: 0,
        };
        self.send(Inbox::Transcribe(job, recording));
        job
    }

    fn new_job(&self) -> JobId {
        JobId(self.jobs.fetch_add(1, Ordering::Relaxed))
    }

    /// Changes the sound of a stream, unless that has ended.
    fn change(&self, job: JobId, change: impl FnOnce(&mut Sound)) {
        if let Some(sound) = locked(&self.sounds).get_mut(&job) {
            change(sound);
            self.send(Inbox::MoreSound);
        }
    }

    fn send(&self, message: Inbox) {
        // The other side only leaves with this one.
        let _ = self.inbox.send(message);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.send(Inbox::Quit);
    }
}

fn locked(sounds: &Sounds) -> MutexGuard<'_, HashMap<JobId, Sound>> {
    // Nothing panics halfway a change to the sounds.
    sounds.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Supervisor<O, E> {
    helper: Helper,
    older: O,
    events: E,
    inbox: Sender<Inbox>,
    sounds: Sounds,
    connection: Option<Connection>,
    /// How many helpers were started. The last one has this number.
    started: u64,
    /// Every attempt at a job has its own number, so that answers to an earlier attempt don't count.
    runs: u64,
    /// How often a helper went before it did anything.
    crashes: u32,
    connect_at: Instant,
    /// Models to keep ready.
    models: BTreeMap<PathBuf, Loading>,
    streams: BTreeMap<JobId, Live>,
    recordings: BTreeMap<JobId, Recording>,
}

#[derive(Default)]
struct Loading {
    /// The numbers of everybody who wants it.
    wanted_by: BTreeSet<u64>,
    /// Since when this helper loads it, if it isn't ready yet.
    since: Option<Instant>,
    crashes: u32,
}

impl<O: FnMut(JobId, SourceId, Range<u64>) -> io::Result<Vec<f32>>, E: FnMut(Event)> Supervisor<O, E> {
    fn run(mut self, messages: &Receiver<Inbox>) {
        let mut is_checking = false;
        loop {
            self.send_work();
            let next = if self.connection.is_some() { self.deadlines().min() } else { Some(self.connect_at) };
            let message = match next.filter(|_| !is_checking) {
                Some(moment) => messages.recv_timeout(moment.saturating_duration_since(Instant::now())),
                None => messages.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            // An answer of the helper can still be in the inbox, and other streams can keep the inbox full. So this looks at
            // the deadlines once more after everything that is in there now.
            if !is_checking && next.is_some_and(|moment| moment <= Instant::now()) {
                is_checking = self.inbox.send(Inbox::CheckDeadlines).is_ok();
            }
            match message {
                Ok(Inbox::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Inbox::HelperGone { number, wrong_version }) if self.listens_to(number) => {
                    if wrong_version {
                        return self.refuse(messages);
                    }
                    self.helper_lost(|_| true);
                }
                Ok(Inbox::Helper(number, message)) if self.listens_to(number) => self.hear_helper(message),
                Ok(Inbox::Helper(..) | Inbox::HelperGone { .. }) | Err(RecvTimeoutError::Timeout) => {}
                Ok(Inbox::CheckDeadlines) => {
                    is_checking = false;
                    let now = Instant::now();
                    if self.connection.is_none() && self.connect_at <= now {
                        self.connect();
                    } else if self.connection.is_some() && self.deadlines().any(|deadline| deadline <= now) {
                        self.helper_lost(|deadline| deadline <= now);
                    }
                }
                Ok(message) => self.hear_app(message),
            }
        }
    }

    fn listens_to(&self, number: u64) -> bool {
        self.connection.is_some() && number == self.started
    }

    /// No helper will ever do anything, so every job that waits or still comes fails. That way nobody waits forever.
    fn refuse(mut self, messages: &Receiver<Inbox>) {
        const REASON: &str = "the speech helper is from another version";
        self.connection = None;
        (self.events)(Event::WrongHelper);
        loop {
            let jobs: Vec<_> = self.streams.keys().chain(self.recordings.keys()).copied().collect();
            jobs.into_iter().for_each(|job| self.fail(job, REASON.into()));
            while let Some((model, _)) = self.models.pop_first() {
                (self.events)(Event::LoadFailed { model, reason: REASON.into() });
            }
            match messages.recv() {
                Ok(Inbox::Quit) | Err(_) => return,
                Ok(message) => self.hear_app(message),
            }
        }
    }

    /// When the helper counts as hung, for everything that it has to do.
    fn deadlines(&self) -> impl Iterator<Item = Instant> {
        let models = self.models.values().filter_map(|model| model.deadline(&self.helper));
        let streams = self.streams.values().filter_map(|live| live.deadline(&self.helper));
        let recordings = self.recordings.values().filter_map(|recording| recording.deadline(&self.helper));
        models.chain(streams).chain(recordings)
    }

    fn connect(&mut self) {
        self.started += 1;
        match Connection::open(&self.helper, self.started, &self.inbox) {
            Ok(connection) => {
                for (path, model) in &mut self.models {
                    model.since = Some(Instant::now());
                    connection.send(ToHelper::Load(path.clone()));
                }
                self.connection = Some(connection);
            }
            Err(_) => self.helper_lost(|_| false),
        }
    }

    /// Prepares everything that isn't finished for the next helper. The jobs whose deadline `is_guilty` may be the cause,
    /// and don't get a next try forever.
    fn helper_lost(&mut self, is_guilty: impl Fn(Instant) -> bool) {
        self.connection = None;
        self.crashes += 1;
        let guilty = |deadline: Option<Instant>| u32::from(deadline.is_some_and(&is_guilty));
        for model in self.models.values_mut() {
            model.crashes += guilty(model.deadline(&self.helper));
        }
        for live in self.streams.values_mut() {
            live.crashes += guilty(live.deadline(&self.helper));
            live.start_over();
        }
        for recording in self.recordings.values_mut() {
            recording.crashes += guilty(recording.deadline(&self.helper));
            recording.start_over();
        }
        let crashes = self.models.values().map(|model| model.crashes);
        let crashes = crashes.chain(self.streams.values().map(|live| live.crashes));
        let crashes = crashes.chain(self.recordings.values().map(|recording| recording.crashes));
        let crashes = crashes.max().unwrap_or(0).max(self.crashes);
        let pause = if crashes < 2 { 0 } else { 1 << (crashes - 2).min(5) };
        self.connect_at = Instant::now() + Duration::from_secs(pause);

        let reason = "the speech helper crashed on it again and again";
        for (model, _) in self.models.extract_if(.., |_, model| model.crashes >= TRIES) {
            (self.events)(Event::LoadFailed { model, reason: reason.into() });
        }
        let sounds = locked(&self.sounds);
        let is_complete = |job: &JobId| sounds.get(job).is_some_and(Sound::is_complete);
        let streams = self.streams.iter().filter(|(job, live)| live.crashes >= TRIES_TO_FINISH && is_complete(job));
        let recordings = self.recordings.iter().filter(|(_, recording)| recording.crashes >= TRIES);
        let failed: Vec<JobId> = streams.map(|(job, _)| *job).chain(recordings.map(|(job, _)| *job)).collect();
        drop(sounds);
        failed.into_iter().for_each(|job| self.fail(job, reason.into()));
    }

    /// Forgets a job, and gives the Source that it belonged to.
    fn end(&mut self, job: JobId) -> Option<SourceId> {
        locked(&self.sounds).remove(&job);
        let live = self.streams.remove(&job).map(|live| live.source);
        live.or_else(|| self.recordings.remove(&job).map(|recording| recording.source))
    }

    fn fail(&mut self, job: JobId, reason: String) {
        if let Some(source) = self.end(job) {
            (self.events)(Event::Failed { job, source, reason });
        }
    }

    /// The job that this attempt belongs to, if it is the latest attempt at it.
    fn job(&self, run: u64) -> Option<JobId> {
        let live = self.streams.iter().find(|(_, live)| live.run == Some(run)).map(|(job, _)| *job);
        live.or_else(|| self.recordings.iter().find(|(_, job)| job.run == Some(run)).map(|(job, _)| *job))
    }

    fn send_work(&mut self) {
        let Some(connection) = &self.connection else { return };
        if let Some(recording) = self.recordings.values_mut().next() {
            while let Some(message) = recording.next(&mut self.runs) {
                connection.send(message);
            }
        }
        let mut busy = Vec::new();
        let mut lost = Vec::new();
        for (job, live) in &mut self.streams {
            if busy.contains(&live.source) {
                continue;
            }
            busy.push(live.source);
            loop {
                match live.next(*job, &mut self.runs, &self.sounds, &mut self.older) {
                    Ok(Some(message)) => connection.send(message),
                    Ok(None) => break,
                    Err(error) => {
                        connection.send(ToHelper::Cancel(live.run.unwrap_or_default()));
                        lost.push((*job, format!("earlier audio can't be read: {error}")));
                        break;
                    }
                }
            }
        }
        lost.into_iter().for_each(|(job, reason)| self.fail(job, reason));
    }

    fn tell(&self, message: ToHelper) {
        if let Some(connection) = &self.connection {
            connection.send(message);
        }
    }

    fn hear_app(&mut self, message: Inbox) {
        match message {
            Inbox::Load(path, number) => {
                if let Some(model) = self.models.get_mut(&path) {
                    model.wanted_by.insert(number);
                    if model.since.is_none() {
                        (self.events)(Event::Loaded(path));
                    }
                    return;
                }
                let (wanted_by, since) = (BTreeSet::from([number]), Some(Instant::now()));
                self.tell(ToHelper::Load(path.clone()));
                self.models.insert(path, Loading { wanted_by, since, crashes: 0 });
            }
            Inbox::Unload(path, number) => {
                // One that failed isn't in here any more, and somebody can have tried it again since.
                let Some(model) = self.models.get_mut(&path) else { return };
                if model.wanted_by.remove(&number) && model.wanted_by.is_empty() {
                    self.models.remove(&path);
                    self.tell(ToHelper::Unload(path));
                }
            }
            Inbox::Listen { job, source, settings, from, earliest } => {
                self.streams.insert(job, Live::new(source, settings, from, earliest));
            }
            Inbox::StartAfresh(job, moment) => {
                if let Some(live) = self.streams.get_mut(&job) {
                    live.start_afresh(moment);
                }
            }
            Inbox::Cancel(job) => {
                let run = self.streams.get(&job).map(|live| live.run);
                let run = run.or_else(|| self.recordings.get(&job).map(|recording| recording.run)).flatten();
                if let (Some(run), Some(connection)) = (run, &self.connection) {
                    connection.send(ToHelper::Cancel(run));
                }
                self.end(job);
            }
            Inbox::Transcribe(job, recording) => {
                self.recordings.insert(job, recording);
            }
            Inbox::MoreSound | Inbox::Helper(..) | Inbox::HelperGone { .. } | Inbox::CheckDeadlines | Inbox::Quit => {}
        }
    }

    fn hear_helper(&mut self, message: FromHelper) {
        let event = match message {
            FromHelper::Loading(model) => Event::Loading(model),
            FromHelper::Loaded(path) => {
                let Some(model) = self.models.get_mut(&path) else {
                    // Nobody wants it any more, and the helper was still loading when it heard that.
                    return self.tell(ToHelper::Unload(path));
                };
                (model.since, model.crashes) = (None, 0);
                self.crashes = 0;
                Event::Loaded(path)
            }
            FromHelper::LoadFailed { model, reason } => {
                self.models.remove(&model);
                Event::LoadFailed { model, reason }
            }
            FromHelper::Heard { run, heard } => {
                let Some(job) = self.job(run) else { return };
                let Some(live) = self.streams.get_mut(&job) else { return };
                let heard = live.take(heard);
                if let Some(sound) = locked(&self.sounds).get_mut(&job) {
                    sound.forget_before(live.begin_at());
                }
                self.crashes = 0;
                Event::Heard { job, heard }
            }
            FromHelper::Received { run, until } => {
                let recording = self.job(run).and_then(|job| self.recordings.get_mut(&job));
                if let Some(recording) = recording {
                    (recording.received, recording.last_sign) = (until, Instant::now());
                }
                return;
            }
            FromHelper::Finished(run) => {
                let Some(job) = self.job(run) else { return };
                let Some(source) = self.end(job) else { return };
                Event::Finished { job, source }
            }
            FromHelper::Transcribed { run, tokens } => {
                let Some(job) = self.job(run) else { return };
                let Some(source) = self.end(job) else { return };
                self.crashes = 0;
                Event::Transcribed { job, source, tokens }
            }
            FromHelper::Failed { run, reason } => {
                return self.job(run).into_iter().for_each(|job| self.fail(job, reason.clone()));
            }
        };
        (self.events)(event);
    }
}

impl Loading {
    fn deadline(&self, helper: &Helper) -> Option<Instant> {
        Some(self.since? + helper.loading_patience)
    }
}

struct Recording {
    source: SourceId,
    model: PathBuf,
    spoken: Vec<String>,
    terms: Vec<String>,
    voice: Option<PathBuf>,
    samples: Vec<f32>,
    /// The attempt at this helper, how much of the sound it was sent, and how much it has.
    run: Option<u64>,
    sent: u64,
    received: u64,
    told_finish: bool,
    last_sign: Instant,
    crashes: u32,
}

impl Recording {
    fn start_over(&mut self) {
        (self.run, self.sent, self.received, self.told_finish) = (None, 0, 0, false);
    }

    /// The model takes a while for a long recording, and says nothing until it is done.
    fn deadline(&self, helper: &Helper) -> Option<Instant> {
        self.run?;
        let length = Duration::from_secs(self.samples.len() as u64 / SECOND);
        Some(self.last_sign + helper.loading_patience + if self.told_finish { length } else { Duration::ZERO })
    }

    /// What the helper should get next, if it can take more.
    fn next(&mut self, runs: &mut u64) -> Option<ToHelper> {
        let length = self.samples.len() as u64;
        let Some(run) = self.run else {
            *runs += 1;
            (self.run, self.last_sign) = (Some(*runs), Instant::now());
            let (model, spoken) = (self.model.clone(), self.spoken.clone());
            let (terms, voice) = (self.terms.clone(), self.voice.clone());
            return Some(ToHelper::Transcribe { run: *runs, model, spoken, terms, voice, length });
        };
        let until = length.min(self.sent + RECORDING_PIECE);
        if until > self.sent && until <= self.received + RECORDING_AHEAD {
            let first = std::mem::replace(&mut self.sent, until);
            let samples = self.samples[first as usize..until as usize].to_vec();
            return Some(ToHelper::Audio { run, first, samples });
        }
        if self.sent == length && !self.told_finish {
            (self.told_finish, self.last_sign) = (true, Instant::now());
            return Some(ToHelper::Finish(run));
        }
        None
    }
}

/// One Source that is being listened to.
struct Live {
    source: SourceId,
    settings: Settings,
    /// There is no audio from before this moment.
    earliest: u64,
    /// The attempt at this helper, where its audio began, how far it was sent, and how far the helper has heard it.
    run: Option<u64>,
    began: u64,
    sent: u64,
    heard: u64,
    /// When this helper last answered, or else when it got something to do.
    last_sign: Instant,
    /// Where the words model last started afresh, and from where it heard the audio then.
    resume_from: u64,
    words_heard_from: u64,
    /// Where the words should start afresh, and up to which of those moments this helper was told so.
    afresh: Vec<u64>,
    told_afresh: Option<u64>,
    told_finish: bool,
    /// The latest `heard_until` that the app was told.
    told_until: u64,
    /// Since it last got further.
    crashes: u32,
}

impl Live {
    fn new(source: SourceId, settings: Settings, from: u64, earliest: u64) -> Self {
        let mut live = Self {
            source,
            settings,
            earliest,
            run: None,
            began: from,
            sent: from,
            heard: from,
            last_sign: Instant::now(),
            resume_from: from,
            words_heard_from: from,
            afresh: Vec::new(),
            told_afresh: None,
            told_finish: false,
            told_until: from,
            crashes: 0,
        };
        // After the app itself stopped, only the moment is known. With several people the model had heard more by then.
        if let Company::Several { .. } = live.settings.company {
            live.words_heard_from = from.saturating_sub(WARM_UP).max(earliest);
        }
        live.start_over();
        live
    }

    fn deadline(&self, helper: &Helper) -> Option<Instant> {
        let patience = if self.heard == self.began { helper.loading_patience } else { helper.patience };
        self.waits().then(|| self.last_sign + patience)
    }

    /// Whether the helper still has something to do for it.
    fn waits(&self) -> bool {
        self.sent > self.heard || self.told_finish
    }

    fn start_afresh(&mut self, moment: u64) {
        if moment > self.resume_from && self.afresh.last() != Some(&moment) {
            self.afresh.push(moment);
        }
    }

    /// Gets ready for a new helper.
    fn start_over(&mut self) {
        (self.run, self.told_afresh, self.told_finish) = (None, None, false);
        self.began = self.begin_at();
        (self.sent, self.heard) = (self.began, self.began);
    }

    /// Where a new helper has to begin, so that it recognises everybody and hears the same words again.
    fn begin_at(&self) -> u64 {
        match self.settings.company {
            Company::Alone { .. } => self.words_heard_from,
            Company::Several { .. } => {
                self.resume_from.saturating_sub(RECOGNISE).max(self.earliest).min(self.words_heard_from)
            }
        }
    }

    /// What the helper should get next, if it can take more.
    fn next(
        &mut self,
        job: JobId,
        runs: &mut u64,
        sounds: &Sounds,
        older: &mut impl FnMut(JobId, SourceId, Range<u64>) -> io::Result<Vec<f32>>,
    ) -> io::Result<Option<ToHelper>> {
        if !self.waits() {
            self.last_sign = Instant::now();
        }
        let Some(run) = self.run else {
            *runs += 1;
            self.run = Some(*runs);
            let from = Beginning { audio: self.began, words_heard: self.words_heard_from, words: self.resume_from };
            let (run, source, settings) = (*runs, self.source, self.settings.clone());
            return Ok(Some(ToHelper::Start { run, source, settings, from }));
        };
        let afresh = self.afresh.iter().copied().find(|moment| self.told_afresh.is_none_or(|told| *moment > told));
        if afresh == Some(self.sent) {
            self.told_afresh = afresh;
            return Ok(Some(ToHelper::StartAfresh(run)));
        }
        let first = self.sent;
        let (until, is_complete, kept) = {
            let sounds = locked(sounds);
            let Some(sound) = sounds.get(&job) else { return Ok(None) };
            let until = afresh.unwrap_or(sound.end()).min(self.heard + AHEAD).min(first + PIECE);
            (until, sound.is_complete() && first == sound.end(), sound.get(first..until.max(first)))
        };
        if until > first {
            let samples = match kept {
                Some(samples) => samples,
                None => older(job, self.source, first..until)?,
            };
            if samples.len() as u64 != until - first {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            self.sent = until;
            return Ok(Some(ToHelper::Audio { run, first, samples }));
        }
        if is_complete && !self.told_finish {
            self.told_finish = true;
            return Ok(Some(ToHelper::Finish(run)));
        }
        Ok(None)
    }

    /// Takes in what the helper found.
    fn take(&mut self, mut heard: Heard) -> Heard {
        self.heard = heard.heard_until;
        self.last_sign = Instant::now();
        if heard.heard_until > self.told_until {
            (self.told_until, self.crashes) = (heard.heard_until, 0);
        }
        heard.heard_until = self.told_until;
        for words in &heard.words {
            if let Words::StartedAfresh { at, heard_from } = words {
                (self.resume_from, self.words_heard_from) = (*at, *heard_from);
            }
        }
        self.afresh.retain(|moment| *moment > self.resume_from);
        heard
    }
}

/// A running helper. Dropping it ends the program.
struct Connection {
    child: Child,
    messages: Sender<ToHelper>,
}

impl Connection {
    fn open(helper: &Helper, number: u64, inbox: &Sender<Inbox>) -> io::Result<Self> {
        let mut child = Command::new(&helper.program)
            .args(&helper.arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().expect("it is piped");
        let mut output = io::BufReader::new(child.stdout.take().expect("it is piped"));
        let (messages, waiting) = channel::<ToHelper>();
        // Writing waits when the helper doesn't read, so it has its own thread. A failure shows in the reading one.
        thread::spawn(move || -> io::Result<()> {
            input.write_all(&VERSION.to_le_bytes())?;
            waiting.iter().try_for_each(|message| message::write(&mut input, &message))
        });
        let inbox = inbox.clone();
        thread::spawn(move || {
            let wrong_version = message::read_number(&mut output).is_ok_and(|version| version != VERSION);
            while !wrong_version && let Ok(message) = message::read(&mut output) {
                let _ = inbox.send(Inbox::Helper(number, message));
            }
            let _ = inbox.send(Inbox::HelperGone { number, wrong_version });
        });
        Ok(Self { child, messages })
    }

    fn send(&self, message: ToHelper) {
        // When the helper is gone, the reading thread says so.
        let _ = self.messages.send(message);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // Both only fail when the program has already ended.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
