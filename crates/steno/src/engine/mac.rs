//! The real microphone, models and apps.
use super::{Chore, Input, Log, OtherKeys, Progress, Update, World, speech::Speech};
use crate::{
    agents::{self, Agents},
    calls::{
        self, Calls, Gate,
        mac::{Links, Older},
    },
    guard::Guard,
    models::Package,
    search::Search,
    state::{AppRule, CallApp, NotThere, Permission},
    tab::{self, Tabs},
    texts::Texts,
};
use futures::channel::mpsc::UnboundedSender;
use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{
    NSBundle, NSLocale, NSNumber, NSString, NSURL, NSURLVolumeAvailableCapacityForImportantUsageKey,
};
use std::{
    collections::HashMap,
    ffi::CString,
    fs,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use steno_core::{
    clean::INSTRUCTIONS,
    talk::{Around, Id, Why},
};
use steno_mac::{
    Destination, Error, FieldWatch, Insertion, Permit, Refusal,
    apple_model::{self, Answering},
    call::Sound,
    microphone::Recording,
    permissions::{self, AppSound, Microphone, Pane, Permissions},
};
use steno_speech::{Helper, ModelFile, download};
use steno_store::{CallId, StenoTab, Store};

/// A download leaves this many bytes free for everything else on the Mac.
const SPARE: u64 = 1_000_000_000;

/// Apple's model falls asleep about 5 seconds after it did something.
const AWAKE: Duration = Duration::from_secs(3);

/// How long the owner gets to let go of Option before the text can't go out any more.
const LET_GO: Duration = Duration::from_secs(2);
/// How often it looks which app is in a call, and how many it offers.
const LOOK: Duration = Duration::from_secs(3);
const MOST_APPS: usize = 10;
/// No dictation has this number.
const OUT: Id = Id::MAX;

pub struct Mac {
    inbox: Sender<Input>,
    window: UnboundedSender<Update>,
    models: PathBuf,
    speech: Speech,
    recording: Option<Recording>,
    /// What Apple's model answers now.
    answering: HashMap<u64, Answering>,
    woken: Option<Instant>,
    places: Arc<Mutex<HashMap<Id, Destination>>>,
    /// The dictation whose text waits to go out, or [`OUT`] once it went.
    writing: Arc<AtomicU64>,
    is_recording: Arc<AtomicBool>,
    /// The field that was written to last.
    field: String,
    watch: Option<FieldWatch>,
    stops_download: Arc<AtomicBool>,
    /// The last download, which can take a moment to end after a stop.
    downloads: Option<thread::JoinHandle<()>>,
    chores: Sender<Chore>,
    /// What the Engine of Calls hears, and its other half until that starts.
    calls: Sender<calls::Input>,
    calls_inbox: Option<Receiver<calls::Input>>,
    /// The same for the Engine of Tab. The window has the first one too, for its keys.
    tabs: Sender<tab::Input>,
    tabs_inbox: Option<Receiver<tab::Input>>,
    older: Older,
    images: calls::Images,
    search: Search,
    agents: Option<Agents>,
    log: PathBuf,
    stenotab: Option<(StenoTab, OtherKeys)>,
    guard: Option<Guard>,
    /// `None` until a Call or Tab needs a text model.
    texts: Option<Arc<Texts>>,
    /// How many crashes were right before this start.
    again: u32,
    gate: Arc<Gate>,
}

/// Where things are on this Mac.
pub struct Paths {
    /// The program with the speech models.
    pub helper: PathBuf,
    /// The folder with the models.
    pub models: PathBuf,
    pub log: PathBuf,
    /// StenoTab's database, and where its key is. `None` when Steno may not look there.
    pub stenotab: Option<(PathBuf, OtherKeys)>,
}

impl Mac {
    pub fn new(
        Paths { helper, models, log, stenotab }: Paths,
        again: u32,
        gate: Arc<Gate>,
        tabs: (Sender<tab::Input>, Receiver<tab::Input>),
        inbox: Sender<Input>,
        window: UnboundedSender<Update>,
        (images, search): (calls::Images, Search),
    ) -> Self {
        let (calls, calls_inbox) = channel();
        let older = Older::default();
        let (chores, waiting) = channel::<Chore>();
        let answers = inbox.clone();
        thread::spawn(move || {
            for input in waiting.into_iter().filter_map(|chore| chore()) {
                let _ = answers.send(input);
            }
        });
        Self {
            speech: Speech::new(Helper::new(helper), inbox.clone(), calls.clone(), older.clone()),
            calls,
            calls_inbox: Some(calls_inbox),
            tabs: tabs.0,
            tabs_inbox: Some(tabs.1),
            older,
            images,
            search,
            agents: None,
            log,
            stenotab: stenotab.map(|(database, keys)| (StenoTab::new(database), keys)),
            guard: None,
            texts: None,
            again,
            gate,
            inbox,
            window,
            models,
            recording: None,
            answering: HashMap::new(),
            woken: None,
            places: Arc::default(),
            writing: Arc::new(AtomicU64::new(OUT)),
            is_recording: Arc::default(),
            field: String::new(),
            watch: None,
            stops_download: Arc::default(),
            downloads: None,
            chores,
        }
    }

    fn texts(&mut self) -> Option<Arc<Texts>> {
        if self.texts.is_none() {
            match Texts::new(self.models.clone()) {
                Ok(texts) => self.texts = Some(Arc::new(texts)),
                Err(error) => Log::to(self.log.clone()).write(&format!("no text model can run: {error}")),
            }
        }
        self.texts.clone()
    }

    /// Does something that waits for another app or the network. What it gives comes back as input.
    fn aside(&self, work: impl FnOnce() -> Input + Send + 'static) {
        let inbox = self.inbox.clone();
        thread::spawn(move || inbox.send(work()));
    }
}

/// Runs this once the thread `before` it has ended, because two downloads would write in the same file.
fn after(before: Option<thread::JoinHandle<()>>, work: impl FnOnce() + Send + 'static) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        // When that one broke, the file is still checked before anybody uses it.
        let _ = before.map(thread::JoinHandle::join);
        work();
    })
}

/// The text beside a cursor, as far as the app tells.
fn around(destination: &Destination) -> Around {
    destination.around().map(|around| Around { before: around.before, after: around.after }).unwrap_or_default()
}

/// Lets a text wait until the key of the next dictation is up, and stops it when Escape comes.
struct MayWrite {
    id: Id,
    writing: Arc<AtomicU64>,
    is_recording: Arc<AtomicBool>,
    /// When somebody last held the key to talk.
    recorded: Mutex<Instant>,
    /// When the text went out. From then on it is out as far as the owner knows, also when the app refuses it and it is
    /// pasted instead.
    out: OnceLock<Instant>,
    inbox: Sender<Input>,
}

impl Permit for MayWrite {
    fn is_wanted(&self) -> bool {
        self.out.get().is_some() || self.writing.load(Ordering::SeqCst) == self.id
    }

    fn waits(&self) -> bool {
        if let Some(out) = self.out.get() {
            return out.elapsed() < LET_GO;
        }
        let mut recorded = self.recorded.lock().expect("no panic inside");
        if self.is_recording.load(Ordering::SeqCst) {
            *recorded = Instant::now();
        }
        recorded.elapsed() < LET_GO
    }

    fn goes(&self) -> bool {
        if self.out.get().is_some() {
            return true;
        }
        let is_wanted = self.writing.compare_exchange(self.id, OUT, Ordering::SeqCst, Ordering::SeqCst).is_ok();
        if is_wanted {
            let _ = self.out.set(Instant::now());
            let _ = self.inbox.send(Input::Writing { id: self.id });
        }
        is_wanted
    }
}

/// Says that a recording is over, once the last sound came out and its callback goes away.
struct Ended(Sender<Input>, Id);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.send(Input::Stopped(self.1));
    }
}

/// How many bytes of this are still to come.
fn needed(package: Package, folder: &Path) -> u64 {
    let have = |path: PathBuf| path.metadata().map_or(0, |file| file.len());
    let left =
        |file: &ModelFile| file.bytes.saturating_sub(have(folder.join(file.name())).max(have(file.part(folder))));
    package.files().map(left).sum()
}

/// How many bytes macOS can make free in this folder for something that the owner asked for. It clears its own caches then.
/// A disk that doesn't know gives what is free right now.
fn free_room(folder: &Path) -> Option<u64> {
    let existing = folder.ancestors().find(|folder| folder.exists())?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(existing.to_str()?));
    let mut value = None;
    let key = unsafe { NSURLVolumeAvailableCapacityForImportantUsageKey };
    let found = unsafe { url.getResourceValue_forKey_error(&mut value, key) };
    let important = found.ok().and(value).and_then(|value| value.downcast::<NSNumber>().ok());
    let important = important.map_or(0, |number| number.unsignedLongLongValue());
    let path = CString::new(existing.to_str()?).ok()?;
    let mut now: libc::statfs = unsafe { std::mem::zeroed() };
    let is_known = unsafe { libc::statfs(path.as_ptr(), &mut now) } == 0;
    let now = if is_known { now.f_bavail * u64::from(now.f_bsize) } else { 0 };
    Some(important.max(now)).filter(|free| *free > 0)
}

impl World for Mac {
    fn front_app(&mut self) -> Option<AppRule> {
        front_app()
    }

    fn record(&mut self, id: Id) -> Result<(), Error> {
        let ended = Ended(self.inbox.clone(), id);
        // Before the first word of it can be in a Call as well.
        self.gate.dictates(true);
        let started = Recording::start(None, move |event| drop(ended.0.send(Input::Sound(ended.1, event))));
        self.recording = Some(started.inspect_err(|_| self.gate.dictates(false))?);
        self.is_recording.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn key_is_known(&mut self) {
        self.gate.key_is_known();
    }

    fn stop_recording(&mut self) {
        if self.recording.take().is_some() {
            self.gate.dictates(false);
        }
        self.is_recording.store(false, Ordering::SeqCst);
    }

    fn load_speech(&mut self, model: &Path) {
        self.speech.load(model);
    }

    fn unload_speech(&mut self) {
        self.speech.unload();
    }

    fn listen(&mut self, id: Id, model: &Path, from: u64) {
        self.speech.listen(id, model, from);
    }

    fn hear(&mut self, id: Id, samples: &[f32]) {
        self.speech.hear(id, samples);
    }

    fn finish_live(&mut self, id: Id) {
        self.speech.finish_live(id);
    }

    fn stop_live(&mut self, id: Id) {
        self.speech.stop_live(id);
    }

    fn transcribe(&mut self, id: Id, piece: usize, model: &Path, terms: Vec<String>, samples: &[f32]) {
        self.speech.transcribe(id, piece, model, terms, samples);
    }

    fn speech(&mut self, event: steno_speech::Event) -> Vec<Input> {
        self.speech.input(event)
    }

    fn language(&mut self, text: &str) -> Option<String> {
        language(text)
    }

    fn clean(&mut self, ask: u64, prompt: String) {
        let inbox = self.inbox.clone();
        self.woken = Some(Instant::now());
        let answer = apple_model::ask(INSTRUCTIONS, &prompt, move |answer| {
            let _ = inbox.send(Input::Cleaned { ask, answer });
        });
        self.answering.insert(ask, answer);
    }

    fn stop_cleaning(&mut self, ask: u64) {
        self.answering.remove(&ask);
    }

    fn wake_cleaner(&mut self) {
        if self.woken.is_some_and(|woken| woken.elapsed() < AWAKE) {
            return;
        }
        self.woken = Some(Instant::now());
        self.aside(|| {
            let state = apple_model::state();
            if state == apple_model::State::Ready {
                apple_model::wake(INSTRUCTIONS);
            }
            Input::Cleaner(state)
        });
    }

    fn find_place(&mut self, id: Id) {
        let places = self.places.clone();
        self.aside(move || {
            let place = Destination::at_cursor().map_err(why).map(|destination| {
                let around = around(&destination);
                let mut places = places.lock().expect("no panic inside");
                // Far fewer dictations than this are on their way at once, so the older ones were thrown away.
                places.retain(|other, _| other + 16 > id);
                places.insert(id, destination);
                around
            });
            Input::Place { id, place }
        });
    }

    fn write(&mut self, id: Id, text: String) {
        let destination = self.places.lock().expect("no panic inside").remove(&id);
        self.field = destination.as_ref().map(Destination::field).unwrap_or_default();
        self.writing.store(id, Ordering::SeqCst);
        let permit = MayWrite {
            id,
            writing: self.writing.clone(),
            is_recording: self.is_recording.clone(),
            recorded: Mutex::new(Instant::now()),
            out: OnceLock::new(),
            inbox: self.inbox.clone(),
        };
        let (places, inbox) = (self.places.clone(), self.inbox.clone());
        self.aside(move || {
            let Some(destination) = destination else { return Input::Written { id, result: Err(Why::Refused) } };
            let trace = destination.trace(&text);
            let result = match destination.insert_if(&text, &permit) {
                Insertion::Confirmed => Ok(()),
                Insertion::Uncertain => Err(Why::Unsure),
                Insertion::Refused(refusal) => Err(why(refusal)),
            };
            if let Some(trace) = trace.filter(|_| matches!(result, Ok(()) | Err(Why::Unsure))) {
                let mut places = places.lock().expect("no panic inside");
                for (id, next) in places.iter_mut().filter(|(next, _)| **next > id) {
                    if next.follow(&trace) {
                        let _ = inbox.send(Input::Place { id: *id, place: Ok(around(next)) });
                    }
                }
            }
            Input::Written { id, result }
        });
    }

    fn stop_writing(&mut self, id: Id) -> bool {
        self.writing.compare_exchange(id, OUT, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }

    fn watch_field(&mut self, id: Id) {
        let (inbox, field) = (self.inbox.clone(), self.field.clone());
        self.watch = Some(FieldWatch::new(
            |_| true,
            move || {
                let around = Destination::at_cursor().and_then(|destination| destination.around()).ok();
                let around = around.filter(|around| around.field == field);
                let text = around.map(|around| around.before + &around.selected + &around.after);
                let _ = inbox.send(Input::Field { id, text });
            },
        ));
    }

    fn stop_watching(&mut self) {
        self.watch = None;
    }

    fn download(&mut self, number: u64, package: Package, folder: PathBuf) {
        self.stop_download();
        let stop = Arc::new(AtomicBool::new(false));
        self.stops_download = stop.clone();
        let (inbox, before) = (self.inbox.clone(), self.downloads.take());
        self.downloads = Some(after(before, move || {
            let send = |progress| drop(inbox.send(Input::Download { number, package, progress }));
            let (needs, free) = (needed(package, &folder), free_room(&folder));
            if free.is_some_and(|free| free < needs + SPARE) {
                let reason = format!("it needs {needs} bytes, and there are {free:?}");
                return send(Progress::Failed(NotThere::NoRoom(free.unwrap_or_default()), reason));
            }
            let (mut done, mut told) = (0, Instant::now());
            for file in package.files() {
                let progress = |bytes| {
                    if told.elapsed() > Duration::from_millis(200) {
                        told = Instant::now();
                        send(Progress::Bytes(done + bytes));
                    }
                    if stop.load(Ordering::Relaxed) { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
                };
                if let Err(error) = download(file, &folder, progress) {
                    if matches!(error, steno_speech::Error::Stopped) {
                        // The owner doesn't want it, so it takes no room either.
                        let _ = fs::remove_file(file.part(&folder));
                    }
                    return send(Progress::Failed(NotThere::BrokeOff, error.to_string()));
                }
                done += file.bytes;
            }
            send(Progress::Done);
        }));
    }

    fn stop_download(&mut self) {
        self.stops_download.store(true, Ordering::Relaxed);
    }

    fn start_calls(&mut self, store: Store, settings: calls::Settings) {
        self.search.read_from(store.share().ok());
        let Some(texts) = self.texts() else { return };
        let Some(inbox) = self.calls_inbox.take() else { return };
        *self.older.lock().expect("no panic inside") = store.share().ok().map(|store| (store, CallId(0), None));
        self.images.read_from(store.share().ok());
        let links = Links {
            inbox: self.calls.clone(),
            engine: self.inbox.clone(),
            window: self.window.clone(),
            models: self.models.clone(),
            speech: self.speech.client.clone(),
            texts,
            older: self.older.clone(),
            log: Log::to(self.log.clone()),
        };
        let log = Log::to(self.log.clone());
        let parts = calls::mac::Mac::new(links, settings.speech.clone(), settings.servers.clone());
        let gate = self.gate.clone();
        thread::spawn(move || Calls::new(parts, store, settings, log, gate).run(&inbox));
        let inbox = self.inbox.clone();
        thread::spawn(move || {
            let mut last = None;
            loop {
                let apps = call_apps();
                if last.as_ref() != Some(&apps) {
                    last = Some(apps.clone());
                    if inbox.send(Input::CallApps(apps)).is_err() {
                        return;
                    }
                }
                thread::sleep(LOOK);
            }
        });
    }

    fn tell_calls(&mut self, input: calls::Input) {
        let _ = self.calls.send(input);
    }

    fn start_tabs(&mut self, store: Store, settings: tab::Settings) {
        let (Some(texts), Some(inbox)) = (self.texts(), self.tabs_inbox.take()) else { return };
        let links = tab::mac::Links {
            inbox: self.tabs.clone(),
            engine: self.inbox.clone(),
            texts,
            is_driven: crate::is_driven(),
        };
        let (servers, log) = (settings.servers.clone(), self.log.clone());
        thread::spawn(move || {
            let parts = tab::mac::Mac::new(links, servers, Log::to(log.clone()));
            Tabs::new(parts, store, settings, Log::to(log)).run(&inbox);
        });
    }

    fn tell_tabs(&mut self, input: tab::Input) {
        let _ = self.tabs.send(input);
    }

    fn look_for_stenotab(&mut self, since: SystemTime, after: i64) {
        let Some((stenotab, _)) = self.stenotab.clone() else { return };
        let log = Log::to(self.log.clone());
        self.later(Box::new(move || match stenotab.count(since, after) {
            Ok((count, _)) => Some(Input::OldWritingFound(count)),
            Err(error) => {
                log.write(&format!("the history of StenoTab can't be counted: {error}"));
                None
            }
        }));
    }

    fn read_stenotab(&mut self, import: u64, since: SystemTime) {
        let Some((stenotab, keys)) = self.stenotab.clone() else { return };
        let inbox = self.inbox.clone();
        // On a thread of its own, or a question of macOS that nobody answers would hold up all other chores.
        thread::spawn(move || drop(inbox.send(Input::OldWriting(import, stenotab.read(&*keys, since)))));
    }

    fn start_agents(&mut self, store: Store, settings: agents::Settings) {
        let socket = self.log.with_file_name(steno_mcp::SOCKET);
        self.agents = Some(Agents::new(store, socket, self.calls.clone(), Log::to(self.log.clone()), settings));
    }

    fn tell_agents(&mut self, settings: agents::Settings) {
        self.agents.iter_mut().for_each(|agents| agents.set(settings.clone()));
    }

    fn guard(&mut self, is_on: bool) {
        if !is_on {
            return self.guard.take().into_iter().for_each(Guard::end);
        }
        if self.guard.is_none() {
            // The Call itself doesn't need it.
            self.guard = Guard::start(self.again).unwrap_or_else(|error| {
                Log::to(self.log.clone()).write(&format!("nothing opens Steno again after a crash: {error}"));
                None
            });
        }
    }

    fn has_t3_code(&self) -> bool {
        crate::t3_code::is_there()
    }

    fn countries(&self) -> Vec<String> {
        let languages = NSLocale::preferredLanguages();
        let codes = languages.iter().filter_map(|code| Some(code.to_string().rsplit_once('-')?.1.to_owned()));
        let here = NSLocale::currentLocale().regionCode().map(|code| code.to_string());
        let mut codes: Vec<String> = here.into_iter().chain(codes).collect();
        codes.sort_unstable();
        codes.dedup();
        codes
    }

    fn ask_for(&mut self, permission: Permission) {
        match permission {
            Permission::Microphone if Permissions::now().microphone == Microphone::NotAsked => {
                permissions::ask_for_microphone();
            }
            Permission::Microphone => Pane::Microphone.open(),
            Permission::AppSound if Permissions::now().app_sound == AppSound::NotAsked => {
                permissions::ask_for_app_sound();
            }
            Permission::AppSound => Pane::AppSound.open(),
            Permission::Screen if permissions::ask_for_screen() => {}
            Permission::Screen => Pane::Screen.open(),
            _ => Pane::Control.open(),
        }
    }

    fn launch_at_login(&mut self, is_on: bool) {
        launch_at_login(is_on);
    }

    fn later(&mut self, chore: Chore) {
        let _ = self.chores.send(chore);
    }

    fn show(&mut self, update: Update) {
        let _ = self.window.unbounded_send(update);
    }
}

/// The app in front, unless that is Steno.
pub fn front_app() -> Option<AppRule> {
    let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    if app.processIdentifier() == std::process::id() as i32 {
        return None;
    }
    Some(AppRule {
        id: app.bundleIdentifier()?.to_string(),
        name: app.localizedName()?.to_string(),
        path: app.bundleURL().and_then(|url| url.path()).map(|path| path.to_string()).unwrap_or_default(),
        set: Default::default(),
    })
}

/// The open apps that a Call can hear, the likeliest first.
fn call_apps() -> Vec<CallApp> {
    let mut apps = steno_mac::call::apps();
    apps.retain(|app| !app.id.starts_with("cx.mia.steno"));
    apps.sort_by_key(|app| std::cmp::Reverse(app.sound));
    apps.truncate(MOST_APPS);
    let app =
        |app: steno_mac::call::App| CallApp { is_in_call: app.sound == Sound::InCall, id: app.id, name: app.name };
    apps.into_iter().map(app).collect()
}

/// What a refusal means to the owner.
fn why(refusal: Refusal) -> Why {
    match refusal {
        Refusal::NoApp | Refusal::NoField => Why::NoField,
        Refusal::NoPermission => Why::NoPermission,
        Refusal::Password => Why::Password,
        Refusal::AppChanged | Refusal::FieldChanged | Refusal::SelectionChanged | Refusal::TextChanged => Why::Moved,
        Refusal::KeysHeld => Why::KeysHeld,
        // Nobody hears about a text that was stopped.
        Refusal::NoKeys | Refusal::NoClipboard | Refusal::Stopped => Why::Refused,
    }
}

#[link(name = "NaturalLanguage", kind = "framework")]
unsafe extern "C" {}

/// What the owner speaks, the likeliest first, for a speech model that has to be told.
pub fn languages() -> Vec<String> {
    NSLocale::preferredLanguages().iter().map(|language| language.to_string()).collect()
}

/// The language that most of this text is in, by its English name.
pub fn language(text: &str) -> Option<String> {
    let text = NSString::from_str(text);
    // SAFETY: Apple documents this class method, which takes a text and gives a text or nothing.
    let code: Option<Retained<NSString>> =
        unsafe { msg_send![class!(NLLanguageRecognizer), dominantLanguageForString: &*text] };
    let english = NSLocale::localeWithLocaleIdentifier(&NSString::from_str("en"));
    english.localizedStringForLanguageCode(&*code?).map(|name| name.to_string())
}

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

/// macOS shows Steno in Login Items, where the owner can turn it off too. Only an app in a bundle can do this.
fn launch_at_login(is_on: bool) {
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
        return;
    }
    // SAFETY: Apple documents these methods. The error may be left out, and the answer is a yes or no.
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(SMAppService), mainAppService];
        let none = std::ptr::null_mut::<*mut AnyObject>();
        let _: bool = if is_on {
            msg_send![&*app, registerAndReturnError: none]
        } else {
            msg_send![&*app, unregisterAndReturnError: none]
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_of_a_piece_has_an_english_name() {
        assert_eq!(language("Wij hebben gisteren vastgesteld dat de planning niet klopt.").as_deref(), Some("Dutch"));
        assert_eq!(language("That means we have to move the deadline.").as_deref(), Some("English"));
    }

    /// The app can refuse a dictated text at the last moment. It is pasted then, whatever happened meanwhile.
    #[test]
    fn a_text_that_went_out_isnt_stopped_any_more() {
        let (inbox, heard) = channel();
        let writing = Arc::new(AtomicU64::new(7));
        let permit = |id| MayWrite {
            id,
            writing: writing.clone(),
            is_recording: Arc::default(),
            recorded: Mutex::new(Instant::now()),
            out: OnceLock::new(),
            inbox: inbox.clone(),
        };
        let (first, other) = (permit(7), permit(8));
        assert!(first.is_wanted() && first.goes() && !other.goes());
        writing.store(9, Ordering::SeqCst);
        first.is_recording.store(true, Ordering::SeqCst);
        assert!(first.is_wanted() && first.waits() && first.goes());
        assert_eq!(heard.try_iter().count(), 1, "the bar hears it once");
    }

    #[test]
    fn a_download_waits_until_the_one_before_it_has_ended() {
        let (sender, order) = channel();
        let (first, second) = (sender.clone(), sender);
        let before = after(None, move || {
            thread::sleep(Duration::from_millis(100));
            first.send(1).unwrap();
        });
        after(Some(before), move || second.send(2).unwrap()).join().unwrap();
        assert_eq!(order.iter().collect::<Vec<_>>(), [1, 2]);
    }
}
