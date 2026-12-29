use std::{
    collections::{BTreeMap, VecDeque},
    io::{self, Write},
    ops::Range,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread,
    time::{Duration, Instant},
};

use steno_core::{
    SAMPLE_RATE,
    transcript::{SourceId, Token},
};

use crate::{
    Company, Heard, Settings,
    message::{self, FromHelper, Stream, ToHelper, VERSION},
};

/// How far the client sends ahead of what the helper has heard. This keeps the helper's queues short.
const AHEAD: u64 = 5 * SAMPLE_RATE as u64;
/// The most audio in one message.
const PIECE: u64 = SAMPLE_RATE as u64 / 2;
/// The most audio that the client keeps for each stream, 10 minutes or 38 MB. The caller has the rest on disk.
const KEPT: usize = 600 * SAMPLE_RATE as usize;
/// How much audio from before the last fresh start a new Speakers model hears, to recognise everybody again.
const RECOGNISE: u64 = 60 * SAMPLE_RATE as u64;
/// How often a whole recording may take the helper down before it counts as the cause.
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

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Loading(PathBuf),
    Loaded(PathBuf),
    LoadFailed {
        model: PathBuf,
        reason: String,
    },
    Heard(Heard),
    Finished(SourceId),
    Transcribed {
        source: SourceId,
        tokens: Vec<Token>,
    },
    /// This stream or recording has ended without its remaining words.
    Failed {
        source: SourceId,
        reason: String,
    },
    /// The helper is from another version of the app. Nothing works until the app is installed again.
    WrongHelper,
}

/// Starts the helper and keeps it going. When it crashes or hangs, the client starts it again and sends the audio that
/// had no final words yet, so the app only notices a delay.
///
/// Dropping it stops the helper.
pub struct Client {
    inbox: Sender<Inbox>,
}

enum Inbox {
    Load(PathBuf),
    Unload(PathBuf),
    Start {
        source: SourceId,
        settings: Settings,
        from: u64,
        known: Option<u64>,
    },
    Audio(SourceId, Vec<f32>),
    StartAfresh(SourceId),
    Finish(SourceId),
    Cancel(SourceId),
    Transcribe {
        source: SourceId,
        model: PathBuf,
        language: Option<String>,
        terms: Vec<String>,
        samples: Vec<f32>,
    },
    /// What the helper with this number said.
    Helper(u64, FromHelper),
    HelperGone {
        number: u64,
        wrong_version: bool,
    },
    Quit,
}

impl Client {
    /// `older` reads audio of a Source back from disk, when the client hasn't kept it: when the helper is far behind, and
    /// the last minute before the app itself stopped. Where nothing was recorded it gives silence. Both functions run on the client's own thread, so they shouldn't take long.
    pub fn start(
        helper: Helper,
        older: impl FnMut(SourceId, Range<u64>) -> io::Result<Vec<f32>> + Send + 'static,
        events: impl FnMut(Event) + Send + 'static,
    ) -> Self {
        let (inbox, messages) = channel();
        let supervisor = Supervisor {
            helper,
            older,
            events,
            inbox: inbox.clone(),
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
        Self { inbox }
    }

    /// Gets a model ready before it is needed, and keeps it ready.
    pub fn load(&self, model: PathBuf) {
        self.send(Inbox::Load(model));
    }

    pub fn unload(&self, model: PathBuf) {
        self.send(Inbox::Unload(model));
    }

    /// Starts to listen to a Source, and ends what it heard before. Audio follows from sample `from`.
    ///
    /// To go on after the app itself stopped, pass the stored `resume_from` as `from`, and where the last stored token
    /// starts as `known`. Tokens up to there aren't given again.
    pub fn listen(&self, source: SourceId, settings: Settings, from: u64, known: Option<u64>) {
        self.send(Inbox::Start { source, settings, from, known });
    }

    /// The next audio of a Source, without gaps. After a gap, [`finish`](Self::finish) and listen again.
    pub fn hear(&self, source: SourceId, samples: Vec<f32>) {
        self.send(Inbox::Audio(source, samples));
    }

    /// Makes the words so far final, and lets the model forget them. Do this in a silence.
    pub fn start_afresh(&self, source: SourceId) {
        self.send(Inbox::StartAfresh(source));
    }

    /// The Source ends here. [`Event::Finished`] comes after its last words.
    pub fn finish(&self, source: SourceId) {
        self.send(Inbox::Finish(source));
    }

    /// Stops at once, without the remaining words.
    pub fn cancel(&self, source: SourceId) {
        self.send(Inbox::Cancel(source));
    }

    /// Turns a whole recording into words, with times from its start. Live streams go on meanwhile.
    pub fn transcribe(
        &self,
        source: SourceId,
        model: PathBuf,
        language: Option<String>,
        terms: Vec<String>,
        samples: Vec<f32>,
    ) {
        self.send(Inbox::Transcribe { source, model, language, terms, samples });
    }

    fn send(&self, message: Inbox) {
        // The other side only leaves after `WrongHelper`, which the app knows about.
        let _ = self.inbox.send(message);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.send(Inbox::Quit);
    }
}

struct Supervisor<O, E> {
    helper: Helper,
    older: O,
    events: E,
    inbox: Sender<Inbox>,
    connection: Option<Connection>,
    /// How many helpers were started. The last one has this number.
    started: u64,
    runs: u64,
    /// Crashes since the helper last did something useful.
    crashes: u32,
    connect_at: Instant,
    /// Models to keep ready, and since when this helper loads them if they aren't yet.
    models: BTreeMap<PathBuf, Option<Instant>>,
    streams: BTreeMap<SourceId, Live>,
    recordings: BTreeMap<u64, Recording>,
}

struct Recording {
    source: SourceId,
    message: ToHelper,
    length: Duration,
    crashes: u32,
    /// When this helper got it.
    sent: Option<Instant>,
}

impl<O: FnMut(SourceId, Range<u64>) -> io::Result<Vec<f32>>, E: FnMut(Event)> Supervisor<O, E> {
    fn run(mut self, messages: &Receiver<Inbox>) {
        loop {
            self.send_work();
            let deadline = if self.connection.is_some() { self.deadline() } else { Some(self.connect_at) };
            let message = match deadline {
                Some(deadline) => messages.recv_timeout(deadline.saturating_duration_since(Instant::now())),
                None => messages.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(Inbox::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Inbox::HelperGone { number, wrong_version }) if self.listens_to(number) => {
                    if wrong_version {
                        return (self.events)(Event::WrongHelper);
                    }
                    self.helper_lost();
                }
                Ok(Inbox::Helper(number, message)) if self.listens_to(number) => self.hear_helper(message),
                Ok(Inbox::Helper(..) | Inbox::HelperGone { .. }) => {}
                Ok(message) => self.hear_app(message),
                Err(RecvTimeoutError::Timeout) if self.connection.is_some() => self.helper_lost(),
                Err(RecvTimeoutError::Timeout) => self.connect(),
            }
        }
    }

    fn listens_to(&self, number: u64) -> bool {
        self.connection.is_some() && number == self.started
    }

    /// When the helper counts as hung, if it has anything to do. Every job has its own moment, so that a long recording
    /// doesn't hide that a live stream hangs.
    fn deadline(&self) -> Option<Instant> {
        let Helper { patience, loading_patience, .. } = self.helper;
        let models = self.models.values().flatten().map(|since| *since + loading_patience);
        let streams = self.streams.values().filter(|live| live.waits()).map(|live| {
            let loads = live.heard == live.began;
            live.last_sign + if loads { loading_patience } else { patience }
        });
        let recordings = self.recordings.values();
        let recordings = recordings.filter_map(|job| Some(job.sent? + loading_patience + job.length));
        models.chain(streams).chain(recordings).min()
    }

    fn connect(&mut self) {
        self.started += 1;
        match Connection::open(&self.helper, self.started, &self.inbox) {
            Ok(connection) => {
                for (model, since) in &mut self.models {
                    *since = Some(Instant::now());
                    connection.send(ToHelper::Load(model.clone()));
                }
                self.connection = Some(connection);
            }
            Err(_) => self.helper_lost(),
        }
    }

    /// Prepares everything that isn't finished for the next helper.
    fn helper_lost(&mut self) {
        self.connection = None;
        let pause = if self.crashes == 0 { 0 } else { 1 << (self.crashes - 1).min(5) };
        self.connect_at = Instant::now() + Duration::from_secs(pause);
        self.crashes += 1;
        for live in self.streams.values_mut() {
            self.runs += 1;
            live.helper_lost(self.runs);
        }
        for recording in self.recordings.values_mut().filter(|recording| recording.sent.is_some()) {
            recording.sent = None;
            recording.crashes += 1;
        }
        let crashed = self.recordings.extract_if(.., |_, recording| recording.crashes == TRIES);
        let mut failed: Vec<_> = crashed.map(|(_, recording)| recording.source).collect();
        if self.crashes >= TRIES_TO_FINISH {
            failed.extend(self.streams.extract_if(.., |_, live| live.finishing).map(|(source, _)| source));
        }
        for source in failed {
            let reason = "the speech helper crashed on it again and again".into();
            (self.events)(Event::Failed { source, reason });
        }
    }

    fn send_work(&mut self) {
        let Some(connection) = &self.connection else { return };
        for recording in self.recordings.values_mut().filter(|recording| recording.sent.is_none()) {
            recording.sent = Some(Instant::now());
            connection.send(recording.message.clone());
        }
        let mut lost = Vec::new();
        for (source, live) in &mut self.streams {
            loop {
                match live.next(*source, &mut self.older) {
                    Ok(Some(message)) => connection.send(message),
                    Ok(None) => break,
                    Err(error) => {
                        connection.send(ToHelper::Cancel(live.stream(*source)));
                        lost.push((*source, error));
                        break;
                    }
                }
            }
        }
        for (source, error) in lost {
            self.streams.remove(&source);
            (self.events)(Event::Failed { source, reason: format!("earlier audio can't be read: {error}") });
        }
    }

    fn hear_app(&mut self, message: Inbox) {
        match message {
            Inbox::Load(model) => {
                if let Some(connection) = &self.connection {
                    connection.send(ToHelper::Load(model.clone()));
                }
                self.models.insert(model, Some(Instant::now()));
            }
            Inbox::Unload(model) => {
                if let Some(connection) = &self.connection {
                    connection.send(ToHelper::Unload(model.clone()));
                }
                self.models.remove(&model);
            }
            Inbox::Start { source, settings, from, known } => {
                self.runs += 1;
                self.streams.insert(source, Live::new(self.runs, settings, from, known));
            }
            Inbox::Audio(source, samples) => {
                if let Some(live) = self.streams.get_mut(&source) {
                    live.hear(samples);
                }
            }
            Inbox::StartAfresh(source) => {
                if let Some(live) = self.streams.get_mut(&source) {
                    live.start_afresh();
                }
            }
            Inbox::Finish(source) => {
                if let Some(live) = self.streams.get_mut(&source) {
                    live.finishing = true;
                }
            }
            Inbox::Cancel(source) => {
                if let (Some(live), Some(connection)) = (self.streams.remove(&source), &self.connection) {
                    connection.send(ToHelper::Cancel(live.stream(source)));
                }
            }
            Inbox::Transcribe { source, model, language, terms, samples } => {
                self.runs += 1;
                let length = Duration::from_secs(samples.len() as u64 / u64::from(SAMPLE_RATE));
                let stream = Stream { source, run: self.runs };
                let message = ToHelper::Transcribe { stream, model, language, terms, samples };
                self.recordings.insert(self.runs, Recording { source, message, length, crashes: 0, sent: None });
            }
            Inbox::Helper(..) | Inbox::HelperGone { .. } | Inbox::Quit => {}
        }
    }

    fn hear_helper(&mut self, message: FromHelper) {
        let event = match message {
            FromHelper::Loading(model) => Event::Loading(model),
            FromHelper::Loaded(model) => {
                let Some(since) = self.models.get_mut(&model) else { return };
                *since = None;
                Event::Loaded(model)
            }
            FromHelper::LoadFailed { model, reason } => {
                self.models.remove(&model);
                Event::LoadFailed { model, reason }
            }
            FromHelper::Heard { run, heard } => {
                let Some(live) = self.streams.get_mut(&heard.source).filter(|live| live.run == run) else { return };
                let before = live.told_until;
                let heard = live.take(heard);
                if live.told_until > before {
                    self.crashes = 0;
                }
                Event::Heard(heard)
            }
            FromHelper::Finished(Stream { source, run }) => {
                if self.streams.get(&source).is_none_or(|live| live.run != run) {
                    return;
                }
                self.streams.remove(&source);
                Event::Finished(source)
            }
            FromHelper::Transcribed { stream, tokens } => {
                if self.recordings.remove(&stream.run).is_none() {
                    return;
                }
                Event::Transcribed { source: stream.source, tokens }
            }
            FromHelper::Failed { stream: Stream { source, run }, reason } => {
                let live = self.streams.get(&source).is_some_and(|live| live.run == run);
                if live {
                    self.streams.remove(&source);
                } else if self.recordings.remove(&run).is_none() {
                    return;
                }
                Event::Failed { source, reason }
            }
        };
        (self.events)(event);
    }
}

/// One Source that is being listened to.
struct Live {
    run: u64,
    settings: Settings,
    started: bool,
    /// There is no audio from before this moment.
    first: u64,
    /// The newest audio, up to `end`.
    kept: VecDeque<f32>,
    end: u64,
    /// Where this helper's audio began, how far it was sent, and how far the helper has heard it.
    began: u64,
    sent: u64,
    heard: u64,
    /// When this helper last answered, or else when it got something to do.
    last_sign: Instant,
    resume_from: u64,
    /// Where the words should start afresh, and up to which of those moments this helper was told so.
    afresh: Vec<u64>,
    told_afresh: Option<u64>,
    finishing: bool,
    told_finish: bool,
    /// Where the last token starts that the app has.
    last: Option<u64>,
    /// The same when this helper started. It gives the tokens up to there once more.
    again_until: Option<u64>,
    /// The latest `heard_until` that the app was told.
    told_until: u64,
    /// What the app still has to hear about the Speakers model.
    voices_restarted: Option<u64>,
}

impl Live {
    fn new(run: u64, settings: Settings, from: u64, known: Option<u64>) -> Self {
        let mut live = Self {
            run,
            settings,
            started: false,
            first: if known.is_some() { 0 } else { from },
            kept: VecDeque::new(),
            end: from,
            began: from,
            sent: from,
            heard: from,
            last_sign: Instant::now(),
            resume_from: from,
            afresh: Vec::new(),
            told_afresh: None,
            finishing: false,
            told_finish: false,
            last: known,
            again_until: known,
            told_until: from,
            voices_restarted: None,
        };
        if known.is_some() {
            live.helper_lost(run);
        }
        live
    }

    fn stream(&self, source: SourceId) -> Stream {
        Stream { source, run: self.run }
    }

    /// Whether the helper still has something to do for it.
    fn waits(&self) -> bool {
        self.sent > self.heard || self.told_finish
    }

    fn hear(&mut self, samples: Vec<f32>) {
        if !self.finishing {
            self.end += samples.len() as u64;
            self.kept.extend(samples);
            self.kept.drain(..self.kept.len().saturating_sub(KEPT));
        }
    }

    fn start_afresh(&mut self) {
        if self.end > self.resume_from && self.afresh.last() != Some(&self.end) {
            self.afresh.push(self.end);
        }
    }

    fn helper_lost(&mut self, run: u64) {
        self.run = run;
        (self.started, self.told_afresh, self.told_finish) = (false, None, false);
        self.began = self.speakers_from();
        (self.sent, self.heard) = (self.began, self.began);
        self.again_until = self.last;
        self.voices_restarted = matches!(self.settings.company, Company::Several { .. }).then_some(self.began);
    }

    /// Where a new helper has to begin so that it recognises everybody.
    fn speakers_from(&self) -> u64 {
        match self.settings.company {
            Company::Alone { .. } => self.resume_from,
            Company::Several { .. } => self.resume_from.saturating_sub(RECOGNISE).max(self.first),
        }
    }

    /// What the helper should get next, if it can take more.
    fn next(
        &mut self,
        source: SourceId,
        older: &mut impl FnMut(SourceId, Range<u64>) -> io::Result<Vec<f32>>,
    ) -> io::Result<Option<ToHelper>> {
        let stream = self.stream(source);
        if !self.waits() {
            self.last_sign = Instant::now();
        }
        if !self.started {
            self.started = true;
            let (settings, from, words_from) = (self.settings.clone(), self.began, self.resume_from);
            return Ok(Some(ToHelper::Start { stream, settings, from, words_from }));
        }
        let afresh = self.afresh.iter().copied().find(|moment| self.told_afresh.is_none_or(|told| *moment > told));
        if afresh == Some(self.sent) {
            self.told_afresh = afresh;
            return Ok(Some(ToHelper::StartAfresh(stream)));
        }
        let until = afresh.unwrap_or(self.end).min(self.heard + AHEAD).min(self.sent + PIECE);
        if until > self.sent {
            let first = self.sent;
            let samples = self.audio(source, first..until, older)?;
            self.sent = until;
            return Ok(Some(ToHelper::Audio { stream, first, samples }));
        }
        if self.finishing && self.sent == self.end && !self.told_finish {
            self.told_finish = true;
            return Ok(Some(ToHelper::Finish(stream)));
        }
        Ok(None)
    }

    fn audio(
        &self,
        source: SourceId,
        wanted: Range<u64>,
        older: &mut impl FnMut(SourceId, Range<u64>) -> io::Result<Vec<f32>>,
    ) -> io::Result<Vec<f32>> {
        let kept_from = self.end - self.kept.len() as u64;
        if wanted.start < kept_from {
            let samples = older(source, wanted.clone())?;
            let whole = samples.len() as u64 == wanted.end - wanted.start;
            return if whole { Ok(samples) } else { Err(io::ErrorKind::UnexpectedEof.into()) };
        }
        let place = |moment: u64| (moment - kept_from) as usize;
        Ok(self.kept.range(place(wanted.start)..place(wanted.end)).copied().collect())
    }

    /// Takes in what the helper found, and leaves out what the app already has.
    fn take(&mut self, mut heard: Heard) -> Heard {
        heard.tokens.retain(|token| self.again_until.is_none_or(|last| token.start > last));
        self.last = heard.tokens.last().map(|token| token.start).or(self.last);
        self.heard = heard.heard_until;
        self.last_sign = Instant::now();
        self.told_until = self.told_until.max(heard.heard_until);
        heard.heard_until = self.told_until;
        self.resume_from = heard.resume_from;
        self.afresh.retain(|moment| *moment > heard.resume_from);
        heard.voices_restarted = self.voices_restarted.take();
        let kept_from = self.end - self.kept.len() as u64;
        self.kept.drain(..(self.speakers_from().saturating_sub(kept_from) as usize).min(self.kept.len()));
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
