//! Drives the Engine with a microphone, models, fields and a clock that this file plays, and with a real store.
//!
//! The words are tones, see `made_up`.
mod real;

use super::{noticing, *};
use crate::{
    made_up::{Disk, Keys, SECOND, hear, say, text},
    state::Cloud,
};
use std::{fs, path::PathBuf};
use steno_core::talk::Bar;
use steno_mac::{HoldKey, microphone::Chunk};
use tempfile::TempDir;

const GLOBE: Option<HoldKey> = Some(HoldKey::GLOBE);

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Works,
    Fails,
    /// It never answers.
    Hangs,
}

struct Fake {
    answers: VecDeque<Input>,
    microphone: Option<steno_mac::Error>,
    helper: Part,
    cleaner: Part,
    place: Option<Result<Around, Why>>,
    writes: Option<Result<(), Why>>,
    app: &'static str,
    /// Slow work never comes to its turn.
    is_slow: bool,
    /// The end of a recording takes a while to come out.
    is_late: bool,

    recording: Option<Id>,
    /// How much of this recording came out.
    recorded: u64,
    /// For each dictation: what the live words heard since they started afresh, where that was, and how many words of it
    /// were told.
    live: BTreeMap<Id, (Vec<f32>, u64, usize)>,
    terms: Vec<String>,
    /// What Talk has in memory.
    speech_model: Option<PathBuf>,
    /// What heard the last piece.
    heard_by: Option<PathBuf>,
    /// Every text that went to a field, and the one that still waits for that.
    written: Vec<String>,
    waiting: Option<(Id, String)>,
    /// Where the cursor was at each press, and which text went where.
    places: BTreeMap<Id, String>,
    landed: Vec<(String, String)>,
    prompts: Vec<String>,
    is_watching: bool,
    /// The number of every download that was asked for.
    downloads: Vec<(u64, Package)>,
    asked_for: Vec<Permission>,
    /// What the Engine of Calls was told, and began with.
    calls: Vec<calls::Input>,
    calls_settings: Option<calls::Settings>,
    /// The same for the Engine of Tab.
    tabs: Vec<tab::Input>,
    tab_settings: Option<tab::Settings>,
    agent_settings: Option<agents::Settings>,
    /// The disk doesn't take the last of this Call, and the question about that.
    unsaved: Option<CallId>,
    /// They don't answer, because they wait for the disk themselves.
    is_calls_stuck: bool,
    asks: Option<CallId>,
    /// How often it was said what the key to talk meant, and whether a dictation was recorded by then.
    known_keys: Vec<bool>,
    /// Steno would open again after a crash.
    is_guarded: bool,
    /// The numbers of what the owner wrote with StenoTab.
    stenotab: Vec<i64>,
    /// The number of each import that read it, which asks the owner.
    stenotab_reads: Vec<u64>,
    has_t3_code: bool,
    state: State,
    bars: Vec<Option<Bar>>,
    /// The key to talk, and whether Escape is Steno's.
    keys: (Option<HoldKey>, bool),
}

impl Fake {
    fn lands(&mut self, id: Id, text: String) {
        if let Some(field) = self.places.remove(&id) {
            // The cursor of a later dictation in the same place moves along.
            for (id, _) in self.places.iter().filter(|(next, other)| **next > id && **other == field) {
                let place = Ok(Around { before: text.clone(), after: String::new() });
                self.answers.push_back(Input::Place { id: *id, place });
            }
            self.landed.push((field, text.clone()));
        }
        self.written.push(text);
    }
}

impl World for Fake {
    fn front_app(&mut self) -> Option<AppRule> {
        Some(AppRule { id: self.app.into(), name: "Notes".into(), path: String::new(), set: BTreeMap::new() })
    }

    fn record(&mut self, id: Id) -> Result<(), steno_mac::Error> {
        self.microphone.take().map_or(Ok(()), Err)?;
        (self.recording, self.recorded) = (Some(id), 0);
        Ok(())
    }

    fn key_is_known(&mut self) {
        self.known_keys.push(self.recording.is_some());
    }

    fn stop_recording(&mut self) {
        let stopped = self.recording.take().map(Input::Stopped);
        self.answers.extend(stopped.filter(|_| !self.is_late));
    }

    fn load_speech(&mut self, model: &Path) {
        self.speech_model = Some(model.into());
        self.answers.push_back(Input::SpeechReady);
    }

    fn unload_speech(&mut self) {
        self.speech_model = None;
    }

    fn listen(&mut self, id: Id, _: &Path, from: u64) {
        self.live.insert(id, (Vec::new(), from, 0));
    }

    fn hear(&mut self, id: Id, samples: &[f32]) {
        let live = self.live.get_mut(&id).filter(|_| self.helper == Part::Works);
        let Some((sound, from, told)) = live else { return };
        sound.extend(samples);
        // A word is only clear once it is over.
        let words = hear(sound).into_iter().filter(|(.., end)| *end < sound.len()).collect::<Vec<_>>();
        let token = |(word, start, end): &(&str, usize, usize)| {
            let (start, end) = (*from + *start as u64, *from + *end as u64);
            Token { text: format!(" {}", word.to_uppercase()), start, end }
        };
        let new: Vec<_> = words[*told..].iter().map(token).collect();
        *told = words.len();
        if !new.is_empty() {
            self.answers.push_back(Input::Live { id, tokens: new });
        }
        if words.last().is_some_and(|(.., end)| sound.len() - end >= SECOND * 3 / 4) {
            *from += sound.len() as u64;
            (*told, *sound) = (0, Vec::new());
            self.answers.push_back(Input::LiveAfresh { id, at: *from });
        }
    }

    fn finish_live(&mut self, id: Id) {
        self.answers.extend(self.live.remove(&id).map(|_| Input::LiveEnded(id)));
    }

    fn stop_live(&mut self, id: Id) {
        self.live.remove(&id);
    }

    fn transcribe(&mut self, id: Id, piece: usize, model: &Path, terms: Vec<String>, samples: &[f32]) {
        (self.terms, self.heard_by) = (terms, Some(model.into()));
        let text = match self.helper {
            Part::Works => Some(text(&hear(samples))),
            Part::Fails => None,
            Part::Hangs => return,
        };
        self.answers.push_back(Input::Heard { id, piece, text });
    }

    fn speech(&mut self, _: steno_speech::Event) -> Vec<Input> {
        unreachable!("the fake helper answers in the Engine's own words")
    }

    fn language(&mut self, _: &str) -> Option<String> {
        Some("English".into())
    }

    fn clean(&mut self, ask: u64, prompt: String) {
        let (_, piece) = prompt.rsplit_once('\n').expect("the piece is the last line");
        let answer = match self.cleaner {
            Part::Works => Ok(piece.replace("uh ", "")),
            Part::Fails => Err(steno_mac::Error::ModelFailed),
            Part::Hangs => return,
        };
        self.answers.push_back(Input::Cleaned { ask, answer });
        self.prompts.push(prompt);
    }

    fn stop_cleaning(&mut self, _: u64) {}

    fn wake_cleaner(&mut self) {}

    fn find_place(&mut self, id: Id) {
        self.places.insert(id, self.app.into());
        self.answers.extend(self.place.clone().map(|place| Input::Place { id, place }));
    }

    fn write(&mut self, id: Id, text: String) {
        match self.writes {
            Some(result) => {
                self.lands(id, text);
                self.answers.push_back(Input::Written { id, result });
            }
            // The key of the shortcut is still down.
            None => self.waiting = Some((id, text)),
        }
    }

    fn stop_writing(&mut self, id: Id) -> bool {
        self.waiting.take_if(|(waiting, _)| *waiting == id).is_some()
    }

    fn watch_field(&mut self, _: Id) {
        self.is_watching = true;
    }

    fn stop_watching(&mut self) {
        self.is_watching = false;
    }

    fn download(&mut self, number: u64, package: Package, _: PathBuf) {
        self.downloads.push((number, package));
    }

    fn stop_download(&mut self) {}

    fn start_calls(&mut self, _: Store, settings: calls::Settings) {
        self.calls_settings = Some(settings);
    }

    fn tell_calls(&mut self, input: calls::Input) {
        if let calls::Input::Quit { loses } = input
            && !self.is_calls_stuck
        {
            self.answers.push_back(match self.unsaved.filter(|_| !loses) {
                Some(call) => Input::CallUnsaved(call),
                None => Input::CallsLeft,
            });
        }
        self.calls.push(input);
    }

    fn start_tabs(&mut self, _: Store, settings: tab::Settings) {
        self.tab_settings = Some(settings);
    }

    fn tell_tabs(&mut self, input: tab::Input) {
        if let tab::Input::Settings(settings) = &input {
            self.tab_settings = Some((**settings).clone());
        }
        self.tabs.push(input);
    }

    fn look_for_stenotab(&mut self, _: SystemTime, after: i64) {
        let count = self.stenotab.iter().filter(|number| **number > after).count();
        self.answers.push_back(Input::OldWritingFound(count));
    }

    fn read_stenotab(&mut self, import: u64, _: SystemTime) {
        self.stenotab_reads.push(import);
    }

    fn start_agents(&mut self, _: Store, settings: agents::Settings) {
        self.agent_settings = Some(settings);
    }

    fn tell_agents(&mut self, settings: agents::Settings) {
        self.agent_settings = Some(settings);
    }

    fn guard(&mut self, is_on: bool) {
        self.is_guarded = is_on;
    }

    fn has_t3_code(&self) -> bool {
        self.has_t3_code
    }

    fn countries(&self) -> Vec<String> {
        Vec::new()
    }

    fn ask_for(&mut self, permission: Permission) {
        self.asked_for.push(permission);
    }

    fn launch_at_login(&mut self, _: bool) {}

    fn later(&mut self, chore: Chore) {
        if !self.is_slow {
            self.answers.extend(chore());
        }
    }

    fn show(&mut self, update: Update) {
        match update {
            Update::State(state) => self.state = *state,
            Update::Bar(bar, _) => self.bars.push(bar),
            Update::Level(level) => assert!((0. ..=1.).contains(&level)),
            Update::TalkKey(key) => self.keys.0 = key,
            Update::Escape(is_on) => self.keys.1 = is_on,
            Update::Unsaved(call) => self.asks = Some(call),
            Update::Call(..) | Update::NoCall(_) | Update::Left => {}
        }
    }
}

/// Somebody at a Mac, who talks and presses keys.
struct Desk {
    engine: Option<Engine<Fake>>,
    now: Duration,
    folder: TempDir,
    store: PathBuf,
    keys: Arc<Keys>,
    /// The app dies after hearing this many more things.
    dies_after: Option<usize>,
    /// The numbers of what the owner wrote with StenoTab.
    stenotab: Vec<i64>,
}

fn package(job: Job, model: &str) -> Package {
    Package::of(job, model, 16).expect("it is in the table")
}

fn speech() -> Package {
    package(Job::TalkSpeech, "Nemotron Labs Unified 0.6B")
}

fn speakers() -> Package {
    package(Job::CallVoices, "Nemotron 3 Diarization")
}

fn notes() -> Package {
    package(Job::CallNotes, "Ministral 3 3B 2512")
}

fn tab_model() -> Package {
    package(Job::Tab, "Qwen3 1.7B Base")
}

impl Desk {
    fn empty() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let keys = Arc::new(Keys::new(folder.path().join("keys")));
        let store = folder.path().join("store");
        Self { engine: None, now: Duration::from_secs(1), folder, store, keys, dies_after: None, stenotab: Vec::new() }
    }

    /// Both models are there, and Steno runs.
    fn new() -> Self {
        let mut desk = Self::empty();
        desk.get_models();
        desk.start();
        desk
    }

    fn get_models(&self) {
        [speech(), speakers()].into_iter().for_each(|package| self.get(package));
    }

    fn get(&self, package: Package) {
        let models = self.folder.path().join("models");
        fs::create_dir_all(&models).unwrap();
        package.files().for_each(|file| fs::write(models.join(file.name()), []).unwrap());
    }

    fn start(&mut self) {
        let world = Fake {
            answers: VecDeque::new(),
            microphone: None,
            helper: Part::Works,
            cleaner: Part::Works,
            place: Some(Ok(Around::default())),
            writes: Some(Ok(())),
            app: "com.apple.Notes",
            is_slow: false,
            is_late: false,
            recording: None,
            recorded: 0,
            live: BTreeMap::new(),
            terms: Vec::new(),
            speech_model: None,
            heard_by: None,
            written: Vec::new(),
            waiting: None,
            places: BTreeMap::new(),
            landed: Vec::new(),
            prompts: Vec::new(),
            is_watching: false,
            downloads: Vec::new(),
            asked_for: Vec::new(),
            calls: Vec::new(),
            calls_settings: None,
            tabs: Vec::new(),
            tab_settings: None,
            agent_settings: None,
            unsaved: None,
            is_calls_stuck: false,
            asks: None,
            known_keys: Vec::new(),
            is_guarded: false,
            stenotab: self.stenotab.clone(),
            stenotab_reads: Vec::new(),
            has_t3_code: false,
            state: State::default(),
            bars: Vec::new(),
            keys: (None, false),
        };
        let folders = Folders {
            store: self.store.clone(),
            models: self.folder.path().join("models"),
            log: Log::to(self.folder.path().join("steno.log")),
        };
        let mut engine = Engine::new(world, folders, self.keys.clone(), 16);
        engine.start(self.now);
        self.engine = Some(engine);
        self.answer();
    }

    /// The app dies here, without any goodbye, and starts again.
    fn restart(&mut self) {
        (self.engine, self.dies_after) = (None, None);
        self.start();
    }

    fn world(&self) -> &Fake {
        &self.engine.as_ref().expect("the app runs").world
    }

    /// To change how a part behaves.
    fn play(&mut self) -> &mut Fake {
        &mut self.engine.as_mut().expect("the app runs").world
    }

    fn state(&self) -> &State {
        &self.world().state
    }

    fn bar(&self) -> Option<&Bar> {
        self.world().bars.last().and_then(Option::as_ref)
    }

    fn send(&mut self, input: Input) {
        if let Some(engine) = &mut self.engine {
            engine.world.answers.push_back(input);
            self.answer();
        }
    }

    /// Hears everything that the parts have to say.
    fn answer(&mut self) {
        while let Some(engine) = &mut self.engine
            && let Some(input) = engine.world.answers.pop_front()
        {
            engine.hear(input, self.now);
            if let Some(left) = &mut self.dies_after {
                *left -= 1;
                if *left == 0 {
                    self.engine = None;
                }
            }
        }
    }

    fn wait(&mut self, milliseconds: u64) {
        let until = self.now + Duration::from_millis(milliseconds);
        while let Some(wake_at) = self.engine.as_ref().and_then(Engine::wake_at).filter(|wake_at| *wake_at <= until) {
            assert!(wake_at > self.now, "it asks for a moment that has passed");
            self.now = wake_at;
            self.send(Input::Tick);
        }
        self.now = until;
    }

    fn press(&mut self) {
        self.send(Input::Press);
    }

    fn release(&mut self) {
        self.send(Input::Release);
    }

    fn talk(&mut self, text: &str) {
        for samples in say(text).chunks(SECOND / 10) {
            self.wait(100);
            let Some(engine) = &mut self.engine else { return };
            if let Some(recording) = engine.world.recording {
                let at = engine.world.recorded;
                engine.world.recorded += samples.len() as u64;
                self.send(Input::Sound(recording, microphone::Event::Audio(Chunk { at, samples: samples.into() })));
            }
        }
    }

    /// The key is up, so the text that waited for that is tried now.
    fn comes_up(&mut self, result: Result<(), Why>) {
        let Some((id, text)) = self.play().waiting.take() else { return };
        self.send(Input::Writing { id });
        if result.is_ok() {
            self.play().lands(id, text);
        }
        self.send(Input::Written { id, result });
    }

    fn dictate(&mut self, text: &str) {
        self.press();
        self.talk(text);
        self.release();
    }

    /// The last download gets this far.
    fn downloads(&mut self, progress: Progress) {
        let (number, package) = *self.world().downloads.last().expect("a download");
        self.send(Input::Download { number, package, progress });
    }

    fn act(&mut self, action: Action) {
        self.send(Input::Action(action));
    }

    /// The texts on Home, newest first, and whether each of them reached its field.
    fn home(&self) -> Vec<(&str, bool)> {
        let entry = |entry: &'_ Entry| matches!(entry.kind, Kind::Dictated { inserted: true, .. });
        let history = self.state().history.iter();
        history.map(|it| (it.cleaned.as_deref().unwrap_or(&it.raw), entry(it))).collect()
    }

    /// What the store holds, seen by somebody else.
    fn stored(&self) -> Vec<Dictation> {
        Store::open(&self.store, &*self.keys).unwrap().dictations(MOST).unwrap()
    }
}

#[test]
fn holding_the_key_writes_the_cleaned_text() {
    let mut desk = Desk::new();
    desk.act(Action::AddWord("Textile".into()));
    desk.act(Action::SavePair(Pairs::Corrections, None, "text aisle".into(), "Textile".into()));
    desk.act(Action::SavePair(Pairs::Replacements, None, "my address".into(), "Voorbeeldstraat 12".into()));
    desk.press();
    desk.talk("uh we meet ... on friday with the text aisle team");
    assert!(desk.world().keys == (GLOBE, true) && desk.world().written.is_empty());
    let Some(Bar::Listening { said, .. }) = desk.bar() else { panic!("{:?}", desk.bar()) };
    assert_eq!(said.settled, "we meet", "it is cleaned while the owner still talks");
    assert!(said.loose.starts_with("ON FRIDAY"), "{said:?}");
    desk.talk("at my address");
    desk.release();

    let whole = "we meet on friday with the Textile team at Voorbeeldstraat 12";
    assert_eq!(desk.world().written, [whole]);
    assert_eq!((desk.bar(), desk.world().keys), (Some(&Bar::Done(whole.into())), (GLOBE, false)));
    assert_eq!(desk.world().terms, ["Textile", "Textile"]);
    assert_eq!(desk.home(), [(whole, true)]);
    let stored = desk.stored();
    assert_eq!(stored[0].raw, "uh we meet on friday with the text aisle team at my address");
    assert_eq!((&stored[0].cleaned[..], stored[0].is_inserted), (whole, true));
    assert_eq!(stored[0].app, "com.apple.Notes");
    desk.wait(2_000);
    assert_eq!(desk.bar(), None);
    // Its sound can be heard again later.
    let store = Store::open(&desk.store, &*desk.keys).unwrap();
    let mut sound = store.listen(Audio::Dictation(stored[0].id)).unwrap().expect("its sound");
    let samples: Vec<f32> = sound.pieces_from(0).flat_map(|piece| piece.unwrap().samples).collect();
    assert_eq!(text(&hear(&samples)), stored[0].raw);
}

#[test]
fn twice_goes_on_until_the_next_press_and_once_does_nothing() {
    let mut desk = Desk::new();
    let tap = |desk: &mut Desk| {
        desk.press();
        desk.wait(100);
        desk.release();
    };
    tap(&mut desk);
    desk.wait(1_000);
    assert_eq!((desk.world().written.len(), desk.stored().len()), (0, 0));
    assert!(desk.world().bars.is_empty(), "the bar flashed");

    tap(&mut desk);
    desk.wait(100);
    tap(&mut desk);
    desk.talk("we meet on friday");
    assert!(desk.world().written.is_empty());
    desk.press();
    desk.release();
    assert_eq!(desk.world().written, ["we meet on friday"]);
}

#[test]
fn escape_leaves_nothing_behind() {
    let mut desk = Desk::new();
    desk.press();
    desk.talk("we meet ... on friday");
    desk.send(Input::Escape);
    desk.release();
    desk.wait(5_000);
    assert_eq!((desk.world().written.len(), desk.stored().len(), desk.home().len()), (0, 0, 0));
    assert_eq!((desk.bar(), desk.world().keys, desk.world().recording), (None, (GLOBE, false), None));
}

#[test]
fn a_press_for_another_key_leaves_nothing_behind() {
    let mut desk = Desk::new();
    desk.press();
    desk.talk("we");
    desk.send(Input::Combined);
    desk.wait(5_000);
    assert_eq!((desk.world().written.len(), desk.stored().len(), desk.home().len()), (0, 0, 0));
    assert_eq!((desk.bar(), desk.world().keys, desk.world().recording), (None, (GLOBE, false), None));
}

#[test]
fn another_key_to_talk_works_at_once_and_after_a_restart() {
    for key in ["right-meta", "F13", "alt+Space", "fn+KeyE", "mouse-3"] {
        let key: HoldKey = key.parse().unwrap();
        let mut desk = Desk::new();
        desk.press();
        desk.talk("we meet on friday");
        desk.act(Action::SetTalkKey(key));
        assert_eq!(desk.world().keys, (Some(key), true), "Escape still throws this one away");
        desk.release();
        assert_eq!(desk.world().written, ["we meet on friday"]);
        desk.restart();
        assert_eq!(desk.world().keys, (Some(key), false));
        desk.dictate("at ten");
        assert_eq!(desk.world().written.last().map(|text| text.trim()), Some("at ten"));
    }
}

#[test]
fn a_press_during_the_finish_starts_the_next_one() {
    let mut desk = Desk::new();
    desk.play().cleaner = Part::Hangs;
    desk.dictate("we meet on friday");
    desk.wait(200);
    assert!(matches!(desk.bar(), Some(Bar::Finishing(_))));
    desk.play().cleaner = Part::Works;
    desk.dictate("at ten");
    assert!(desk.world().written.is_empty(), "the first one goes first");
    desk.wait(3_000);
    assert_eq!(desk.world().written, ["we meet on friday", " at ten"], "it follows on the first");
    assert_eq!(desk.home(), [("at ten", true), ("we meet on friday", true)]);
}

#[test]
fn a_press_while_the_text_is_written_starts_the_next_one() {
    let mut desk = Desk::new();
    desk.play().writes = None;
    desk.dictate("we meet on friday");
    desk.press();
    desk.talk("at ten");
    desk.comes_up(Ok(()));
    desk.play().writes = Some(Ok(()));
    desk.release();
    assert_eq!(desk.world().written, ["we meet on friday", " at ten"]);
    assert_eq!(desk.home(), [("at ten", true), ("we meet on friday", true)]);
}

#[test]
fn a_text_that_cant_land_stays_and_is_never_written_twice() {
    for (place, writes, why) in [
        (Err(Why::NoField), Ok(()), Why::NoField),
        (Err(Why::Password), Ok(()), Why::Password),
        (Ok(Around::default()), Err(Why::Moved), Why::Moved),
        (Ok(Around::default()), Err(Why::Refused), Why::Refused),
        (Ok(Around::default()), Err(Why::Unsure), Why::Unsure),
    ] {
        let tries = usize::from(place.is_ok());
        let mut desk = Desk::new();
        (desk.play().place, desk.play().writes) = (Some(place), Some(writes));
        desk.dictate("we meet on friday");
        let text = "we meet on friday";
        assert_eq!(desk.bar(), Some(&Bar::NotWritten { why, text: text.into() }));
        desk.wait(60_000);
        assert_eq!((desk.world().written.len(), desk.bar()), (tries, None));
        desk.restart();
        assert_eq!((desk.world().written.len(), desk.home()), (0, vec![(text, false)]));
    }
}

#[test]
fn a_model_that_is_missing_or_slow_doesnt_hold_the_text_back() {
    for cleaner in [Part::Fails, Part::Hangs] {
        let mut desk = Desk::new();
        desk.act(Action::SavePair(Pairs::Corrections, None, "text aisle".into(), "Textile".into()));
        desk.play().cleaner = cleaner;
        desk.dictate("uh the text aisle team");
        desk.wait(2_600);
        assert_eq!(desk.world().written, ["uh the Textile team"]);
    }
    let mut desk = Desk::new();
    desk.act(Action::Set(Switch::CleanUp, false));
    desk.dictate("uh we meet");
    assert_eq!((desk.world().prompts.len(), &desk.world().written[..]), (0, &["uh we meet".to_owned()][..]));
}

#[test]
fn a_helper_that_dies_halfway_costs_no_words() {
    let mut desk = Desk::new();
    desk.press();
    desk.talk("we meet ... on friday");
    desk.play().helper = Part::Fails;
    desk.release();
    // The bar had the last words already.
    assert_eq!(desk.world().written, ["we meet ON FRIDAY"]);

    // Nothing at all was heard, but the sound is there, so the next start makes the text.
    desk.dictate("at ten");
    assert_eq!(desk.bar(), Some(&Bar::Notice(Notice::NoText)));
    assert_eq!(desk.home().len(), 1);
    desk.restart();
    assert_eq!(desk.home(), [("at ten", false), ("we meet ON FRIDAY", true)]);
    assert!(desk.world().written.is_empty());
}

#[test]
fn whenever_the_app_dies_the_words_are_kept_once() {
    let said = "uh we meet ... on friday at ten with the team";
    let whole = "we meet on friday at ten with the team";
    let mut is_done = false;
    for step in 1.. {
        let mut desk = Desk::new();
        desk.dies_after = Some(step);
        desk.dictate(said);
        desk.wait(100);
        let died = desk.engine.is_none();
        desk.restart();
        assert!(desk.world().written.is_empty(), "written after a crash at {step}");
        let home = desk.home();
        // The last second may not be on the disk yet, and the key may not even have come up.
        let kept = home.first().map_or("", |(text, _)| text);
        assert!(home.len() <= 1 && whole.starts_with(kept), "{home:?} after a crash at {step}");
        // Sound without a word in it stays, because it is the only copy.
        let with_text = desk.stored().iter().filter(|dictation| !dictation.raw.is_empty()).count();
        assert_eq!(home.len(), with_text, "after a crash at {step}");
        is_done |= kept == whole;
        assert!(
            kept == whole || !is_done,
            "{kept} after a crash at {step}, which was later than one that lost nothing"
        );
        if !died {
            return assert!(step > 50 && is_done);
        }
    }
}

#[test]
fn a_crash_while_an_older_text_is_made_loses_nothing() {
    for step in 1..12 {
        let mut desk = Desk::new();
        desk.press();
        desk.talk("we meet ... on friday ... at ten");
        desk.talk("... ...");
        desk.engine = None;
        desk.dies_after = Some(step);
        desk.start();
        desk.restart();
        assert_eq!(desk.home(), [("we meet on friday at ten", false)], "after a crash at {step}");
    }
}

#[test]
fn a_dictation_goes_before_older_sound() {
    let mut desk = Desk::new();
    desk.press();
    desk.talk("we meet ... on friday ... ...");
    desk.engine = None;
    desk.start();
    // Until now it all went at once. Here the helper is still busy with the older sound.
    desk.engine = None;
    let store = Store::open(&desk.store, &*desk.keys).unwrap();
    let old = store.dictations(1).unwrap()[0].id;
    store.save_dictation(old, "", "").unwrap();
    drop(store);
    desk.start();
    assert_eq!(desk.home(), [("we meet on friday", false)]);
    desk.dictate("at ten");
    assert_eq!(desk.world().written, ["at ten"]);
    assert_eq!(desk.home().len(), 2);
}

#[test]
fn without_the_key_talk_works_and_the_text_is_kept_later() {
    let mut desk = Desk::new();
    desk.dictate("we meet");
    desk.engine = None;
    desk.keys.lock(true);
    desk.start();
    assert_eq!((desk.state().trouble, desk.home().len()), (Some(Trouble::KeyLocked), 0));
    desk.dictate("on friday");
    assert_eq!(desk.world().written, ["on friday"]);
    assert_eq!(desk.bar(), Some(&Bar::Notice(Notice::NothingKept)));
    assert_eq!(desk.home(), [("on friday", true)]);

    desk.keys.lock(false);
    desk.act(Action::TryAgain);
    assert_eq!(desk.state().trouble, None);
    assert_eq!(desk.home(), [("on friday", true), ("we meet", true)]);
    assert_eq!(desk.stored().len(), 2);
}

#[test]
fn a_full_disk_costs_no_text() {
    let disk = Disk::new();
    let mut desk = Desk::empty();
    desk.store = disk.path().join("store");
    desk.get_models();
    desk.start();
    desk.press();
    desk.talk("we meet");
    disk.fill();
    desk.talk("on friday ... at ten ... with the textile team ... and then we have lunch");
    desk.release();
    let whole = "we meet on friday at ten with the textile team and then we have lunch";
    assert_eq!(desk.world().written, [whole]);
    assert_eq!(desk.bar(), Some(&Bar::Notice(Notice::DiskFull)));
    assert_eq!(desk.home(), [(whole, true)]);

    // With room again, everything is as before.
    disk.make_room();
    desk.wait(61_000);
    desk.dictate("on friday");
    assert_eq!((desk.bar(), desk.home()[0]), (Some(&Bar::Done("on friday".into())), ("on friday", true)));
    desk.restart();
    assert_eq!(desk.home(), [("on friday", true), (whole, true)]);
}

#[test]
fn a_full_disk_costs_no_sound() {
    let whole = "we meet on friday at ten with the textile team and then we have lunch";
    for helper in [Part::Fails, Part::Works] {
        let disk = Disk::new();
        let mut desk = Desk::empty();
        desk.store = disk.path().join("store");
        desk.get_models();
        desk.start();
        desk.play().helper = helper;
        desk.press();
        desk.talk("we meet");
        disk.fill();
        desk.talk("on friday ... at ten ... with the textile team ... and then we have lunch");
        desk.release();
        desk.play().helper = Part::Works;
        // Nobody listens to half of it while the disk is still full.
        desk.wait(61_000);
        let texts = |desk: &Desk| desk.home().iter().map(|(text, _)| text.to_string()).collect::<Vec<_>>();
        assert_eq!(texts(&desk).len(), usize::from(helper == Part::Works));
        disk.make_room();
        desk.wait(61_000);
        assert_eq!(texts(&desk), [whole]);
        let store = Store::open(&desk.store, &*desk.keys).unwrap();
        let sound = store.listen(Audio::Dictation(store.dictations(1).unwrap()[0].id)).unwrap().unwrap();
        assert_eq!(sound.end(), desk.world().recorded, "the end of the sound is lost");
    }
}

#[test]
fn without_a_microphone_the_bar_says_so_and_nothing_stays() {
    for (error, notice) in [
        (steno_mac::Error::NoMicrophonePermission, Notice::NoMicrophonePermission),
        (steno_mac::Error::Os { doing: "record", code: 1 }, Notice::NoMicrophone),
    ] {
        let mut desk = Desk::new();
        desk.play().microphone = Some(error);
        desk.press();
        desk.wait(500);
        desk.release();
        assert_eq!(desk.bar(), Some(&Bar::Notice(notice)));
        assert_eq!((desk.world().keys, desk.stored().len()), ((GLOBE, false), 0));
        assert!(desk.world().live.is_empty(), "live words still wait for sound");
        desk.wait(10_000);
        desk.dictate("we meet");
        assert_eq!(desk.world().written, ["we meet"]);
    }
}

#[test]
fn the_same_change_twice_makes_the_bar_ask() {
    let mut desk = Desk::new();
    let change = |desk: &mut Desk| {
        desk.dictate("we meet the textile team");
        desk.wait(2_000);
        assert!(desk.world().is_watching);
        let id = desk.engine.as_ref().unwrap().last_id;
        desk.send(Input::Field { id: id - 1, text: Some("we meet the Astra team".into()) });
        desk.send(Input::Field { id, text: Some("we meet the Textile team".into()) });
        desk.wait(4_000);
    };
    change(&mut desk);
    assert_eq!(desk.bar(), None);
    desk.restart();
    change(&mut desk);
    assert_eq!(desk.bar(), Some(&Bar::Ask { from: "textile".into(), to: "Textile".into() }));
    desk.act(Action::Correct(true));
    assert_eq!(desk.bar(), None);
    desk.restart();
    desk.dictate("with the textile team");
    assert_eq!(desk.world().written, ["with the Textile team"]);

    // Who says no isn't asked again.
    let mut desk = Desk::new();
    change(&mut desk);
    change(&mut desk);
    desk.act(Action::Correct(false));
    change(&mut desk);
    assert_eq!(desk.bar(), None);
    let store = Store::open(&desk.store, &*desk.keys).unwrap();
    assert!(!noticing::count(&store, &Pair { from: "textile".into(), to: "Textile".into() }).unwrap());
}

#[test]
fn a_new_installation_gets_its_model_and_then_talk_works() {
    let mut desk = Desk::empty();
    desk.get(speakers());
    desk.start();
    assert_eq!((desk.world().downloads.len(), desk.state().modes[&Mode::Talk]), (1, Now::NoModel));
    assert!(desk.state().needs_setup());
    for state in [desk.state(), &new_installation(16)] {
        assert_eq!(state.chosen[&Job::TalkSpeech], speech().model());
    }
    desk.press();
    assert_eq!(desk.bar(), Some(&Bar::Notice(Notice::ModelNotThere)));
    let half = speech().bytes() / 2;
    desk.downloads(Progress::Bytes(half));
    assert!((desk.state().downloading[&speech()] - 0.5).abs() < 0.01);

    // Who stops it isn't told that it failed, and can go on later.
    let (first, _) = desk.world().downloads[0];
    let from_first = |progress| Input::Download { number: first, package: speech(), progress };
    desk.act(Action::StopDownload(speech()));
    assert!(desk.state().downloading.is_empty() && desk.state().download_failed.is_empty());
    desk.act(Action::Download(speech()));
    // The one that was stopped only ends now, and that says nothing about the new one.
    desk.send(from_first(Progress::Bytes(half)));
    desk.send(from_first(Progress::Failed(NotThere::BrokeOff, "the download was stopped".into())));
    assert_eq!(desk.state().downloading[&speech()], 0.);
    assert!(desk.state().download_failed.is_empty());
    desk.downloads(Progress::Failed(NotThere::BrokeOff, "no network".into()));
    assert!(desk.state().download_failed.contains_key(&speech()));
    desk.act(Action::Download(speech()));
    assert_eq!(desk.world().downloads.len(), 3);

    desk.get_models();
    desk.downloads(Progress::Done);
    assert_eq!(desk.state().modes[&Mode::Talk], Now::Ready);
    // Steno may not control other apps yet, and still the text can be copied.
    desk.play().place = Some(Err(Why::NoPermission));
    desk.dictate("we meet");
    assert_eq!(desk.bar(), Some(&Bar::NotWritten { why: Why::NoPermission, text: "we meet".into() }));
    desk.act(Action::Allow(Permission::Apps));
    assert_eq!(desk.world().asked_for, [Permission::Apps]);
}

#[test]
fn the_model_leaves_memory_when_nobody_talks() {
    let mut desk = Desk::new();
    assert!(desk.world().speech_model.is_some());
    desk.wait(6 * 60_000);
    assert!(desk.world().speech_model.is_none());
    desk.dictate("we meet");
    assert!(desk.world().speech_model.is_some() && desk.world().written == ["we meet"]);
    desk.act(Action::Set(Switch::Mode(Mode::Talk), false));
    assert_eq!((desk.world().speech_model.is_some(), desk.world().keys), (false, (None, false)));
}

#[test]
fn undo_brings_a_deleted_text_back_until_steno_quits() {
    let mut desk = Desk::new();
    desk.dictate("we meet");
    desk.wait(5_000);
    desk.dictate("on friday");
    let first = desk.state().history[1].id;
    desk.act(Action::DeleteEntry(first));
    assert_eq!((desk.home().len(), desk.stored().len()), (1, 1));
    desk.act(Action::Undo);
    assert_eq!((desk.home().len(), desk.stored().len()), (2, 2));
    desk.act(Action::DeleteEntry(first));
    desk.engine.take().unwrap().quit();
    desk.start();
    assert_eq!((desk.home(), desk.stored().len()), (vec![("on friday", true)], 1));
    desk.act(Action::DeleteEverything);
    assert_eq!((desk.home().len(), desk.stored().len()), (0, 0));
}

#[test]
fn an_export_says_how_it_went() {
    let mut desk = Desk::new();
    desk.dictate("we meet");
    let (good, bad) = (desk.folder.path().join("all.steno"), desk.folder.path().join("nowhere/all.steno"));
    desk.act(Action::Export(bad, "secret".into()));
    assert_eq!(desk.state().export, Some(Export::Failed));
    assert_eq!(desk.state().trouble, None);
    desk.act(Action::Export(good.clone(), "secret".into()));
    assert_eq!(desk.state().export, Some(Export::Done(0)));
    Store::import(&good, "secret", &desk.folder.path().join("copy"), &*desk.keys).unwrap();
}

#[test]
fn the_log_never_holds_what_was_said_or_where() {
    let mut desk = Desk::new();
    (desk.play().helper, desk.play().writes) = (Part::Fails, Some(Err(Why::Refused)));
    desk.dictate("we meet the textile team");
    desk.play().helper = Part::Works;
    desk.play().cleaner = Part::Fails;
    desk.dictate("on friday");
    let log = fs::read_to_string(desk.folder.path().join("steno.log")).unwrap();
    assert!(log.lines().count() >= 3, "{log}");
    for private in ["textile", "friday", "Notes", "TEXTILE"] {
        assert!(!log.contains(private), "{log}");
    }
}

#[test]
fn a_discarded_dictation_never_comes_back() {
    // The slow part of deleting happens later, and here the app dies before that.
    let mut desk = Desk::new();
    desk.play().is_slow = true;
    desk.press();
    desk.talk("we meet on friday");
    desk.send(Input::Escape);
    assert_eq!(desk.bar(), None);
    desk.restart();
    assert_eq!((desk.home().len(), desk.stored().len()), (0, 0));

    // The same for a text on Home.
    desk.dictate("we meet");
    desk.play().is_slow = true;
    let id = desk.state().history[0].id;
    desk.act(Action::DeleteEntry(id));
    desk.act(Action::Forget);
    desk.restart();
    assert_eq!(desk.home().len(), 0);
}

#[test]
fn the_dictation_after_a_failed_one_is_kept() {
    let mut desk = Desk::new();
    desk.play().helper = Part::Fails;
    desk.dictate("at ten");
    assert_eq!(desk.bar(), Some(&Bar::Notice(Notice::NoText)));
    desk.play().helper = Part::Works;
    desk.dictate("we meet");
    assert_eq!(desk.world().written, ["we meet"]);
    assert!(desk.stored().iter().any(|dictation| dictation.raw == "we meet"));
    desk.restart();
    assert_eq!(desk.home(), [("we meet", true), ("at ten", false)]);
}

#[test]
fn delete_all_takes_the_texts_that_found_no_place_too() {
    let mut desk = Desk::new();
    desk.play().place = Some(Err(Why::NoField));
    desk.dictate("we meet");
    desk.act(Action::DeleteEverything);
    assert_eq!((desk.home().len(), desk.stored().len()), (0, 0));
    desk.restart();
    assert_eq!(desk.home().len(), 0);

    // Only what is being said right now goes on.
    desk.dictate("we meet");
    desk.press();
    desk.talk("on friday");
    desk.act(Action::DeleteEverything);
    desk.release();
    assert_eq!(desk.home(), [("on friday", true)]);
    assert_eq!(desk.stored().len(), 1);
}

#[test]
fn sound_of_a_cancelled_dictation_goes_nowhere() {
    let mut desk = Desk::new();
    desk.press();
    desk.talk("the address");
    let old = desk.world().recording.expect("it records");
    // The microphone still has something when Escape comes, and gives it after the next press.
    let late = |at: u64, text: &str| Input::Sound(old, microphone::Event::Audio(Chunk { at, samples: say(text) }));
    desk.send(Input::Escape);
    desk.press();
    desk.send(late(12_800, "again"));
    desk.talk("we meet");
    desk.send(late(19_200, "again"));
    desk.release();
    assert_eq!(desk.world().written, ["we meet"]);
    assert_eq!(desk.stored()[0].raw, "we meet");
}

#[test]
fn the_last_words_before_a_second_press_stay_in_the_first_text() {
    let mut desk = Desk::new();
    desk.play().is_late = true;
    desk.press();
    desk.talk("we meet");
    let old = desk.world().recording.expect("it records");
    desk.release();
    desk.press();
    desk.talk("on friday");
    desk.send(Input::Sound(old, microphone::Event::Audio(Chunk { at: 12_800, samples: say("again") })));
    desk.send(Input::Stopped(old));
    desk.play().is_late = false;
    desk.release();
    assert_eq!(desk.world().written, ["we meet again", " on friday"]);
}

#[test]
fn a_text_that_the_next_key_stopped_stays_and_never_joins_another() {
    for app in ["com.apple.Notes", "chat"] {
        let mut desk = Desk::new();
        desk.play().writes = None;
        desk.dictate("we meet");
        desk.play().app = app;
        desk.press();
        desk.talk("at ten");
        desk.comes_up(Err(Why::KeysHeld));
        desk.play().writes = Some(Ok(()));
        desk.release();
        assert_eq!(desk.world().written, ["at ten"]);
        assert_eq!(desk.home(), [("at ten", true), ("we meet", false)]);
        assert_eq!(desk.bar(), Some(&Bar::NotWritten { why: Why::KeysHeld, text: "we meet".into() }));
    }
}

#[test]
fn escape_right_before_the_text_goes_out_leaves_nothing() {
    let mut desk = Desk::new();
    desk.play().writes = None;
    desk.dictate("we meet");
    assert_eq!((desk.home().len(), desk.world().keys), (1, (GLOBE, true)));
    desk.play().is_slow = true;
    desk.send(Input::Escape);
    assert_eq!((desk.home().len(), desk.bar(), desk.world().keys), (0, None, (GLOBE, false)));
    assert!(desk.world().waiting.is_none(), "it can still be written");
    desk.restart();
    assert_eq!((desk.home().len(), desk.stored().len()), (0, 0));
}

/// Somebody who presses keys at any moment, in two apps. What they say in each app has its own words. The app dies now and
/// then. `Err` tells what went wrong.
fn quick_presses(seed: u64) -> Result<(), String> {
    const MAIL: [&str; 4] = ["we", "meet", "friday", "team"];
    const CHAT: [&str; 4] = ["lunch", "textile", "my", "address"];
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = |most: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 33) as usize % most
    };
    let mut desk = Desk::new();
    desk.play().app = "mail";
    let (mut is_mail, mut is_down) = (true, false);
    let mut steps = Vec::new();
    // What was thrown away with nothing else on its way, so nobody can doubt which one it was.
    let mut discarded: Vec<String> = Vec::new();
    for _ in 0..40 {
        let step = next(12);
        steps.push(step);
        match step {
            0..=2 => {
                (if is_down { Desk::release } else { Desk::press })(&mut desk);
                is_down = !is_down;
            }
            3..=5 => {
                // The words belong to the app where the key went down.
                let words = if is_mail { MAIL } else { CHAT };
                desk.talk(&format!("{} {}", words[next(4)], words[next(4)]));
            }
            // The cursor only goes elsewhere between two dictations or while a text is on its way.
            6 | 7 if !is_down && desk.engine.as_ref().is_some_and(|engine| engine.talk.starts_new()) => {
                is_mail = !is_mail;
                desk.play().app = if is_mail { "mail" } else { "chat" };
            }
            8 => {
                let is_alone = desk.engine.as_ref().is_some_and(|engine| engine.talk.ids().count() == 1);
                let before = desk.stored();
                desk.send(Input::Escape);
                if is_alone && desk.world().waiting.is_none() {
                    let after = desk.stored();
                    let gone = before.iter().filter(|old| !after.iter().any(|new| new.id == old.id));
                    discarded.extend(gone.map(|gone| format!("{:?}", gone.id)));
                }
            }
            9 => {
                desk.play().writes = if next(2) == 0 { None } else { Some(Ok(())) };
                let results = [Ok(()), Err(Why::KeysHeld), Err(Why::KeysHeld), Err(Why::Moved)];
                desk.comes_up(results[next(4)]);
            }
            10 => desk.play().cleaner = [Part::Works, Part::Hangs][next(2)],
            11 if next(4) == 0 => {
                let landed = std::mem::take(&mut desk.play().landed);
                let app = desk.world().app;
                desk.restart();
                (desk.play().landed, desk.play().app) = (landed, app);
                is_down = false;
            }
            _ => desk.wait(next(1_500) as u64),
        }
    }
    desk.wait(5_000);
    desk.restart();
    let foreign = |field: &str, text: &str| {
        let others = if field == "mail" { CHAT } else { MAIL };
        text.split(' ').any(|word| others.contains(&word.to_lowercase().as_str()))
    };
    for (field, text) in &desk.world().landed {
        if foreign(field, text) {
            return Err(format!("seed {seed}: {field} got {text:?} after {steps:?}"));
        }
    }
    for dictation in desk.stored() {
        if foreign(&dictation.app, &dictation.raw) || discarded.contains(&format!("{:?}", dictation.id)) {
            return Err(format!("seed {seed}: Home has {:?} for {} after {steps:?}", dictation.raw, dictation.app));
        }
    }
    Ok(())
}

#[test]
fn quick_presses_in_two_apps_never_mix_and_nothing_discarded_comes_back() {
    let failed: Vec<_> = (0..200).filter_map(|seed| quick_presses(seed).err()).collect();
    assert!(failed.is_empty(), "{} of 200, such as {}", failed.len(), failed[0]);
}

/// Damages the sound of the only recording, from the second second on.
fn damage(desk: &Desk) {
    let recordings = desk.store.join("store/recordings");
    let path = fs::read_dir(recordings).unwrap().next().expect("a recording").unwrap().path();
    let mut bytes = fs::read(&path).unwrap();
    let second = bytes.len() / 2;
    bytes[second..].fill(0);
    fs::write(path, bytes).unwrap();
}

#[test]
fn recovery_keeps_the_only_copy() {
    // It died in the middle of a dictation, and a part of the sound can't be read.
    let mut desk = Desk::new();
    desk.press();
    desk.talk("we meet on friday ... ...");
    desk.engine = None;
    let whole = desk.store.join("store/recordings");
    let copy: Vec<_> = fs::read_dir(&whole).unwrap().map(|file| file.unwrap().path()).collect();
    let bytes = fs::read(&copy[0]).unwrap();
    damage(&desk);
    desk.start();
    let part = desk.home()[0].0.to_owned();
    assert!("we meet on friday".starts_with(&part) && part.len() < 17, "{part}");
    // The next start tries again, and this time the disk gives everything.
    fs::write(&copy[0], bytes).unwrap();
    desk.restart();
    assert_eq!(desk.home(), [("we meet on friday", false)]);
    desk.restart();
    assert_eq!(desk.home().len(), 1);

    // Without a word in it, the sound stays too.
    let mut desk = Desk::new();
    desk.press();
    desk.talk("... ... ...");
    desk.restart();
    desk.restart();
    assert_eq!((desk.home().len(), desk.stored().len()), (0, 1));
}

#[test]
fn a_text_that_misses_a_part_is_made_again_at_the_next_start() {
    let mut desk = Desk::new();
    desk.press();
    desk.talk("we meet ...");
    desk.play().helper = Part::Fails;
    // The live words fail as well, so nothing is known of the end.
    desk.talk("on friday");
    desk.release();
    assert!(matches!(desk.bar(), Some(Bar::NotWritten { why: Why::Incomplete, .. })));
    assert_eq!(desk.home(), [("we meet", false)]);
    desk.restart();
    assert_eq!(desk.home(), [("we meet on friday", false)]);
}

#[test]
fn quitting_keeps_the_last_words_and_a_text_on_its_way_lands() {
    let mut desk = Desk::new();
    desk.play().is_late = true;
    desk.press();
    desk.talk("we meet");
    let id = desk.world().recording.unwrap();
    desk.send(Input::Quit { loses: false });
    assert!(!desk.engine.as_ref().unwrap().has_left(desk.now), "the last sound still comes");
    desk.send(Input::Sound(id, microphone::Event::Audio(Chunk { at: 12_800, samples: say("again") })));
    desk.send(Input::Stopped(id));
    assert!(desk.engine.as_ref().unwrap().has_left(desk.now));
    desk.engine.take().unwrap().quit();
    desk.start();
    assert_eq!(desk.home(), [("we meet again", false)]);

    desk.play().writes = None;
    desk.dictate("at ten");
    desk.send(Input::Quit { loses: false });
    assert!(!desk.engine.as_ref().unwrap().has_left(desk.now), "the clipboard isn't back yet");
    desk.comes_up(Ok(()));
    assert!(desk.engine.as_ref().unwrap().has_left(desk.now));

    // Nothing holds it up forever.
    let mut desk = Desk::new();
    desk.play().writes = None;
    desk.dictate("at ten");
    desk.send(Input::Quit { loses: false });
    assert!(desk.engine.as_ref().unwrap().has_left(desk.now + LEAVING));
}

#[test]
fn a_second_copy_leaves_the_dictation_of_the_first_alone() {
    let mut desk = Desk::new();
    desk.press();
    desk.talk("we meet on friday");
    let mut other = Desk::empty();
    (other.store, other.keys) = (desk.store.clone(), desk.keys.clone());
    other.get_models();
    other.start();
    assert_eq!((other.home().len(), other.state().trouble), (0, Some(Trouble::OpenTwice)));
    desk.release();
    assert_eq!(desk.home(), [("we meet on friday", true)]);
    assert_eq!(desk.stored().len(), 1);
    // Once the first is gone, the second one has everything.
    desk.engine = None;
    other.act(Action::TryAgain);
    assert_eq!((other.home(), other.state().trouble), (vec![("we meet on friday", true)], None));
}

#[test]
fn an_export_tells_what_it_left_out() {
    let mut desk = Desk::new();
    desk.dictate("we meet on friday at ten");
    damage(&desk);
    desk.act(Action::Export(desk.folder.path().join("all.steno"), "secret".into()));
    assert_eq!(desk.state().export, Some(Export::Done(1)));
}

#[test]
fn another_try_never_takes_words_away() {
    // It is saved with a part missing, and at the next start the model hears less than before.
    let mut desk = Desk::new();
    desk.press();
    desk.talk("we meet ...");
    desk.play().helper = Part::Fails;
    desk.talk("on friday");
    desk.release();
    let id = desk.stored()[0].id;
    let save = |desk: &Desk, raw: &str| {
        let store = Store::open(&desk.store, &*desk.keys).unwrap();
        store.save_dictation(id, raw, raw).unwrap();
        store.set_setting(INCOMPLETE, &BTreeMap::from([(id.0, count_words(raw))])).unwrap();
    };
    let longer = "we meet at ten on friday with the team";
    save(&desk, longer);
    desk.restart();
    assert_eq!(desk.home(), [(longer, false)]);
    assert_eq!((&desk.stored()[0].raw[..], &desk.stored()[0].cleaned[..]), (longer, longer));

    // With as many words from all of the sound, the new one counts.
    save(&desk, "we meet at ten");
    desk.restart();
    assert_eq!(desk.home(), [("we meet on friday", false)]);

    // More words from a part of the sound go beside the old ones.
    save(&desk, "we");
    damage(&desk);
    desk.restart();
    let stored = desk.stored().remove(0);
    assert_eq!(stored.raw, "we");
    assert!(stored.cleaned.starts_with("we meet") && desk.home()[0].0 == stored.cleaned, "{}", stored.cleaned);
}

#[test]
fn a_long_text_replacement_doesnt_beat_more_words() {
    let mut desk = Desk::new();
    let address = "Voorbeeldstraat 12, 1234 AB Utrecht, the Netherlands";
    desk.act(Action::SavePair(Pairs::Replacements, None, "my address".into(), address.into()));
    desk.press();
    desk.talk("my address ...");
    desk.play().helper = Part::Fails;
    desk.talk("on friday at ten");
    desk.release();
    assert_eq!(desk.home(), [(address, false)]);
    desk.restart();
    assert_eq!(desk.home(), [(&format!("{address} on friday at ten")[..], false)]);

    // A fuller text that went beside the old one isn't lost to a shorter one either.
    let mut desk = Desk::new();
    desk.dictate("we meet on friday");
    let id = desk.stored()[0].id;
    let store = Store::open(&desk.store, &*desk.keys).unwrap();
    store.save_dictation(id, "we", "we meet at ten on friday with the team").unwrap();
    store.set_setting(INCOMPLETE, &BTreeMap::from([(id.0, 9)])).unwrap();
    drop(store);
    desk.restart();
    assert_eq!(desk.stored()[0].cleaned, "we meet at ten on friday with the team");
}

fn call_entry(desk: &Desk, title: &str) -> (steno_store::CallId, Option<Entry>) {
    let store = desk.engine.as_ref().unwrap().store.as_ref().unwrap();
    let call = store.start_call(title, SystemTime::now()).unwrap();
    let running = calls::entry(store, call).unwrap();
    assert!(running.is_none(), "a Call that runs has another place on Home");
    store.stop_call(call, SystemTime::now()).unwrap();
    store.complete_call(call).unwrap();
    (call, calls::entry(store, call).unwrap())
}

#[test]
fn the_choice_of_the_icons_is_off_at_first_and_stays_after_a_restart() {
    let mut desk = Desk::new();
    assert!(!desk.state().is_on(Switch::IconForEachMode));
    desk.act(Action::Set(Switch::IconForEachMode, true));
    desk.restart();
    assert!(desk.state().is_on(Switch::IconForEachMode));
}

#[test]
fn agents_get_in_with_the_key_of_now_and_by_the_rules_for_cloud_models() {
    let mut desk = Desk::new();
    let told = |desk: &Desk| desk.world().agent_settings.clone().unwrap();
    assert_eq!(told(&desk).key, None, "off until the owner turns it on");
    let on = |is_on| Action::Set(Switch::Agents, is_on);
    desk.act(on(true));
    let first = told(&desk).key.unwrap();
    assert!(first.len() == 64 && first != crate::agents::new_key());
    desk.restart();
    assert_eq!(told(&desk).key.as_ref(), Some(&first));
    desk.act(Action::ReplaceAgentKey);
    let second = told(&desk).key.unwrap();
    assert_ne!(first, second);
    desk.act(on(false));
    assert_eq!(told(&desk).key, None);
    desk.restart();
    assert_eq!(told(&desk).key, None);
    desk.act(on(true));
    assert_eq!(told(&desk).key, Some(second));

    assert!(told(&desk).hides.contains(&Hidden::Card) && !told(&desk).hides.contains(&Hidden::Name));
    desk.act(Action::Set(Switch::Hide(Detail::Names), true));
    assert!(told(&desk).hides.contains(&Hidden::Name));
    let (call, entry) = call_entry(&desk, "Garden plans");
    desk.send(Input::CallSaved(call));
    desk.act(Action::DeleteEntry(entry.unwrap().id));
    assert_eq!(told(&desk).gone, [call], "also while Undo can still bring it back");
    desk.act(Action::Undo);
    assert_eq!(told(&desk).gone, []);
}

#[test]
fn calls_are_on_home_and_can_be_deleted_and_brought_back() {
    let mut desk = Desk::new();
    desk.dictate("we meet");
    let (call, entry) = call_entry(&desk, "Garden plans");
    let id = entry.unwrap().id;
    desk.send(Input::CallSaved(call));
    let titles = |desk: &Desk| {
        let calls = desk.state().history.iter().filter_map(|entry| match &entry.kind {
            Kind::Call { title, .. } => Some(title.clone()),
            Kind::Dictated { .. } => None,
        });
        calls.collect::<Vec<_>>()
    };
    assert_eq!((titles(&desk), desk.state().history.len()), (vec!["Garden plans".to_owned()], 2));
    desk.act(Action::DeleteEntry(id));
    assert!(titles(&desk).is_empty());
    // Something changed in it meanwhile, but the owner deleted it.
    desk.send(Input::CallSaved(call));
    assert!(titles(&desk).is_empty());
    desk.act(Action::Undo);
    assert_eq!(titles(&desk).len(), 1);

    // Once Undo is over it is really gone, and nobody works on it any more.
    desk.act(Action::DeleteEntry(id));
    desk.act(Action::Forget);
    assert!(desk.world().calls.iter().any(|input| matches!(input, calls::Input::Deleted(gone) if *gone == [call])));
    desk.restart();
    assert!(titles(&desk).is_empty() && desk.state().history.len() == 1);
    // Quitting is the end of Undo too.
    let (_, entry) = call_entry(&desk, "Rehearsal");
    desk.restart();
    desk.act(Action::DeleteEntry(entry.unwrap().id));
    desk.engine.take().unwrap().quit();
    desk.start();
    assert!(titles(&desk).is_empty());
}

#[test]
fn the_engine_of_calls_hears_what_changes_for_it() {
    let mut desk = Desk::new();
    let told = |desk: &Desk| {
        let settings =
            |input: &calls::Input| if let calls::Input::Settings(new) = input { Some(new.clone()) } else { None };
        desk.world().calls.iter().filter_map(settings).collect::<Vec<_>>()
    };
    desk.dictate("we meet");
    assert!(told(&desk).is_empty(), "nothing changed for a Call");
    desk.act(Action::SetDrafts(Some(Service::Codex)));
    desk.act(Action::Set(Switch::Hide(Detail::Names), true));
    let all = told(&desk);
    assert_eq!((all.len(), &all[0].drafts), (2, &Some(calls::TextModel::Codex)));
    assert!(all[1].hides.contains(&Hidden::Name) && all[1].hides.contains(&Hidden::Key));
    desk.act(Action::SetServer(crate::state::Server::Own));
    assert!(!all[1].servers.is_empty() && told(&desk)[2].servers.is_empty());
    desk.act(Action::Call(calls::Wish::Stop));
    assert!(matches!(desk.world().calls.last(), Some(calls::Input::Wish(calls::Wish::Stop))));

    // Only a Call brings Steno back after a crash.
    assert!(!desk.world().is_guarded);
    desk.send(Input::Call(Some(crate::demo::call_now())));
    assert!(desk.world().is_guarded);
    desk.send(Input::Call(None));
    assert!(!desk.world().is_guarded);

    // Steno waits for its Calls when it quits, also when they can't even say why it takes so long.
    let has_left = |desk: &Desk, later: u32| desk.engine.as_ref().unwrap().has_left(desk.now + LEAVING * later);
    desk.play().is_calls_stuck = true;
    desk.send(Input::Quit { loses: false });
    desk.wait(2 * LEAVING.as_millis() as u64);
    assert!(!has_left(&desk, 0), "it goes without its Calls");
    // Not when the owner gave up what isn't saved.
    desk.send(Input::Quit { loses: true });
    assert!(!has_left(&desk, 0) && has_left(&desk, 1));
    desk.play().is_calls_stuck = false;

    // Steno waits for the last sound of a Call when it quits. When the disk doesn't take it, the owner says what happens.
    desk.play().unsaved = Some(CallId(1));
    desk.send(Input::Quit { loses: false });
    assert!(!desk.engine.as_ref().unwrap().has_left(desk.now + LEAVING * 9), "it throws the sound away");
    assert_eq!(desk.world().asks, Some(CallId(1)));
    desk.send(Input::Quit { loses: true });
    assert!(desk.engine.as_ref().unwrap().has_left(desk.now));
}

/// The owner changes the model of a job, and it never has none.
#[test]
fn another_model_takes_over_once_it_is_there() {
    let mut desk = Desk::empty();
    desk.get_models();
    desk.get(tab_model());
    desk.start();
    desk.send(Input::Permissions(allowed()));
    desk.act(Action::Set(Switch::Mode(Mode::Tab), true));
    assert!(desk.world().downloads.is_empty(), "it is there already");
    let small = package(Job::Tab, "Qwen3.5 0.8B Base");
    let models = desk.folder.path().join("models");
    let runs = |desk: &Desk| desk.world().tab_settings.as_ref().unwrap().model.clone();
    let (old, new) = (Some(tab_model().path(&models)), Some(small.path(&models)));
    let choose = || Action::UseModel(Job::Tab, small.model().into());

    desk.act(choose());
    assert_eq!(desk.world().downloads.last().unwrap().1, small);
    assert_eq!((runs(&desk), desk.state().ready(Job::Tab)), (old.clone(), Some(tab_model())));
    // The owner thinks again, or it breaks off, and everything is as it was.
    desk.act(Action::StopDownload(small));
    assert_eq!((runs(&desk), desk.state().next.len(), desk.state().downloading.len()), (old.clone(), 0, 0));
    desk.act(choose());
    desk.downloads(Progress::Failed(NotThere::NoRoom(7), "full".into()));
    assert_eq!((runs(&desk), desk.state().download_failed[&small]), (old.clone(), NotThere::NoRoom(7)));

    desk.act(choose());
    assert!(desk.state().download_failed.is_empty());
    desk.act(Action::DeleteModel(tab_model()));
    assert!(old.as_ref().unwrap().exists(), "Tab still needs it");
    desk.get(small);
    desk.downloads(Progress::Done);
    assert_eq!((runs(&desk), desk.state().next.len()), (new.clone(), 0));

    // Only the one without a job goes.
    desk.act(Action::DeleteModel(small));
    desk.act(Action::DeleteModel(tab_model()));
    assert!(new.as_ref().unwrap().exists() && !old.as_ref().unwrap().exists());
    desk.restart();
    assert_eq!(runs(&desk), new, "the choice still counts");

    // The one that suits this Mac comes back the same way. A job without any model only gets its choice.
    desk.act(Action::PickModels);
    assert_eq!(desk.world().downloads.iter().map(|(_, package)| *package).collect::<Vec<_>>(), [tab_model()]);
    assert_eq!((runs(&desk), desk.state().ready(Job::CallNotes)), (new, None));
}

#[test]
fn talk_and_calls_each_have_their_own_speech_model() {
    let mut desk = Desk::new();
    let models = desk.folder.path().join("models");
    let small = package(Job::TalkSpeech, "Whisper tiny");
    let live = package(Job::CallLive, "Nemotron 3.5 ASR Streaming 0.6B");
    let in_calls = |desk: &Desk| desk.engine.as_ref().unwrap().call_settings.as_ref().unwrap().speech.clone();
    let use_model = |job, package: Package| Action::UseModel(job, package.model().into());
    desk.dictate("we meet");
    assert_eq!(desk.world().heard_by, Some(speech().path(&models)));

    for (job, package) in [(Job::TalkSpeech, small), (Job::CallLive, live)] {
        desk.act(use_model(job, package));
        desk.get(package);
        desk.downloads(Progress::Done);
    }
    assert_eq!(desk.world().speech_model, Some(small.path(&models)), "it is ready before the next word");
    assert_eq!(in_calls(&desk), live.path(&models));
    desk.dictate("on friday");
    assert_eq!((desk.world().heard_by.clone(), desk.world().written.len()), (Some(small.path(&models)), 2));

    // Its words so far are from this model, so a Call goes on with it.
    desk.send(Input::Call(Some(crate::demo::call_now())));
    desk.act(use_model(Job::CallLive, speech()));
    assert_eq!(in_calls(&desk), live.path(&models));
    desk.send(Input::Call(None));
    assert_eq!(in_calls(&desk), speech().path(&models));
}

#[test]
fn a_call_that_runs_keeps_its_model_for_notes() {
    let mut desk = Desk::empty();
    desk.get_models();
    desk.get(notes());
    desk.start();
    let makes_notes = |desk: &Desk| {
        let told = desk.world().calls.iter().rev().find_map(|input| match input {
            calls::Input::Settings(settings) => Some(&**settings),
            _ => None,
        });
        match told.or(desk.world().calls_settings.as_ref()).unwrap().notes.clone() {
            Some(calls::TextModel::Local(file)) => file,
            other => panic!("{other:?}"),
        }
    };
    let other = package(Job::CallNotes, "Qwen3.5 4B");
    let models = desk.folder.path().join("models");
    desk.send(Input::Call(Some(crate::demo::call_now())));
    desk.act(Action::UseModel(Job::CallNotes, other.model().into()));
    desk.get(other);
    desk.downloads(Progress::Done);
    assert_eq!(desk.state().ready(Job::CallNotes), Some(other));
    assert_eq!(makes_notes(&desk), notes().path(&models));
    desk.act(Action::DeleteModel(notes()));
    assert!(notes().path(&models).exists(), "the Call still needs it");
    desk.send(Input::Call(None));
    assert_eq!(makes_notes(&desk), other.path(&models));
    desk.act(Action::DeleteModel(notes()));
    assert!(!notes().path(&models).exists());
}

/// The last choice counts, also when the model of an earlier one still comes.
#[test]
fn choosing_for_this_mac_takes_the_place_of_a_model_on_its_way() {
    let mut desk = Desk::empty();
    desk.get_models();
    desk.start();
    let small = package(Job::Tab, "Qwen3.5 0.8B Base");
    desk.act(Action::UseModel(Job::Tab, small.model().into()));
    desk.act(Action::PickModels);
    assert_eq!(desk.state().next.get(&Job::Tab), Some(&tab_model()));
    for package in [small, tab_model()] {
        desk.get(package);
        desk.downloads(Progress::Done);
        // Until the last one is there, the job takes what came.
        assert_eq!(desk.state().ready(Job::Tab), Some(package));
    }
    assert_eq!((desk.state().chosen[&Job::Tab].as_str(), desk.state().next.len()), (tab_model().model(), 0));
}

/// Somebody deletes a file in Finder, or a later version doesn't know a model.
#[test]
fn a_choice_that_isnt_there_stops_nothing() {
    let mut desk = Desk::empty();
    desk.get_models();
    desk.get(tab_model());
    desk.start();
    desk.act(Action::UseModel(Job::Tab, "Qwen3.5 0.8B Base".into()));
    desk.engine.as_mut().unwrap().state.chosen.insert(Job::Tab, "A model of another version".into());
    desk.act(Action::StopDownload(package(Job::Tab, "Qwen3.5 0.8B Base")));
    desk.restart();
    assert_eq!(desk.state().ready(Job::Tab), Some(tab_model()));
    assert_eq!(desk.state().chosen[&Job::Tab], "A model of another version", "it can come back");
}

fn allowed() -> Permissions {
    use steno_mac::permissions::{AppSound, Control, Microphone};
    let (microphone, app_sound, control) = (Microphone::Allowed, AppSound::Allowed, Control::Everywhere);
    Permissions { microphone, app_sound, screen: true, control, is_quiet: true }
}

#[test]
fn downloads_go_one_after_another() {
    let mut desk = Desk::empty();
    desk.start();
    // What Talk needs comes first.
    assert_eq!(desk.world().downloads, [(1, speech())]);
    desk.act(Action::Download(notes()));
    assert_eq!(desk.world().downloads.len(), 1);
    desk.get(speech());
    desk.send(Input::Download { number: 1, package: speech(), progress: Progress::Done });
    assert_eq!(desk.world().downloads.last(), Some(&(2, speakers())));
    assert_eq!(desk.state().modes[&Mode::Talk], Now::Ready);
    // One that waits can be taken out, and the one that runs goes on.
    desk.act(Action::StopDownload(notes()));
    assert_eq!(desk.world().downloads.len(), 2);
    desk.act(Action::Download(notes()));
    let failed = Progress::Failed(NotThere::BrokeOff, "no network".into());
    desk.send(Input::Download { number: 2, package: speakers(), progress: failed });
    assert_eq!(desk.world().downloads.last(), Some(&(3, notes())));
    assert!(desk.state().download_failed.contains_key(&speakers()));
}

#[test]
fn an_older_version_gets_calls_turned_on() {
    let mut desk = Desk::new();
    desk.act(Action::Set(Switch::CleanUp, false));
    {
        let store = Store::open(&desk.store, &*desk.keys).unwrap();
        let mut saved: serde_json::Value = store.setting("app").unwrap().unwrap();
        saved.as_object_mut().unwrap().remove("knows_calls");
        saved["on"].as_array_mut().unwrap().retain(|switch| switch["Mode"] != "Call");
        store.set_setting("app", &saved).unwrap();
    }
    desk.restart();
    assert!(desk.state().is_on(Switch::Mode(Mode::Call)) && !desk.state().is_on(Switch::CleanUp));
    // The owner's own no stays.
    desk.act(Action::Set(Switch::Mode(Mode::Call), false));
    desk.restart();
    assert!(!desk.state().is_on(Switch::Mode(Mode::Call)));
}

/// The last pass over the Notes goes on right after a start, so their model has to be known by then.
#[test]
fn a_call_that_goes_on_after_a_start_has_its_models() {
    let mut desk = Desk::empty();
    desk.get_models();
    desk.get(notes());
    desk.start();
    let settings = desk.world().calls_settings.as_ref().expect("Calls run");
    assert!(settings.notes.is_some());
}

/// `version_7` is a store that `4166440` made, the version that the owner has. Of its three dictations, the second misses a
/// part of its text and the third died before it had any.
#[test]
fn the_store_of_an_earlier_version_goes_on_without_a_loss() {
    let mut desk = Desk::empty();
    desk.get_models();
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/tests/version_7");
    let recordings = desk.store.join("store/recordings");
    fs::create_dir_all(&recordings).unwrap();
    fs::create_dir_all(desk.folder.path().join("keys")).unwrap();
    fs::copy(old.join("key"), desk.folder.path().join("keys/2e7f16c898ea7db68ad4ee800c50eefd")).unwrap();
    fs::copy(old.join("steno.db"), desk.store.join("store/steno.db")).unwrap();
    for sound in fs::read_dir(old.join("recordings")).unwrap() {
        let sound = sound.unwrap();
        fs::copy(sound.path(), recordings.join(sound.file_name())).unwrap();
    }
    desk.start();
    desk.wait(5_000);
    let texts = |desk: &Desk| desk.world().state.history.iter().map(|entry| entry.raw.clone()).collect::<BTreeSet<_>>();
    let expected = BTreeSet::from(["we meet on friday".to_owned(), "at ten".to_owned()]);
    assert_eq!((texts(&desk), desk.world().state.history.len()), (expected.clone(), 3));
    let store = Store::open(&desk.store, &*desk.keys).unwrap();
    assert_eq!(store.setting::<BTreeMap<i64, usize>>(INCOMPLETE).unwrap(), Some(BTreeMap::new()));
    assert_eq!(store.setting::<BTreeSet<i64>>(INCOMPLETE_ONCE).unwrap(), Some(BTreeSet::new()));
    desk.restart();
    assert_eq!(texts(&desk), expected);
}

#[test]
fn whatever_the_key_meant_is_said_at_once() {
    let mut desk = Desk::new();
    desk.press();
    desk.talk("we meet");
    desk.release();
    desk.wait(5_000);
    desk.engine.as_mut().unwrap().world.microphone = Some(steno_mac::Error::NoMicrophonePermission);
    desk.press();
    assert_eq!(desk.world().known_keys, [true, false]);
}

/// Tab works without it, and a Call never needs it. macOS only tells a new start of Steno that the owner allowed it.
#[test]
fn tab_reads_windows_once_macos_allows_it() {
    let mut desk = Desk::new();
    let reads = |desk: &Desk| desk.world().tab_settings.as_ref().expect("Tab runs").rules.reads_windows;
    desk.send(Input::Permissions(Permissions { screen: false, ..allowed() }));
    desk.act(Action::Set(Switch::Mode(Mode::Tab), true));
    assert!(!reads(&desk) && !desk.state().needs_new_start && !desk.state().lacks_permission());
    assert!([Mode::Tab, Mode::Call].iter().all(|mode| desk.state().may_work(*mode)));
    desk.act(Action::Allow(Permission::Screen));
    assert!(desk.state().needs_new_start && desk.world().asked_for == [Permission::Screen]);

    desk.restart();
    desk.send(Input::Permissions(allowed()));
    assert!(reads(&desk) && !desk.state().needs_new_start);
    desk.act(Action::Set(Switch::Read(crate::state::Context::Screen), false));
    assert!(!reads(&desk));
}

#[test]
fn tab_gets_its_model_and_says_what_it_does() {
    use steno_mac::permissions::{AppSound, Control, Microphone, Permissions};
    let mut desk = Desk::empty();
    desk.get_models();
    desk.start();
    let model = |desk: &Desk| desk.world().tab_settings.as_ref().expect("Tab runs").model.clone();
    for is_quiet in [false, true] {
        let (microphone, app_sound, control) = (Microphone::Allowed, AppSound::Allowed, Control::Everywhere);
        let now = Permissions { microphone, app_sound, screen: false, control, is_quiet };
        desk.send(Input::Permissions(now));
        assert_eq!(desk.state().granted.contains(&Permission::QuietMac), is_quiet);
    }
    assert_eq!((desk.state().status(Mode::Tab), model(&desk)), ("Turned Off".into(), None));

    desk.act(Action::Set(Switch::Mode(Mode::Tab), true));
    assert_eq!(desk.world().downloads.last().unwrap().1, tab_model());
    desk.send(Input::Tab(tab::Update::Doing(Now::NoModel)));
    desk.downloads(Progress::Bytes(1));
    assert_eq!(desk.state().status(Mode::Tab), "Downloading Model");
    desk.get(tab_model());
    desk.downloads(Progress::Done);
    assert!(model(&desk).is_some_and(|file| file.exists()));

    let doing = [(Now::Ready, "Ready"), (Now::StenoTab, "Quit StenoTab First"), (Now::Paused, "Paused, Little Memory")];
    for (now, status) in doing {
        desk.send(Input::Tab(tab::Update::Doing(now)));
        assert_eq!(desk.state().status(Mode::Tab), status);
    }
    desk.send(Input::Call(Some(crate::demo::call_now())));
    assert_eq!(desk.state().status(Mode::Tab), "Paused During the Call");
    desk.send(Input::CallNeedsMemory(true));
    assert!(matches!(desk.world().tabs.last(), Some(tab::Input::CallNeedsMemory(true))));

    // The menu offers the switch for the app in front.
    let id = "com.example.new".to_owned();
    let app = AppRule { id: id.clone(), name: "New".into(), path: String::new(), set: BTreeMap::new() };
    desk.send(Input::Tab(tab::Update::Front(app)));
    assert_eq!(desk.state().front.as_ref(), Some(&id));
    desk.act(Action::SetApp(id.clone(), AppSwitch::Suggest, false));
    assert!(!desk.world().tab_settings.as_ref().unwrap().rules.allow(&id));
}

#[test]
fn what_tab_learned_goes_after_its_days_or_at_once() {
    let mut desk = Desk::new();
    let store = Store::open(&desk.store, &*desk.keys).unwrap();
    for days in [100, 40, 1_u64] {
        store.add_learned(SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60), &days).unwrap();
    }
    let kept = || store.learned::<u64>().unwrap().into_iter().map(|(_, days)| days).collect::<Vec<_>>();
    for (days, left) in [(0, vec![100, 40, 1]), (90, vec![40, 1]), (30, vec![1])] {
        desk.play().tabs.clear();
        desk.act(Action::Keep(crate::state::Kept::Writing, days));
        desk.wait(1_000);
        assert_eq!(kept(), left, "after {days} days");
        // Tab has them in memory too.
        assert!(desk.world().tabs.iter().any(|input| matches!(input, tab::Input::Cleared)));
    }
    // Something else that was slow says nothing about that.
    desk.play().tabs.clear();
    desk.send(Input::Stored { bytes: 0, trouble: None, is_cleared: false });
    assert!(desk.world().tabs.is_empty());
    for action in [Action::ForgetWriting, Action::DeleteEverything] {
        desk.play().tabs.clear();
        desk.act(action);
        assert!(desk.world().tabs.iter().any(|input| matches!(input, tab::Input::Forget)));
    }
    desk.send(Input::Tab(tab::Update::Learned(3)));
    assert_eq!((desk.state().learned, desk.state().trouble), (3, None));
    desk.send(Input::Tab(tab::Update::NotDeleted(steno_store::Error::DiskFull)));
    assert!(desk.state().trouble.is_some());
}

/// The key of the owner's cloud model is in the password store and nowhere else.
#[test]
fn a_key_is_only_in_the_password_store() {
    const KEY: &str = "sk-made-up-0123456789";
    let cloud = || Cloud { address: None, model: "claude-opus-5-6".into() };
    let mut desk = Desk::new();
    let told = |desk: &Desk| {
        let mut settings = desk.world().calls.iter().filter_map(|input| match input {
            calls::Input::Settings(new) => Some((new.notes.clone(), new.drafts.clone())),
            _ => None,
        });
        settings.next_back()
    };
    let set = Action::SetCloud(Some((cloud(), Secret(KEY.into()))));
    assert!(!format!("{set:?}").contains(KEY), "{set:?}");
    desk.act(set);
    // Nothing goes there by itself.
    assert_eq!(told(&desk).and_then(|(_, drafts)| drafts), None);
    assert!(!desk.state().has_cloud_notes);
    desk.act(Action::SetDrafts(Some(Service::Cloud)));
    desk.act(Action::SetCloudNotes(true));
    let model = calls::TextModel::Cloud(cloud(), Secret(KEY.into()));
    assert_eq!(told(&desk), Some((Some(model.clone()), Some(model.clone()))));
    assert!(!format!("{model:?}").contains(KEY));

    // It is there again after a new start, and in no setting, no export and no log.
    desk.restart();
    desk.act(Action::Set(Switch::Hide(Detail::Names), true));
    assert_eq!(told(&desk), Some((Some(model.clone()), Some(model))));
    let store = Store::open(&desk.store, &*desk.keys).unwrap();
    let saved = store.setting::<serde_json::Value>("app").unwrap().unwrap().to_string();
    assert!(saved.contains("claude-opus-5-6") && !saved.contains(KEY), "{saved}");
    let holds = |folder: &std::path::Path| {
        let files = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.is_file());
        files.filter(|path| String::from_utf8_lossy(&fs::read(path).unwrap()).contains(KEY)).count()
    };
    let folder = desk.folder.path();
    assert_eq!((holds(&folder.join("keys")), holds(folder), holds(&desk.store)), (1, 0, 0));

    // Taking it away ends its use at once, and the Notes are made on this Mac again.
    desk.act(Action::SetCloud(None));
    let state = desk.state();
    assert_eq!((&state.cloud, state.drafts, state.has_cloud_notes), (&None, None, false));
    let (notes, drafts) = told(&desk).unwrap();
    assert!(!matches!(notes, Some(calls::TextModel::Cloud(..))) && drafts.is_none());
    assert_eq!(holds(&desk.folder.path().join("keys")), 0);
}

/// The owner can install it or throw it away while Steno runs.
#[test]
fn a_call_that_opens_knows_whether_t3_code_is_there() {
    let mut desk = Desk::new();
    for is_there in [false, true, false] {
        desk.play().has_t3_code = is_there;
        desk.act(Action::Call(calls::Wish::Open(CallId(1))));
        assert_eq!(desk.state().has_t3_code, is_there);
    }
}

#[test]
fn a_key_that_the_password_store_refuses_is_not_used() {
    let mut desk = Desk::new();
    let cloud = Cloud { address: Some("https://example.com/v1".into()), model: "big".into() };
    desk.keys.lock(true);
    desk.act(Action::SetCloud(Some((cloud.clone(), Secret("sk".into())))));
    assert!(desk.state().cloud.is_none() && desk.state().is_key_refused);
    desk.keys.lock(false);
    desk.act(Action::SetCloud(Some((cloud.clone(), Secret("sk".into())))));
    assert!(desk.state().cloud == Some(cloud.clone()) && !desk.state().is_key_refused);

    // One that it doesn't give up isn't used either, and the owner can try again, also after a new start.
    desk.act(Action::SetDrafts(Some(Service::Cloud)));
    desk.act(Action::SetCloudNotes(true));
    desk.keys.lock(true);
    desk.act(Action::SetCloud(None));
    let state = desk.state();
    assert_eq!((&state.cloud, state.is_key_refused), (&Some(cloud.clone()), true));
    assert_eq!((state.drafts, state.has_cloud_notes), (None, false));
    desk.keys.lock(false);
    desk.restart();
    assert_eq!((&desk.state().cloud, desk.state().drafts), (&Some(cloud), None));
    desk.act(Action::SetCloud(None));
    assert!(desk.state().cloud.is_none() && !desk.state().is_key_refused);
}

#[test]
fn the_words_that_tab_learned_show_until_the_owner_hides_or_deletes_them() {
    let mut desk = Desk::empty();
    desk.get_models();
    desk.start();
    let asks = |desk: &Desk| {
        let number = |input: &tab::Input| if let tab::Input::ShowWords(number) = input { Some(*number) } else { None };
        desk.world().tabs.iter().filter_map(number).collect::<Vec<_>>()
    };
    let answer = |desk: &mut Desk, number, words: &[&str]| {
        desk.send(Input::Tab(tab::Update::Words(number, words.iter().map(|&word| word.into()).collect())));
        desk.state().learned_words.as_deref().cloned()
    };
    let list = |words: &[&str]| Some(words.iter().map(|&word| word.to_owned()).collect::<Vec<_>>());
    desk.act(Action::RemoveLearned("teh".into()));
    assert!(asks(&desk).is_empty(), "nobody looks at them");
    desk.act(Action::ShowLearned(true));
    let first = asks(&desk)[0];
    assert_eq!(answer(&mut desk, first, &["dahlia", "Noor"]), list(&["dahlia", "Noor"]));
    // Tab makes the list again without the word, and with it after Undo. Only the last one counts.
    desk.act(Action::RemoveLearned("dahlia".into()));
    desk.act(Action::Undo);
    let [_, without, with] = asks(&desk)[..] else { panic!("{:?}", asks(&desk)) };
    assert_eq!(answer(&mut desk, without, &["Noor"]), list(&["dahlia", "Noor"]));
    assert_eq!(answer(&mut desk, with, &["Noor", "dahlia"]), list(&["Noor", "dahlia"]));
    // It also makes the list again when the owner turns an app off, and not for what has nothing to do with it.
    desk.act(Action::SetAboutMe("I grow dahlias.".into()));
    assert_eq!(asks(&desk).len(), 3);
    desk.act(Action::Set(Switch::OtherApps(AppSwitch::Suggest), false));
    let [_, _, _, allowed] = asks(&desk)[..] else { panic!("{:?}", asks(&desk)) };
    assert_eq!(answer(&mut desk, allowed, &["Noor"]), list(&["Noor"]));

    desk.restart();
    assert_eq!(desk.state().removed_words.keys().collect::<Vec<_>>(), ["teh"]);
    // An answer that is still on its way doesn't bring them back.
    for action in [Action::ShowLearned(false), Action::ForgetWriting, Action::DeleteEverything] {
        desk.act(Action::ShowLearned(true));
        let shown = *asks(&desk).last().unwrap();
        assert_eq!(answer(&mut desk, shown, &["Noor"]), list(&["Noor"]));
        desk.act(Action::RemoveLearned("Noor".into()));
        let late = *asks(&desk).last().unwrap();
        assert!(late > shown);
        desk.act(action.clone());
        assert_eq!(desk.state().learned_words, None, "{action:?}");
        assert_eq!(answer(&mut desk, late, &["Noor"]), None, "{action:?}");
    }
    assert!(desk.state().removed_words.is_empty());
}

#[test]
fn writing_from_stenotab_comes_over_after_a_click_and_is_offered_once() {
    let mut desk = Desk::empty();
    desk.get_models();
    desk.start();
    assert_eq!(desk.state().old_writing, None, "without StenoTab there is nothing to say");

    desk.stenotab = vec![3, 5];
    desk.restart();
    assert_eq!((desk.state().old_writing, desk.world().stenotab_reads.len()), (Some(OldWriting::Waits(2)), 0));
    desk.act(Action::BringOver);
    desk.act(Action::BringOver);
    assert_eq!((desk.state().old_writing, desk.world().stenotab_reads.len()), (Some(OldWriting::Running), 1));

    // The owner says no when macOS asks, and may think again.
    desk.send(Input::OldWriting(0, Err(Error::KeyLocked("no".into()))));
    assert_eq!(desk.state().old_writing, Some(OldWriting::NoKey));
    assert!(desk.state().trouble.is_none() && desk.bar().is_none());
    assert!(!desk.world().tabs.iter().any(|input| matches!(input, tab::Input::BringOver(..))));
    desk.act(Action::BringOver);
    desk.send(Input::OldWriting(0, Err(Error::Damaged)));
    assert_eq!(desk.state().old_writing, Some(OldWriting::Failed));

    // Steno stops before Tab has it.
    desk.act(Action::BringOver);
    desk.restart();
    assert_eq!(desk.state().old_writing, Some(OldWriting::Waits(2)));
    desk.act(Action::BringOver);
    desk.send(Input::OldWriting(0, Ok((5, Vec::new()))));
    assert!(matches!(desk.world().tabs.last(), Some(tab::Input::BringOver(_, 0))));
    assert_eq!(desk.state().old_writing, Some(OldWriting::Running), "Tab hasn't kept it yet");
    desk.send(Input::Tab(tab::Update::BroughtOver(Ok(2), 0)));
    assert_eq!(desk.state().old_writing, Some(OldWriting::Done(2)));

    desk.restart();
    assert_eq!(desk.state().old_writing, None);
    desk.stenotab.push(8);
    desk.restart();
    assert_eq!(desk.state().old_writing, Some(OldWriting::Waits(1)), "only what is new");
    for action in [Action::ForgetWriting, Action::DeleteEverything] {
        desk.act(Action::BringOver);
        let import = *desk.world().stenotab_reads.last().unwrap();
        desk.send(Input::OldWriting(import, Ok((8, Vec::new()))));
        desk.send(Input::Tab(tab::Update::BroughtOver(Ok(1), import)));
        assert_eq!(desk.state().old_writing, Some(OldWriting::Done(1)));
        desk.act(action);
        assert_eq!(desk.state().old_writing, Some(OldWriting::Waits(3)), "Tab knows nothing of it any more");
    }
}

#[test]
fn an_import_keeps_to_the_days_that_count_when_it_arrives() {
    let mut desk = Desk::empty();
    desk.get_models();
    desk.stenotab = vec![3, 5];
    desk.start();
    desk.act(Action::BringOver);
    desk.act(Action::Keep(Kept::Writing, 7));
    let written = |days: u32| Written {
        at: SystemTime::now() - DAY * days,
        app: None,
        website: None,
        kind: None,
        is_typed: true,
        parts: Vec::new(),
    };
    desk.send(Input::OldWriting(0, Ok((5, vec![written(30), written(2)]))));
    let world = desk.world();
    let Some(tab::Input::BringOver(texts, _)) = world.tabs.last() else { panic!("Tab gets them") };
    assert_eq!(*texts, [written(2)].map(|text| Written { at: texts[0].at, ..text }));
}

#[test]
fn deleting_ends_an_import_that_runs() {
    let given =
        |desk: &Desk| desk.world().tabs.iter().filter(|input| matches!(input, tab::Input::BringOver(..))).count();
    for action in [Action::ForgetWriting, Action::DeleteEverything] {
        for is_with_tab in [false, true] {
            let mut desk = Desk::empty();
            desk.get_models();
            desk.stenotab = vec![3, 5];
            desk.start();
            desk.act(Action::BringOver);
            let answer = |import| Input::OldWriting(import, Ok((5, Vec::new())));
            if is_with_tab {
                desk.send(answer(0));
                desk.act(action.clone());
                // Tab gets to the texts first, and then to the deletion.
                let is_last = matches!(desk.world().tabs.last(), Some(tab::Input::Forget));
                assert!(is_last && given(&desk) == 1, "{action:?}");
                desk.send(Input::Tab(tab::Update::BroughtOver(Ok(2), 0)));
            } else {
                // The owner still thinks about the key.
                desk.act(action.clone());
                desk.send(answer(0));
                desk.send(Input::OldWriting(0, Err(Error::KeyLocked("no".into()))));
                assert_eq!(given(&desk), 0, "{action:?}");
            }
            assert_eq!(desk.state().old_writing, Some(OldWriting::Waits(2)), "{action:?}, {is_with_tab}");
            desk.restart();
            assert_eq!(desk.state().old_writing, Some(OldWriting::Waits(2)), "{action:?}, {is_with_tab}");

            // The next one counts again, also when the old one still answers.
            desk.act(Action::BringOver);
            desk.act(Action::ForgetWriting);
            desk.act(Action::BringOver);
            desk.send(answer(0));
            assert_eq!((desk.state().old_writing, given(&desk)), (Some(OldWriting::Running), 0));
            desk.send(answer(1));
            desk.send(Input::Tab(tab::Update::BroughtOver(Ok(2), 1)));
            assert_eq!(desk.state().old_writing, Some(OldWriting::Done(2)));
            desk.restart();
            assert_eq!(desk.state().old_writing, None);
        }
    }
}
