//! Plays two recordings to the real speech helper and a real Notes model, one as the microphone and one as the app, in
//! real time. Nothing here records, takes the focus or touches the clipboard.
//!
//! ```sh
//! ./scripts/cargo build --release -p steno-speech --bin steno-speech-helper
//! export STENO_HELPER=<target>/release/steno-speech-helper STENO_MODELS=<folder with all three models>
//! export STENO_SOUNDS=<microphone.wav>,<app.wav> STENO_SECONDS=600 STENO_REPORT=<text file>
//! ./scripts/cargo test -p steno calls::real -- --ignored --nocapture
//! ```
use super::{
    mac::{Links, Mac, Older, read_older},
    *,
};
use crate::{
    engine,
    made_up::Keys,
    models::{Job, Package},
};
use core::prelude::v1::test;
use futures::channel::mpsc::unbounded;
use std::{
    env,
    fmt::Write as _,
    fs,
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Sender, channel},
    },
    thread,
};
use steno_core::transcript::{SourceId, TurnChange};
use steno_mac::{call::Event, microphone};
use steno_speech::{Client, Helper, ModelFile};

/// The real models behind two sides that are only files.
struct Real {
    mac: Mac,
    inbox: Sender<Input>,
    sounds: Arc<[Vec<f32>; 2]>,
    stops: Arc<AtomicBool>,
}

impl Parts for Real {
    fn time(&self) -> SystemTime {
        self.mac.time()
    }

    fn record(&mut self, call: u64, _: Option<&str>) -> Result<u64, steno_mac::Error> {
        const STEP: usize = SAMPLE_RATE as usize / 10;
        let (inbox, sounds, stops) = (self.inbox.clone(), self.sounds.clone(), self.stops.clone());
        thread::spawn(move || {
            let began = Instant::now();
            for (step, (own, app)) in sounds[0].chunks(STEP).zip(sounds[1].chunks(STEP)).enumerate() {
                thread::sleep((Duration::from_millis(100) * (step as u32 + 1)).saturating_sub(began.elapsed()));
                if stops.load(Ordering::Relaxed) {
                    break;
                }
                let chunk = |samples: &[f32]| microphone::Chunk { at: (step * STEP) as u64, samples: samples.into() };
                let _ =
                    inbox.send(Input::Sound { call, event: Event::Microphone(microphone::Event::Audio(chunk(own))) });
                let _ = inbox.send(Input::Sound { call, event: Event::App(microphone::Event::Audio(chunk(app))) });
                let _ = inbox.send(Input::Sound { call, event: Event::Voice(chunk(own)) });
            }
            let _ = inbox.send(Input::Stopped(call));
        });
        Ok(steno_mac::call::now())
    }

    fn stop_recording(&mut self, _: u64) {
        self.stops.store(true, Ordering::Relaxed);
    }

    fn is_open(&self, _: &str) -> bool {
        true
    }

    fn clear_again(&self, microphone: &[f32], app: &[f32]) -> Vec<f32> {
        self.mac.clear_again(microphone, app)
    }

    fn tells_people_apart(&self) -> bool {
        self.mac.tells_people_apart()
    }

    fn listen(&mut self, stream: u64, source: (CallId, SourceId), is_several: bool, from: u64) {
        self.mac.listen(stream, source, is_several, from);
    }

    fn hear(&mut self, stream: u64, samples: &[f32]) {
        self.mac.hear(stream, samples);
    }

    fn finish(&mut self, stream: u64) {
        self.mac.finish(stream);
    }

    fn forget(&mut self, stream: u64) {
        self.mac.forget(stream);
    }

    fn speech(&mut self, event: steno_speech::Event) -> Option<Input> {
        self.mac.speech(event)
    }

    fn language(&mut self, text: &str) -> Option<String> {
        self.mac.language(text)
    }

    fn clean(&mut self, ask: u64, prompt: String) {
        self.mac.clean(ask, prompt);
    }

    fn ask(&mut self, ask: u64, model: &TextModel, question: Question) {
        self.mac.ask(ask, model, question);
    }

    fn stop(&mut self, ask: u64) {
        self.mac.stop(ask);
    }

    fn use_servers(&mut self, servers: Vec<String>) {
        self.mac.use_servers(servers);
    }

    fn use_speech(&mut self, model: PathBuf) {
        self.mac.use_speech(model);
    }

    fn pressure(&self) -> Pressure {
        self.mac.pressure()
    }

    fn show(&mut self, update: Update) {
        self.mac.show(update);
    }
}

fn wav(path: &str, seconds: usize) -> Vec<f32> {
    let mut file = hound::WavReader::open(path).expect("a WAV file");
    assert_eq!((file.spec().sample_rate, file.spec().channels), (SAMPLE_RATE, 1));
    let samples = file.samples::<i16>().take(seconds * SAMPLE_RATE as usize);
    samples.map(|sample| f32::from(sample.expect("a sample")) / 32768.).collect()
}

/// The memory of this process and everything that it started, in MB, by name.
fn memory() -> BTreeMap<String, u64> {
    let list = Command::new("ps").args(["-axo", "pid=,ppid=,comm="]).output().expect("ps");
    let list = String::from_utf8_lossy(&list.stdout).into_owned();
    let all: Vec<_> = list
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let (pid, parent) = (parts.next()?.parse::<u32>().ok()?, parts.next()?.parse::<u32>().ok()?);
            Some((pid, parent, parts.next()?.rsplit('/').next()?.to_owned()))
        })
        .collect();
    let mut ours = vec![std::process::id()];
    let mut found = BTreeMap::new();
    while let Some(pid) = ours.pop() {
        ours.extend(all.iter().filter(|(_, parent, _)| *parent == pid).map(|(pid, ..)| *pid));
        let name = all.iter().find(|(id, ..)| *id == pid).map(|(.., name)| name.clone()).unwrap_or_default();
        let out = Command::new("footprint").arg(pid.to_string()).output().expect("footprint");
        let out = String::from_utf8_lossy(&out.stdout).into_owned();
        let mut size = out.lines().find_map(|line| line.split_once("Footprint: ")).map(|(_, rest)| rest.split(' '));
        let number = size.as_mut().and_then(|size| size.next()?.parse::<f64>().ok()).unwrap_or_default();
        let unit = size.as_mut().and_then(Iterator::next).unwrap_or_default();
        let factor = if unit.starts_with("GB") {
            1024.
        } else if unit.starts_with("KB") {
            1. / 1024.
        } else {
            1.
        };
        if !matches!(name.as_str(), "ps" | "footprint" | "sh") {
            *found.entry(name).or_default() += (number * factor) as u64;
        }
    }
    found
}

#[test]
#[ignore = "needs the models, and takes as long as the sound"]
fn a_real_call_from_two_recordings() {
    let from = |name: &str| env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let seconds: usize = env::var("STENO_SECONDS").map_or(600, |seconds| seconds.parse().unwrap());
    let sounds = from("STENO_SOUNDS");
    let (own, app) = sounds.split_once(',').expect("two files");
    let sounds = Arc::new([own, app].map(|path| wav(path, seconds)));
    // With `STENO_TRIAL`, the app can show this Call afterwards.
    let folder = env::var_os("STENO_TRIAL").map_or_else(|| tempfile::tempdir().unwrap().keep(), Into::into);
    let keys = Keys::new(folder.join("keys"));
    let store = Store::open(&folder.join("store"), &keys).unwrap();
    let models = PathBuf::from(from("STENO_MODELS"));
    let words = env::var("STENO_WORDS").unwrap_or(ModelFile::WORDS.name().into());

    let (inbox, input) = channel();
    let (engine, _now) = channel();
    let (window, mut shown) = unbounded();
    let older = Older::default();
    *older.lock().unwrap() = store.share().ok().map(|store| (store, CallId(0), None));
    let (for_events, for_older, for_damage) = (inbox.clone(), older.clone(), inbox.clone());
    let speech = Client::start(
        Helper::new(from("STENO_HELPER").into()),
        move |_, source, range| read_older(&for_older, source, &range, &for_damage),
        move |event| drop(for_events.send(Input::Speech(event))),
    );
    let log = folder.join("steno.log");
    let links = Links {
        inbox: inbox.clone(),
        engine,
        window,
        models: models.clone(),
        speech: Arc::new(speech),
        texts: Arc::new(crate::texts::Texts::new(models.clone()).unwrap()),
        older,
        log: Log::to(log.clone()),
    };
    // A server of its own, so nothing of somebody else's is touched.
    let mac = Mac::new(links, models.join(words), Vec::new());
    let real = Real { mac, inbox: inbox.clone(), sounds, stops: Arc::default() };
    let settings = Settings {
        memory: 16,
        cleans: true,
        notes: Some(TextModel::Local(Package::of(Job::CallNotes, "Ministral 3 3B 2512", 16).unwrap().path(&models))),
        folder: Some(folder.join("files")),
        ..Settings::default()
    };
    fs::create_dir_all(folder.join("files")).unwrap();
    let gate = Arc::new(Gate::default());
    let calls = Calls::new(real, store, settings, Log::to(log.clone()), gate.clone());
    let runs = thread::spawn(move || calls.run(&input));

    let mut report = String::new();
    let mut page: Option<Page> = None;
    let (mut delays, mut most) = (Vec::new(), BTreeMap::<String, u64>::new());
    let (mut began, mut looked, mut stopped) = (Instant::now(), Instant::now(), None);
    let wish = |wish: Wish| {
        gate.hear(&wish);
        inbox.send(wish.into()).unwrap();
    };
    wish(Wish::Start(Some(("test.app".into(), "Meeting".into()))));
    began += Duration::ZERO;
    let mut noted = 0;
    loop {
        while let Ok(update) = shown.try_recv() {
            let engine::Update::Call(_, change) = update else { continue };
            match &change {
                Change::Opened(_) => began = Instant::now(),
                Change::Heard(_, update) if stopped.is_none() => {
                    for change in &update.changes {
                        let (TurnChange::Started(steno_core::transcript::Turn { end, .. })
                        | TurnChange::Grew { end, .. }) = change
                        else {
                            continue;
                        };
                        delays.push(began.elapsed().saturating_sub(time(*end)));
                    }
                }
                Change::Notes(notes) if notes.lines().len() != noted => {
                    noted = notes.lines().len();
                    let _ = writeln!(report, "{:>4} s: {noted} lines in the Notes", began.elapsed().as_secs());
                }
                Change::Status(status) => {
                    let _ = writeln!(report, "{:>4} s: {status:?}", began.elapsed().as_secs());
                }
                _ => {}
            }
            match (&mut page, change) {
                (page, Change::Opened(new)) => *page = Some(*new),
                (Some(page), change) => page.apply(change),
                _ => {}
            }
        }
        if looked.elapsed() > Duration::from_secs(5) {
            looked = Instant::now();
            for (name, size) in memory() {
                let most = most.entry(name).or_default();
                *most = size.max(*most);
            }
        }
        if stopped.is_none() && began.elapsed() > Duration::from_secs(seconds as u64) {
            wish(Wish::Stop);
            stopped = Some(Instant::now());
        }
        if stopped.is_some_and(|_| {
            page.as_ref().is_some_and(|page| page.status.as_ref().is_none_or(|status| status.phase == Phase::Complete))
        }) {
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(seconds as u64 + 300), "it never ends:\n{report}");
        thread::sleep(Duration::from_millis(20));
    }
    let page = page.unwrap();
    let ending = stopped.unwrap().elapsed();
    inbox.send(Input::Quit { loses: false }).unwrap();
    runs.join().unwrap();

    delays.sort_unstable();
    let delay = |share: usize| delays[(delays.len() - 1) * share / 100].as_secs_f32();
    let _ = writeln!(report, "\nwords: half within {:.1} s, 95 of 100 within {:.1} s", delay(50), delay(95));
    let _ = writeln!(report, "everything was done {:.0} s after the end", ending.as_secs_f32());
    let _ = writeln!(report, "memory at most, in MB: {most:?}, together {}", most.values().sum::<u64>());
    let _ = writeln!(report, "people: {:?}", page.people.iter().map(|who| page.name(*who)).collect::<Vec<_>>());
    let _ = writeln!(report, "\n# {}\n{}\n", page.title, page.notes.summary);
    for line in page.notes.lines() {
        let _ = writeln!(report, "- {:?} at {}: {line}", line.kind, time(line.at).as_secs());
    }
    let _ = writeln!(report, "\nlog:\n{}", fs::read_to_string(&log).unwrap_or_default());
    for turn in page.turns() {
        let text = page.cleaned.get(&turn.id).unwrap_or(&turn.text);
        let _ = writeln!(report, "{:>4} {}: {text}", time(turn.start).as_secs(), page.name(turn.speaker));
    }
    println!("{report}");
    if let Ok(path) = env::var("STENO_REPORT") {
        fs::write(path, &report).unwrap();
    }
    assert!(!page.turns().is_empty() && !page.notes.lines().is_empty());
    assert_eq!(page.sources.len(), 2);
}
