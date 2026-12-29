//! The real microphone, models and apps.
use super::{Chore, Input, Progress, Update, World, recovery::FIRST, speech::Speech};
use crate::state::{AppRule, Permission};
use futures::channel::mpsc::UnboundedSender;
use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSBundle, NSLocale, NSString};
use std::{
    collections::HashMap,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};
use steno_core::{
    clean::INSTRUCTIONS,
    talk::{Around, Id, Why},
};
use steno_mac::{
    Destination, Error, FieldWatch, Insertion, Refusal,
    apple_model::{self, Answering},
    microphone::Recording,
    permissions::{self, Microphone, Pane, Permissions},
};
use steno_speech::{Helper, ModelFile, download};

/// Apple's model stays ready about this long after an answer.
const AWAKE: Duration = Duration::from_secs(60);

pub struct Mac {
    inbox: Sender<Input>,
    window: UnboundedSender<Update>,
    models: PathBuf,
    speech: Speech,
    recording: Option<Recording>,
    /// What Apple's model answers now, for Talk and for a recovery.
    answering: HashMap<bool, (u64, Answering)>,
    woken: Option<Instant>,
    places: Arc<Mutex<HashMap<Id, Destination>>>,
    /// The field that was written to last, by the name that `steno-mac` gives it.
    field: Arc<Mutex<Option<String>>>,
    watch: Option<FieldWatch>,
    stops_download: Arc<AtomicBool>,
    chores: Sender<Chore>,
}

impl Mac {
    pub fn new(helper: PathBuf, models: PathBuf, inbox: Sender<Input>, window: UnboundedSender<Update>) -> Self {
        let (chores, waiting) = channel::<Chore>();
        let answers = inbox.clone();
        thread::spawn(move || {
            for input in waiting.into_iter().filter_map(|chore| chore()) {
                let _ = answers.send(input);
            }
        });
        Self {
            speech: Speech::new(Helper::new(helper), inbox.clone()),
            inbox,
            window,
            models,
            recording: None,
            answering: HashMap::new(),
            woken: None,
            places: Arc::default(),
            field: Arc::default(),
            watch: None,
            stops_download: Arc::default(),
            chores,
        }
    }

    /// Does something that waits for another app or the network. What it gives comes back as input.
    fn aside(&self, work: impl FnOnce() -> Input + Send + 'static) {
        let inbox = self.inbox.clone();
        thread::spawn(move || inbox.send(work()));
    }
}

/// Says that a recording is over, once the last sound came out and its callback goes away.
struct Ended(Sender<Input>, u32);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.send(Input::Stopped(self.1));
    }
}

impl World for Mac {
    fn front_app(&mut self) -> Option<AppRule> {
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

    fn record(&mut self, recording: u32) -> Result<(), Error> {
        let ended = Ended(self.inbox.clone(), recording);
        self.recording = Some(Recording::start(None, move |event| drop(ended.0.send(Input::Sound(event))))?);
        Ok(())
    }

    fn stop_recording(&mut self) {
        self.recording = None;
    }

    fn load_speech(&mut self, models: &Path) {
        self.speech.load(models);
    }

    fn unload_speech(&mut self) {
        self.speech.unload(&self.models);
    }

    fn listen(&mut self, models: &Path, from: u64) {
        self.speech.listen(models, from);
    }

    fn hear(&mut self, samples: &[f32]) {
        self.speech.hear(samples);
    }

    fn finish_live(&mut self) {
        self.speech.finish_live();
    }

    fn stop_live(&mut self) {
        self.speech.stop_live();
    }

    fn transcribe(&mut self, id: Id, piece: usize, models: &Path, terms: Vec<String>, samples: &[f32]) {
        self.speech.transcribe(id, piece, models, terms, samples);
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
        // Both ask for one thing at a time.
        self.answering.insert(ask >= FIRST, (ask, answer));
    }

    fn stop_cleaning(&mut self, ask: u64) {
        self.answering.retain(|_, (other, _)| *other != ask);
    }

    fn wake_cleaner(&mut self) {
        if self.woken.is_some_and(|woken| woken.elapsed() < AWAKE) {
            return;
        }
        self.woken = Some(Instant::now());
        self.aside(|| {
            let state = apple_model::state();
            if state == apple_model::State::Ready {
                let (done, waiting) = channel();
                let _answering = apple_model::ask(INSTRUCTIONS, "New piece:\nHello.", move |_| {
                    let _ = done.send(());
                });
                let _ = waiting.recv();
            }
            Input::Cleaner(state)
        });
    }

    fn find_place(&mut self, id: Id) {
        let (places, field) = (self.places.clone(), self.field.clone());
        self.aside(move || {
            let place = Destination::at_cursor().map_err(why).map(|destination| {
                let around = destination.around();
                *field.lock().expect("no panic inside") = around.as_ref().map(|around| around.field.clone());
                let mut places = places.lock().expect("no panic inside");
                // There is one dictation at a time, so an older one was thrown away.
                places.clear();
                places.insert(id, destination);
                around.map(|around| Around { before: around.before, after: around.after }).unwrap_or_default()
            });
            Input::Place { id, place }
        });
    }

    fn write(&mut self, id: Id, text: String) {
        let destination = self.places.lock().expect("no panic inside").remove(&id);
        self.aside(move || {
            let result = match destination.map(|destination| destination.insert(&text)) {
                Some(Insertion::Confirmed) => Ok(()),
                Some(Insertion::Uncertain) => Err(Why::Unsure),
                Some(Insertion::Refused(refusal)) => Err(why(refusal)),
                None => Err(Why::Refused),
            };
            Input::Written { id, result }
        });
    }

    fn watch_field(&mut self) {
        let (inbox, field) = (self.inbox.clone(), self.field.lock().expect("no panic inside").clone());
        self.watch = field.map(|field| {
            FieldWatch::new(move || {
                let around = Destination::at_cursor().ok().and_then(|destination| destination.around());
                let around = around.filter(|around| around.field == field);
                let text = around.map(|around| around.before + &around.selected + &around.after);
                let _ = inbox.send(Input::Field(text));
            })
        });
    }

    fn stop_watching(&mut self) {
        self.watch = None;
    }

    fn download(&mut self, files: &'static [ModelFile], folder: PathBuf, model: String) {
        self.stop_download();
        let stop = Arc::new(AtomicBool::new(false));
        self.stops_download = stop.clone();
        let inbox = self.inbox.clone();
        self.aside(move || {
            let (mut before, mut told) = (0, Instant::now());
            for file in files {
                let progress = |bytes| {
                    if told.elapsed() > Duration::from_millis(200) {
                        told = Instant::now();
                        let progress = Progress::Bytes(before + bytes);
                        let _ = inbox.send(Input::Download { model: model.clone(), progress });
                    }
                    if stop.load(Ordering::Relaxed) { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
                };
                if let Err(error) = download(file, &folder, progress) {
                    return Input::Download { model, progress: Progress::Failed(error.to_string()) };
                }
                before += file.bytes;
            }
            Input::Download { model, progress: Progress::Done }
        });
    }

    fn stop_download(&mut self) {
        self.stops_download.store(true, Ordering::Relaxed);
    }

    fn ask_for(&mut self, permission: Permission) {
        match permission {
            Permission::Microphone if Permissions::now().microphone == Microphone::NotAsked => {
                permissions::ask_for_microphone();
            }
            Permission::Microphone => Pane::Microphone.open(),
            Permission::AppSound => Pane::AppSound.open(),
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

/// What a refusal means to the owner.
fn why(refusal: Refusal) -> Why {
    match refusal {
        Refusal::NoApp | Refusal::NoField => Why::NoField,
        Refusal::NoPermission => Why::NoPermission,
        Refusal::Password => Why::Password,
        Refusal::AppChanged | Refusal::FieldChanged | Refusal::SelectionChanged => Why::Moved,
        Refusal::KeysHeld => Why::KeysHeld,
        Refusal::NoKeys | Refusal::NoClipboard => Why::Refused,
    }
}

#[link(name = "NaturalLanguage", kind = "framework")]
unsafe extern "C" {}

/// The language that most of this text is in, by its English name.
fn language(text: &str) -> Option<String> {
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
}
