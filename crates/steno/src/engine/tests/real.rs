//! Dictates files to the real speech helper and Apple's real model. The microphone and the field are still played, so
//! this never listens, takes the focus or touches the clipboard.
//!
//! ```sh
//! ./scripts/cargo build --release -p steno-speech --bin steno-speech-helper
//! export STENO_HELPER=<target>/release/steno-speech-helper STENO_MODELS=<folder> STENO_SOUNDS=<list of WAV files>
//! ./scripts/cargo test -p steno real -- --ignored --nocapture --test-threads 1
//! ```
use super::{
    super::mac::{Mac, Paths},
    *,
};
use crate::engine::world::World;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use std::{
    env,
    process::{self, Command},
    sync::mpsc::{Sender, channel},
    thread,
};

/// The real models behind a microphone and a field that aren't.
struct Real {
    mac: Mac,
    inbox: Sender<Input>,
    recording: Option<Id>,
    written: Sender<(Instant, String)>,
    /// What happened since the release, for the owner of the clock.
    released: Instant,
    steps: Vec<String>,
}

impl Real {
    fn step(&mut self, what: &str) {
        self.steps.push(format!("{what} {}", self.released.elapsed().as_millis()));
    }
}

impl World for Real {
    fn front_app(&mut self) -> Option<AppRule> {
        None
    }

    fn record(&mut self, id: Id) -> Result<(), steno_mac::Error> {
        self.recording = Some(id);
        Ok(())
    }

    fn key_is_known(&mut self) {}

    fn stop_recording(&mut self) {
        (self.released, self.steps) = (Instant::now(), Vec::new());
        // It comes after the sound that is in the inbox already, as it does with a real microphone.
        self.recording.take().map(|id| self.inbox.send(Input::Stopped(id)));
    }

    fn load_speech(&mut self, model: &Path) {
        self.mac.load_speech(model);
    }

    fn unload_speech(&mut self) {
        self.mac.unload_speech();
    }

    fn listen(&mut self, id: Id, model: &Path, from: u64) {
        self.mac.listen(id, model, from);
    }

    fn hear(&mut self, id: Id, samples: &[f32]) {
        self.mac.hear(id, samples);
    }

    fn finish_live(&mut self, id: Id) {
        self.mac.finish_live(id);
    }

    fn stop_live(&mut self, id: Id) {
        self.mac.stop_live(id);
    }

    fn transcribe(&mut self, id: Id, piece: usize, model: &Path, terms: Vec<String>, samples: &[f32]) {
        self.step(&format!("{:.1} s of sound", samples.len() as f32 / SECOND as f32));
        self.mac.transcribe(id, piece, model, terms, samples);
    }

    fn speech(&mut self, event: steno_speech::Event) -> Vec<Input> {
        if let steno_speech::Event::Transcribed { .. } = event {
            self.step("heard");
        }
        self.mac.speech(event)
    }

    fn start_calls(&mut self, _: Store, _: calls::Settings) {}

    fn tell_calls(&mut self, input: calls::Input) {
        if let calls::Input::Quit { .. } = input {
            let _ = self.inbox.send(Input::CallsLeft);
        }
    }

    fn start_tabs(&mut self, _: Store, _: crate::tab::Settings) {}

    fn tell_tabs(&mut self, _: crate::tab::Input) {}

    fn look_for_stenotab(&mut self, _: SystemTime, _: i64) {}

    fn read_stenotab(&mut self, _: u64, _: SystemTime) {}

    fn start_agents(&mut self, _: Store, _: crate::agents::Settings) {}

    fn tell_agents(&mut self, _: crate::agents::Settings) {}

    fn guard(&mut self, _: bool) {}

    fn has_t3_code(&self) -> bool {
        false
    }

    fn countries(&self) -> Vec<String> {
        Vec::new()
    }

    fn language(&mut self, text: &str) -> Option<String> {
        self.mac.language(text)
    }

    fn clean(&mut self, ask: u64, prompt: String) {
        let piece = prompt.rsplit('\n').next().unwrap_or_default();
        self.step(&format!("{} words to clean", piece.split(' ').count()));
        self.mac.clean(ask, prompt);
    }

    fn stop_cleaning(&mut self, ask: u64) {
        self.mac.stop_cleaning(ask);
    }

    fn wake_cleaner(&mut self) {
        self.mac.wake_cleaner();
    }

    fn find_place(&mut self, id: Id) {
        let _ = self.inbox.send(Input::Place { id, place: Ok(Around::default()) });
    }

    fn write(&mut self, id: Id, text: String) {
        self.step("written");
        println!("ms after the release: {}", self.steps.join(", "));
        let _ = self.written.send((Instant::now(), text));
        let _ = self.inbox.send(Input::Written { id, result: Ok(()) });
    }

    fn stop_writing(&mut self, _: Id) -> bool {
        false
    }

    fn watch_field(&mut self, _: Id) {}

    fn stop_watching(&mut self) {}

    fn download(&mut self, number: u64, package: Package, models: PathBuf) {
        self.mac.download(number, package, models);
    }

    fn stop_download(&mut self) {
        self.mac.stop_download();
    }

    fn ask_for(&mut self, _: Permission) {}

    fn launch_at_login(&mut self, _: bool) {}

    fn later(&mut self, chore: Chore) {
        self.mac.later(chore);
    }

    fn show(&mut self, update: Update) {
        self.mac.show(update);
    }
}

struct Studio {
    inbox: Sender<Input>,
    updates: UnboundedReceiver<Update>,
    written: Receiver<(Instant, String)>,
    engine: Option<thread::JoinHandle<()>>,
    /// The Engine numbers the dictations from 1.
    count: Id,
    _folder: TempDir,
}

impl Studio {
    fn new() -> Self {
        let path = |name| PathBuf::from(env::var_os(name).unwrap_or_else(|| panic!("{name} is missing")));
        let mut studio = Self::with(path("STENO_HELPER"), path("STENO_MODELS"));
        let started = Instant::now();
        while !studio.is_ready() {
            assert!(started.elapsed() < Duration::from_secs(60), "the speech model doesn't load");
            thread::sleep(Duration::from_millis(20));
        }
        println!("ready after {:.1} s", started.elapsed().as_secs_f32());
        studio
    }

    fn with(helper: PathBuf, models: PathBuf) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (inbox, input) = channel();
        let (window, updates) = unbounded();
        let (landed, written) = channel();
        let answers = inbox.clone();
        let store = folder.path().join("store");
        let folders = Folders { store, models: models.clone(), log: Log::to(folder.path().join("steno.log")) };
        let keys = Arc::new(Keys::new(folder.path().join("keys")));
        let engine = thread::spawn(move || {
            let mac = Mac::new(
                Paths { helper, models, log: "/dev/null".into(), stenotab: None },
                0,
                Arc::default(),
                channel(),
                answers.clone(),
                window,
                Default::default(),
            );
            let world = Real {
                mac,
                inbox: answers,
                recording: None,
                written: landed,
                released: Instant::now(),
                steps: Vec::new(),
            };
            Engine::new(world, folders, keys, 16).run(&input);
        });
        Self { inbox, updates, written, engine: Some(engine), count: 0, _folder: folder }
    }

    /// Reads what came for the window.
    fn is_ready(&mut self) -> bool {
        std::iter::from_fn(|| self.updates.try_recv().ok())
            .any(|update| matches!(update, Update::State(state) if state.modes[&Mode::Talk] == Now::Ready))
    }

    /// Dictates this file, and gives the text and how long it took after the release. `halfway` happens in between.
    fn dictate(&mut self, sound: &[f32], is_live: bool, halfway: impl FnOnce()) -> (String, Duration) {
        const CHUNK: usize = SECOND / 20;
        self.inbox.send(Input::Press).unwrap();
        self.count += 1;
        let (began, mut halfway) = (Instant::now(), Some(halfway));
        for (count, samples) in sound.chunks(CHUNK).enumerate() {
            if is_live {
                let end = (count * CHUNK + samples.len()) as f32 / SECOND as f32;
                thread::sleep(Duration::from_secs_f32(end).saturating_sub(began.elapsed()));
            }
            if let Some(act) = halfway.take_if(|_| count * CHUNK > sound.len() / 2) {
                act();
            }
            let chunk = Chunk { at: (count * CHUNK) as u64, samples: samples.into() };
            self.inbox.send(Input::Sound(self.count, microphone::Event::Audio(chunk))).unwrap();
        }
        // A press that is over at once would be a tap.
        thread::sleep(Duration::from_millis(350).saturating_sub(began.elapsed()));
        self.inbox.send(Input::Release).unwrap();
        let released = Instant::now();
        let (at, text) = self.written.recv_timeout(Duration::from_secs(60)).expect("a text");
        self.is_ready();
        (text, at - released)
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        // No Call here answers that it is finished.
        let _ = self.inbox.send(Input::Quit { loses: true });
        let _ = self.engine.take().map(thread::JoinHandle::join);
    }
}

/// The files of the list in `STENO_SOUNDS`.
fn sounds() -> Vec<(String, Vec<f32>)> {
    let list = env::var("STENO_SOUNDS").expect("STENO_SOUNDS is missing");
    let read = |path: &str| {
        let mut file = hound::WavReader::open(path).unwrap();
        let spec = file.spec();
        assert_eq!((spec.sample_rate, spec.channels), (SAMPLE_RATE, 1), "{path}");
        file.samples::<i16>().map(|sample| f32::from(sample.unwrap()) / 32_768.).collect()
    };
    fs::read_to_string(list).unwrap().lines().map(|path| (path.to_owned(), read(path))).collect()
}

fn helper() -> i32 {
    let found = Command::new("pgrep").args(["-P", &process::id().to_string(), "steno-speech"]).output().unwrap();
    String::from_utf8(found.stdout).unwrap().trim().parse().expect("one helper")
}

/// What Activity Monitor shows for this process, in MB.
fn memory(process: i32) -> u64 {
    // SAFETY: the struct belongs to the version that is asked for, and macOS fills it.
    let usage = unsafe {
        let mut usage: libc::rusage_info_v4 = std::mem::zeroed();
        assert_eq!(libc::proc_pid_rusage(process, libc::RUSAGE_INFO_V4, (&raw mut usage).cast()), 0);
        usage
    };
    usage.ri_phys_footprint / 1_000_000
}

#[test]
#[ignore = "needs the models, and takes as long as the sound"]
fn real_models_turn_a_dictation_into_text() {
    let mut studio = Studio::new();
    let helper_of_now = helper();
    for (path, sound) in sounds() {
        let (text, took) = studio.dictate(&sound, true, || {});
        let seconds = sound.len() / SECOND;
        println!("{path}\t{seconds} s\t{} ms\t{text}", took.as_millis());
        assert!(!text.is_empty());
        assert_eq!(helper(), helper_of_now, "the helper stopped and started again");
        thread::sleep(Duration::from_millis(500));
    }
}

#[test]
#[ignore = "needs the models"]
fn a_real_helper_that_is_killed_costs_no_words() {
    let mut studio = Studio::new();
    let (_, sound) = &sounds()[0];
    let (whole, _) = studio.dictate(sound, true, || {});
    let kill = || {
        Command::new("kill").args(["-9", &helper().to_string()]).status().unwrap();
    };
    let (text, took) = studio.dictate(sound, true, kill);
    println!("{} ms\n{whole}\n{text}", took.as_millis());
    let count = |text: &str| text.split(' ').count();
    assert!(count(&whole).abs_diff(count(&text)) <= 2);
}

#[test]
#[ignore = "needs the models, and minutes"]
fn an_hour_of_dictating_leaves_memory_flat() {
    let mut studio = Studio::new();
    let sounds = sounds();
    let (began, mut dictated, mut count, mut seen) = (Instant::now(), 0, 0, Vec::new());
    for (_, sound) in sounds.iter().cycle() {
        if dictated / SECOND / 300 >= seen.len() {
            seen.push((memory(process::id() as i32), memory(helper())));
            let (app, helper) = seen[seen.len() - 1];
            let took = began.elapsed().as_secs();
            println!(
                "{} min in {count} pieces: app {app} MB, helper {helper} MB, after {took} s",
                dictated / SECOND / 60
            );
        }
        if dictated > 3_600 * SECOND {
            break;
        }
        studio.dictate(sound, false, || {});
        (dictated, count) = (dictated + sound.len(), count + 1);
    }
    // The helper goes up and down by 150 MB with what is said, so the two halves are compared, without the start.
    let average = |part: &[(u64, u64)]| {
        let (app, helper) = part.iter().fold((0, 0), |sum, now| (sum.0 + now.0, sum.1 + now.1));
        (app / part.len() as u64, helper / part.len() as u64)
    };
    let ((app, helper), (app_later, helper_later)) = (average(&seen[1..7]), average(&seen[7..]));
    assert!(app_later < app + 10 && helper_later < helper + 75, "{seen:?}");
}

/// From Hugging Face, through the same code as a click on the Models page: half of it, a stop, and then all of it.
#[test]
#[ignore = "downloads half a GB"]
fn a_model_comes_from_its_address() {
    let models = tempfile::tempdir().unwrap();
    // A new Steno gets these first.
    for file in [speech(), speakers()].into_iter().flat_map(Package::files) {
        std::fs::write(models.path().join(file.name()), "").unwrap();
    }
    let mut studio = Studio::with("/nowhere".into(), models.path().into());
    let package = package(Job::Tab, "Qwen3.5 0.8B Base");
    let mut until = |act: Action, is_done: &dyn Fn(&State) -> bool| {
        studio.inbox.send(Input::Action(act)).unwrap();
        let started = Instant::now();
        loop {
            assert!(started.elapsed() < Duration::from_secs(600), "it takes too long");
            thread::sleep(Duration::from_millis(20));
            let mut states = std::iter::from_fn(|| studio.updates.try_recv().ok()).filter_map(|update| match update {
                Update::State(state) => Some(state),
                _ => None,
            });
            if states.any(|state| is_done(&state)) {
                return started.elapsed().as_secs_f32();
            }
        }
    };
    let choose = || Action::UseModel(Job::Tab, package.model().into());
    until(choose(), &|state| state.downloading.get(&package).is_some_and(|done| *done > 0.5));
    until(Action::StopDownload(package), &|state| state.downloading.is_empty());
    let left = || std::fs::read_dir(models.path()).unwrap().count();
    let stopped = Instant::now();
    while left() > 3 {
        assert!(stopped.elapsed() < Duration::from_secs(5), "what the owner stopped is deleted");
    }
    let time = until(choose(), &|state| state.ready(Job::Tab) == Some(package));
    println!("{} in {time:.0} s", package.size());
    assert_eq!(package.path(models.path()).metadata().unwrap().len(), package.bytes());
    assert_eq!(left(), 4);
}
