//! Everything around a Call, played by the test: two sides that talk in tones, models that understand them, and a clock.
use super::{parts::*, *};
use crate::made_up::{Keys, WORD, WORDS, hear, say};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::UNIX_EPOCH,
};
use steno_core::transcript::{Activity, SourceId, Token};
use steno_mac::{call::Event as Side, microphone};
use steno_speech::{Heard, Words};
use tempfile::TempDir;

/// This person's tones are louder than those of the first one.
const LOUDER: f32 = 2.;

/// Something that happens once, to this.
pub type Once<T> = Box<dyn FnOnce(&T)>;

pub struct Fake {
    pub answers: VecDeque<Input>,
    pub time: SystemTime,
    /// The clock of the recording, in nanoseconds.
    clock: Arc<AtomicU64>,
    /// The Speakers model is there.
    pub knows_people: bool,
    /// The end of a recording only comes when the test says so.
    pub is_late: bool,
    /// Something happens when somebody asks for the time, after this many times more.
    pub happens: RefCell<Option<(u32, Once<Gate>)>>,
    gate: Arc<Gate>,
    /// Steno may not record.
    pub is_forbidden: bool,
    pub is_app_open: bool,
    /// The speech models give nothing for now.
    pub is_slow: bool,
    pub pressure: Pressure,
    /// The text model answers.
    pub thinks: bool,
    /// The folder of the Call can't be read.
    pub misses_project: bool,
    /// The folders that were in the questions.
    pub projects: Vec<Option<PathBuf>>,
    /// It answers that it can't, and why.
    pub fails: Option<Failure>,
    /// Who was asked, for each question.
    pub models: Vec<TextModel>,
    /// Questions that got no answer yet.
    pub waiting: Vec<(u64, Question)>,
    /// A stream that has to finish gives nothing any more.
    pub is_stuck: bool,
    /// Every stream breaks off as soon as it gets sound.
    pub is_broken: bool,
    /// The next one gives this much of a word before it does.
    pub half: Option<&'static str>,
    /// What the text model answers, instead of what it would find.
    pub says: Option<fn(&Question) -> Option<String>>,

    pub app: Option<String>,
    pub is_recording: bool,
    /// The number and the first moment of the last recording.
    pub recording: (u64, u64),
    streams: BTreeMap<u64, Stream>,
    /// Everything that a text model got to see.
    pub asked: Vec<String>,
    pub servers: Vec<String>,
    pub updates: Vec<Update>,
    pub now: Option<Now>,
}

struct Stream {
    source: SourceId,
    is_alone: bool,
    from: u64,
    sound: Vec<f32>,
    told: usize,
    is_new: bool,
}

impl Stream {
    /// What the models hear in the sound so far.
    fn listen(&mut self, is_last: bool) -> Heard {
        let words = hear(&self.sound);
        let words: Vec<_> = words.into_iter().filter(|(.., end)| is_last || *end < self.sound.len()).collect();
        let new = &words[self.told..];
        let place = |at: usize| self.from + at as u64;
        let token = |(word, start, end): &(&str, usize, usize)| Token {
            text: format!(" {word}"),
            start: place(*start),
            end: place(*end),
        };
        let voice = |(_, start, end): &(&str, usize, usize)| Activity {
            voice: u32::from(self.sound[*start].abs() > 0.15),
            start: place(*start),
            end: place(*end),
            level: 1.,
        };
        let heard = place(self.sound.len());
        // A word that isn't over yet can still come.
        let until = if is_last { heard } else { heard.saturating_sub(WORD as u64).max(self.from) };
        let mut heard_words = Vec::new();
        if self.is_new {
            heard_words.push(Words::StartedAfresh { at: self.from, heard_from: self.from });
        }
        heard_words.push(Words::Heard(new.iter().map(token).collect()));
        let heard = Heard {
            source: self.source,
            words: heard_words,
            words_until: until,
            voices_from: (self.is_new && !self.is_alone).then_some(self.from),
            activity: if self.is_alone { Vec::new() } else { new.iter().map(voice).collect() },
            voices_until: until,
            heard_until: heard,
        };
        (self.told, self.is_new) = (words.len(), false);
        heard
    }
}

impl Fake {
    fn think(&mut self, ask: u64, question: &Question) {
        let said = self.says.and_then(|says| says(question));
        let answer = Answer {
            text: said.unwrap_or_else(|| think(question)),
            is_cut_off: false,
            misses_project: self.misses_project,
        };
        self.answers.push_back(Input::Answered { ask, answer: Ok(answer) });
    }
}

impl Parts for Fake {
    fn time(&self) -> SystemTime {
        let happens = self.happens.take().and_then(|(left, act)| match left {
            0 => Some(act),
            _ => {
                self.happens.replace(Some((left - 1, act)));
                None
            }
        });
        happens.into_iter().for_each(|act| act(&self.gate));
        self.time
    }

    fn record(&mut self, call: u64, app: Option<&str>) -> Result<u64, steno_mac::Error> {
        if self.is_forbidden {
            return Err(steno_mac::Error::NoMicrophonePermission);
        }
        assert!(!self.is_recording, "one at a time");
        (self.app, self.is_recording) = (app.map(str::to_owned), true);
        self.recording = (call, self.clock.load(Ordering::Relaxed));
        Ok(self.recording.1)
    }

    fn stop_recording(&mut self, _: u64) {
        self.is_recording = false;
        if !self.is_late {
            self.answers.push_back(Input::Stopped(self.recording.0));
        }
    }

    /// There is no echo here, and the real canceller would bend the tones.
    fn clear_again(&self, microphone: &[f32], app: &[f32]) -> Vec<f32> {
        assert_eq!(microphone.len(), app.len());
        microphone.into()
    }

    fn tells_people_apart(&self) -> bool {
        self.knows_people
    }

    fn is_open(&self, _: &str) -> bool {
        self.is_app_open
    }

    fn listen(&mut self, stream: u64, (_, source): (CallId, SourceId), is_several: bool, from: u64) {
        let new = Stream { source, is_alone: !is_several, from, sound: Vec::new(), told: 0, is_new: true };
        self.streams.insert(stream, new);
    }

    fn hear(&mut self, stream: u64, samples: &[f32]) {
        if self.is_broken
            && let Some(there) = self.streams.remove(&stream)
        {
            if let Some(half) = self.half.take() {
                let start = there.from + there.sound.len() as u64;
                let word = Token { text: format!(" {half}"), start, end: start + samples.len() as u64 };
                let until = start + samples.len() as u64;
                let heard = Heard {
                    source: there.source,
                    words: vec![Words::Heard(vec![word])],
                    words_until: until,
                    voices_from: None,
                    activity: Vec::new(),
                    voices_until: until,
                    heard_until: until,
                };
                self.answers.push_back(Input::Heard { stream, heard });
            }
            return self.answers.push_back(Input::Ended { stream, is_whole: false });
        }
        let Some(there) = self.streams.get_mut(&stream) else { return };
        there.sound.extend(samples);
        if !self.is_slow {
            let heard = there.listen(false);
            self.answers.push_back(Input::Heard { stream, heard });
        }
    }

    fn finish(&mut self, stream: u64) {
        if self.is_stuck {
            return;
        }
        if let Some(mut there) = self.streams.remove(&stream) {
            self.answers.push_back(Input::Heard { stream, heard: there.listen(true) });
            self.answers.push_back(Input::Ended { stream, is_whole: true });
        }
    }

    fn forget(&mut self, stream: u64) {
        self.streams.remove(&stream);
    }

    fn speech(&mut self, _: steno_speech::Event) -> Option<Input> {
        None
    }

    fn language(&mut self, _: &str) -> Option<String> {
        Some("English".into())
    }

    fn clean(&mut self, ask: u64, prompt: String) {
        let (_, piece) = prompt.rsplit_once('\n').expect("the piece is the last line");
        self.answers.push_back(Input::Cleaned { ask, answer: Some(piece.replace("uh ", "")) });
    }

    fn ask(&mut self, ask: u64, model: &TextModel, question: Question) {
        self.models.push(model.clone());
        self.asked.push(question.text.clone());
        self.projects.push(question.project.clone());
        if let Some(why) = self.fails {
            self.answers.push_back(Input::Answered { ask, answer: Err(why) });
        } else if self.thinks {
            self.think(ask, &question);
        } else {
            self.waiting.push((ask, question));
        }
    }

    fn stop(&mut self, ask: u64) {
        self.waiting.retain(|(waits, _)| *waits != ask);
    }

    fn use_servers(&mut self, servers: Vec<String>) {
        self.servers = servers;
    }

    fn use_speech(&mut self, _: PathBuf) {}

    fn pressure(&self) -> Pressure {
        self.pressure
    }

    fn show(&mut self, update: Update) {
        if let Update::Now(now) = &update {
            self.now = now.clone();
        }
        self.updates.push(update);
    }
}

/// A model that finds a decision in every line with "friday", and a question in every line with "lunch".
fn think(question: &Question) -> String {
    let Some(schema) = &question.schema else { return format!("# Mail\n\nAbout this: {}", last_line(&question.text)) };
    let fields = &schema["properties"];
    if fields.get("pairs").is_some() {
        return json!({ "pairs": [] }).to_string();
    }
    if fields.get("boxes").is_some() {
        let is_new = |word: &&str| !question.text.contains(&format!("| {word}"));
        let boxes = ["Friday", "[person 1]", "Lunch"].into_iter().filter(is_new);
        let boxes = boxes.filter(|word| question.text.contains(&word.to_lowercase()));
        let boxes: Vec<_> = boxes.map(|word| json!({ "id": word, "text": word, "group": "" })).collect();
        return json!({ "boxes": boxes, "arrows": [], "remove": [] }).to_string();
    }
    if fields.get("changes").is_some() {
        return json!({ "changes": [] }).to_string();
    }
    if fields.get("title").is_some() {
        return json!({ "title": "The next meeting", "summary": "They meet on friday." }).to_string();
    }
    let new = question.text.rsplit("New:\n").next().unwrap_or_default();
    let lines = |word: &str, text: &str| -> Vec<Value> {
        let lines = new.lines().filter(|line| line.contains(word)).filter_map(|line| line.split_once(". "));
        let numbers = lines.filter_map(|(number, _)| number.parse::<usize>().ok());
        numbers.map(|n| json!({ "from": [n], "replaces": "new", "text": text })).collect()
    };
    let (decisions, open) = (lines("friday", "Meet on friday"), lines("lunch", "Who has lunch?"));
    json!({ "outcome": "", "todos": [], "decisions": decisions, "open": open }).to_string()
}

fn last_line(text: &str) -> &str {
    text.lines().rfind(|line| line.contains("friday")).unwrap_or_default()
}

/// A room with a Mac in it, and people who talk there and in an app.
pub struct Room {
    pub calls: Option<Calls<Fake>>,
    pub now: Duration,
    pub folder: TempDir,
    pub store: PathBuf,
    pub keys: Arc<Keys>,
    pub settings: Settings,
    clock: Arc<AtomicU64>,
    /// The app dies after hearing this many more things.
    pub dies_after: Option<usize>,
    /// What happens at the next start, once the store is open.
    pub before_start: Option<Once<Fake>>,
    /// A Call couldn't start.
    pub has_failed: bool,
    /// Somebody else sits at the microphone.
    pub is_other: bool,
    /// Steno is gone, or it asked whether it may go without what isn't saved of this Call.
    pub has_left: bool,
    pub asks: Option<CallId>,
    /// What the window shows of the Call that is open.
    pub seen: Option<Page>,
    /// What went to T3 Code.
    pub for_t3_code: Vec<ForT3Code>,
}

pub fn teams() -> Wish {
    Wish::Start(Some(("com.microsoft.teams2".into(), "Teams".into())))
}

impl Room {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let keys = Arc::new(Keys::new(folder.path().join("keys")));
        let settings = Settings {
            memory: 16,
            cleans: true,
            reminds: true,
            notes: Some(TextModel::Local("notes.gguf".into())),
            ..Settings::default()
        };
        let store = folder.path().join("store");
        let mut room = Self {
            calls: None,
            now: Duration::from_secs(1),
            folder,
            store,
            keys,
            settings,
            clock: Arc::default(),
            dies_after: None,
            before_start: None,
            has_failed: false,
            is_other: false,
            has_left: false,
            asks: None,
            seen: None,
            for_t3_code: Vec::new(),
        };
        room.start();
        room
    }

    pub fn start(&mut self) {
        self.clock.store(self.now.as_nanos() as u64, Ordering::Relaxed);
        let clock = self.clock.clone();
        let gate = Arc::new(Gate::new(move || clock.load(Ordering::Relaxed)));
        let fake = Fake {
            happens: RefCell::default(),
            gate: gate.clone(),
            answers: VecDeque::new(),
            time: self.time(),
            clock: self.clock.clone(),
            knows_people: true,
            is_late: false,
            is_forbidden: false,
            is_app_open: true,
            is_slow: false,
            pressure: Pressure::None,
            thinks: true,
            misses_project: false,
            projects: Vec::new(),
            fails: None,
            models: Vec::new(),
            waiting: Vec::new(),
            is_stuck: false,
            is_broken: false,
            half: None,
            says: None,
            app: None,
            is_recording: false,
            recording: (0, 0),
            streams: BTreeMap::new(),
            asked: Vec::new(),
            servers: Vec::new(),
            updates: Vec::new(),
            now: None,
        };
        let store = Store::open(&self.store, &*self.keys).unwrap();
        let log = Log::to(self.folder.path().join("steno.log"));
        let mut calls = Calls::new(fake, store, self.settings.clone(), log, gate);
        self.seen = None;
        self.before_start.take().into_iter().for_each(|happens| happens(&calls.desk.parts));
        calls.start(self.now);
        self.calls = Some(calls);
        self.answer();
    }

    /// The app dies here and starts again.
    pub fn restart(&mut self) {
        (self.calls, self.dies_after) = (None, None);
        self.start();
    }

    fn time(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_780_000_000) + self.now
    }

    pub fn fake(&mut self) -> &mut Fake {
        &mut self.calls.as_mut().expect("the app runs").desk.parts
    }

    pub fn gate(&self) -> Arc<Gate> {
        self.calls.as_ref().expect("the app runs").desk.gate.clone()
    }

    pub fn wish(&mut self, wish: Wish) {
        self.clock.store(self.now.as_nanos() as u64, Ordering::Relaxed);
        if self.calls.is_some() {
            self.gate().hear(&wish);
        }
        self.send(wish.into());
    }

    pub fn send(&mut self, input: Input) {
        if let Some(calls) = &mut self.calls {
            calls.desk.parts.answers.push_back(input);
            self.answer();
        }
    }

    fn answer(&mut self) {
        let time = self.time();
        self.clock.store(self.now.as_nanos() as u64, Ordering::Relaxed);
        while let Some(calls) = &mut self.calls
            && let Some(input) = calls.desk.parts.answers.pop_front()
        {
            calls.desk.parts.time = time;
            calls.hear(input, self.now);
            self.has_left = calls.has_left(self.now);
            for update in std::mem::take(&mut calls.desk.parts.updates) {
                match (update, &mut self.seen) {
                    (Update::Page(_, Change::Opened(page)), seen) => *seen = Some(*page),
                    (Update::NotStarted(_), _) => self.has_failed = true,
                    (Update::Unsaved(call), _) => self.asks = Some(call),
                    (Update::Page(_, Change::ForT3Code(_, text)), _) => self.for_t3_code.push(*text),
                    (Update::Page(call, change), Some(seen)) if seen.id == call => seen.apply(change),
                    _ => {}
                }
            }
            if let Some(left) = &mut self.dies_after {
                *left -= 1;
                if *left == 0 {
                    self.calls = None;
                }
            }
        }
    }

    /// Files are written beside the Calls, so a test waits until they are there.
    pub fn write_files(&self) {
        self.calls.as_ref().expect("the app runs").desk.copies.finish(Duration::from_secs(5));
    }

    /// The text model answers everything that waits.
    pub fn think(&mut self) {
        self.fake().thinks = true;
        for (ask, question) in std::mem::take(&mut self.fake().waiting) {
            self.fake().think(ask, &question);
        }
        self.answer();
    }

    pub fn wait(&mut self, time: Duration) {
        let until = self.now + time;
        while let Some(wake_at) = self.calls.as_ref().and_then(Calls::wake_at).filter(|wake_at| *wake_at <= until)
            && !self.has_left
        {
            self.now = self.now.max(wake_at);
            self.send(Input::Tick);
        }
        self.now = until;
    }

    /// Both sides talk for the same time. In the app, `two` is what a second person says after the first.
    pub fn talk(&mut self, microphone: &str, one: &str, two: &str) {
        let mut app = say(one);
        app.extend(say(two).into_iter().map(|sample| sample * LOUDER));
        let mut own = say(microphone);
        own.iter_mut().filter(|_| self.is_other).for_each(|sample| *sample *= LOUDER);
        let length = own.len().max(app.len()).next_multiple_of(STEP);
        own.resize(length, 0.);
        app.resize(length, 0.);
        for (own, app) in own.chunks(STEP).zip(app.chunks(STEP)) {
            let began = self.now.as_nanos() as u64;
            self.wait(Duration::from_millis(100));
            let Some(calls) = &self.calls else { return };
            if !calls.desk.parts.is_recording {
                continue;
            }
            let (call, since) = calls.desk.parts.recording;
            let at = steno_mac::call::place(since, began);
            let audio = |samples: &[f32]| microphone::Event::Audio(microphone::Chunk { at, samples: samples.into() });
            let voice = microphone::Chunk { at, samples: own.into() };
            let has_app = calls.desk.parts.app.is_some();
            self.send(Input::Sound { call, event: Side::Microphone(audio(own)) });
            if has_app {
                self.send(Input::Sound { call, event: Side::App(audio(app)) });
            }
            self.send(Input::Sound { call, event: Side::Voice(voice) });
        }
    }

    /// Every sample on the disk, and 0 where there is none. And how many there are.
    pub fn sound(&self, call: CallId, source: u32) -> (Vec<f32>, usize) {
        let store = Store::open(&self.store, &*self.keys).unwrap();
        let mut sound = store.listen(steno_store::Audio::Call(call, SourceId(source))).unwrap().unwrap();
        let (mut line, mut count) = (vec![0.; sound.end() as usize], 0);
        for piece in sound.pieces_from(0).map(Result::unwrap) {
            line[piece.start as usize..][..piece.samples.len()].copy_from_slice(&piece.samples);
            count += piece.samples.len();
        }
        (line, count)
    }

    /// Every word on the disk, and in which tenth of a second of the Call it begins.
    pub fn kept(&self, call: CallId, source: u32) -> Vec<(&'static str, u64)> {
        let (line, _) = self.sound(call, source);
        hear(&line).into_iter().map(|(word, start, _)| (word, (start as u64 + 800) / 1_600)).collect()
    }

    /// The Call that was started last.
    pub fn last(&self) -> Call {
        Store::open(&self.store, &*self.keys).unwrap().calls().unwrap().remove(0)
    }

    pub fn page(&self, call: CallId) -> Page {
        load(&Store::open(&self.store, &*self.keys).unwrap(), call).unwrap()
    }

    /// Who said what, in order, as the store has it.
    pub fn said(&self, call: CallId) -> Vec<(String, String)> {
        said(&self.page(call))
    }
}

pub fn said(page: &Page) -> Vec<(String, String)> {
    let text = |turn: &steno_core::transcript::Turn| page.cleaned.get(&turn.id).unwrap_or(&turn.text).clone();
    page.turns().into_iter().map(|turn| (page.name(turn.speaker), text(turn))).collect()
}

const STEP: usize = SAMPLE_RATE as usize / 10;

/// Every word that a text has, to compare without the turns.
pub fn words(said: &[(String, String)]) -> Vec<&str> {
    let words = said.iter().flat_map(|(_, text)| text.split(' '));
    words.filter(|word| WORDS.contains(word)).collect()
}
