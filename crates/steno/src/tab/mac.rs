//! The real fields, screen, keys and model for Tab.
//!
//! The grey text and the keys belong to the main thread. What they need is in [`SCREEN`], and only that thread uses it.
use super::{
    Input, Update,
    eyes::{Eyes, Fields},
    parts::{Closed, KeyPress, Parts, Pressed, Rules},
};
use crate::{
    calls,
    engine::{self, Log},
    state::AppRule,
    texts::{Local, Texts},
};
use dispatch2::{DispatchQueue, DispatchTime, run_on_main};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{
    NSPasteboard, NSPasteboardAccessBehavior, NSPasteboardTypeString, NSRunningApplication, NSSpellChecker,
};
use objc2_foundation::{NSObjectProtocol, NSRange, NSString};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{Sender, SyncSender, sync_channel},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use steno_mac::{
    App, Around, Destination, FieldWatch, Line, Permit, Press, Refusal, Shortcut, Shortcuts, Suggestion, WebCursor,
};
use steno_text::{Event, Prompt, Request};
use tokio::task::AbortHandle;

/// The keys that the owner's hands know from StenoTab.
pub const WORD: &str = "Tab";
pub const ALL: &str = "alt+Tab";
/// How much text the model has to hold: the longest prompt, with room for the answer.
const CONTEXT: u32 = 4_096;
/// Without a letter for this long, the model leaves memory. It takes about a second to come back.
const IDLE: Duration = Duration::from_secs(20 * 60);
/// More words of the dictionary say nothing more about a half word.
const MOST_WORDS: isize = 24;
/// An Engine that doesn't take a key within this time is stuck, and then the app gets it.
const TAKEN: Duration = Duration::from_millis(500);
/// How long the owner gets to let go of Option before a browser gets the text.
const LET_GO: Duration = Duration::from_secs(2);
const RIVAL: &str = "cx.mia.stenotab";

thread_local! {
    static SCREEN: RefCell<Option<Screen>> = const { RefCell::new(None) };
    /// The number and the text of the suggestion that shows. A key looks here at the very moment that it is pressed, when
    /// the screen can be busy.
    static SHOWN: RefCell<(u64, String)> = const { RefCell::new((0, String::new())) };
}

struct Screen {
    suggestion: Suggestion,
    /// Makes a browser say where its cursor is.
    web: Option<(App, WebCursor)>,
    inbox: Sender<Input>,
}

/// Runs this on the main thread, soon. Without a screen, such as in a test, nothing happens.
fn on_screen(work: impl FnOnce(&mut Screen) + Send + 'static) {
    on_screen_after(Duration::ZERO, work);
}

fn on_screen_after(time: Duration, work: impl FnOnce(&mut Screen) + Send + 'static) {
    let at = DispatchTime::try_from(time).expect("a short time");
    let _ = DispatchQueue::main().after(at, move || {
        SCREEN.with_borrow_mut(|screen| {
            if let Some(screen) = screen {
                work(screen);
            }
        })
    });
}

/// Gives Tab the grey text and its two keys. The keys are Steno's only while a suggestion shows.
pub fn open_screen(shortcuts: Rc<Shortcuts>, inbox: Sender<Input>, mtm: MainThreadMarker) {
    let [all, word] = [ALL, WORD].map(|keys| keys.parse().expect("a shortcut"));
    let suggestion = Suggestion::new(shortcuts, all, word, mtm);
    SCREEN.set(Some(Screen { suggestion, web: None, inbox }));
}

/// Hears a press of a shortcut on the main thread. Says whether it was one of Tab's.
pub fn hear_key(shortcut: Shortcut, press: Press) -> bool {
    let is_ours = [ALL, WORD].iter().any(|keys| keys.parse().is_ok_and(|ours: Shortcut| ours == shortcut));
    if is_ours {
        let (number, text) = SHOWN.with_borrow(Clone::clone);
        // Soon, and not now: turning a key off reports its release from inside the call that turned it off.
        on_screen(move |screen| {
            if let Some(taken) = screen.suggestion.pressed(shortcut, press) {
                let key = KeyPress { take: taken.take, number, text, real: Some(taken) };
                let (pressed, time) = deliver(&screen.inbox, key);
                on_screen_after(time, move |screen| {
                    if let Some(taken) = pressed.take().and_then(|key| key.real) {
                        screen.suggestion.hide();
                        screen.suggestion.give_back(taken);
                    }
                });
            }
        });
    }
    is_ours
}

/// Gives a key to the Engine of Tab, and says how long that has to take it.
fn deliver(inbox: &Sender<Input>, key: KeyPress) -> (Pressed, Duration) {
    let pressed = Pressed::new(key);
    let is_there = inbox.send(Input::Pressed(pressed.clone())).is_ok();
    (pressed, if is_there { TAKEN } else { Duration::ZERO })
}

/// The fields of the apps on this Mac.
pub struct Apps;

impl Fields for Apps {
    type Field = Destination;

    fn front(&self) -> Option<AppRule> {
        engine::mac::front_app()
    }

    fn find(&self) -> Result<Destination, Refusal> {
        Destination::at_cursor()
    }

    fn app_of(&self, field: &Destination) -> App {
        field.app().clone()
    }

    fn read(&self, field: &mut Destination) -> Result<Around, Refusal> {
        let around = field.around()?;
        field.only_beside(&around);
        Ok(around)
    }

    fn name(&self, field: &Destination) -> String {
        field.field()
    }

    fn is_private(&self, field: &Destination) -> bool {
        field.is_private()
    }

    fn read_window(&self, field: &Destination) -> Result<Vec<Line>, Refusal> {
        field.read_window()
    }
}

/// What the real Tab needs from the rest of the app.
pub struct Links {
    pub inbox: Sender<Input>,
    pub engine: Sender<engine::Input>,
    pub texts: Arc<Texts>,
    /// A script or a test runs the app on somebody's Mac. Then it follows nobody's cursor.
    pub is_driven: bool,
}

pub struct Mac {
    links: Links,
    eyes: Arc<Eyes<Apps>>,
    /// Wakes the one thread that reads fields. It holds one wish, because a look sees everything that came before it.
    reader: SyncSender<()>,
    /// The same for the one that reads the window around a field. Never two at a time, also while macOS asks the owner.
    window_reader: SyncSender<()>,
    /// Shared with the main thread, which knows whether the suggestion really shows.
    watch: Arc<Mutex<Option<FieldWatch>>>,
    /// Set once the write that is out was called off.
    is_off: Arc<AtomicBool>,
    pub thinker: Thinker,
}

impl Mac {
    pub fn new(links: Links, servers: Vec<String>, log: Log) -> Self {
        let eyes = Arc::new(Eyes::new(Apps));
        let (reader, wishes) = sync_channel(1);
        let (for_reader, inbox) = (eyes.clone(), links.inbox.clone());
        // An app can take its time to answer.
        thread::spawn(move || {
            for () in wishes {
                if let Some(seen) = for_reader.look() {
                    let _ = inbox.send(Input::Seen(seen));
                }
            }
        });
        let (window_reader, wishes) = sync_channel(1);
        let (for_windows, inbox) = (eyes.clone(), links.inbox.clone());
        thread::spawn(move || {
            for () in wishes {
                if let Some((field, lines)) = for_windows.look_around() {
                    let _ = inbox.send(Input::Window { field, lines });
                }
            }
        });
        let thinker = Thinker::new(links.texts.clone(), servers, log, links.inbox.clone());
        Self { links, eyes, reader, window_reader, watch: Arc::default(), is_off: Arc::default(), thinker }
    }
}

/// Lets one suggestion out, for as long as Tab may work in its app and nobody called it off.
struct MayWrite {
    is_off: Arc<AtomicBool>,
    eyes: Arc<Eyes<Apps>>,
    app: String,
    until: Instant,
}

impl Permit for MayWrite {
    fn is_wanted(&self) -> bool {
        !self.is_off.load(Ordering::SeqCst) && self.eyes.may_see(&self.app)
    }

    fn waits(&self) -> bool {
        Instant::now() < self.until
    }

    fn goes(&self) -> bool {
        self.is_wanted()
    }
}

fn seconds() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

impl Parts for Mac {
    type Place = Destination;

    fn time(&self) -> f64 {
        seconds()
    }

    fn follow(&mut self, rules: Option<Rules>) -> u64 {
        let is_on = rules.is_some() && !self.links.is_driven;
        let number = self.eyes.allow(rules.filter(|_| is_on));
        let mut watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        if !is_on {
            *watch = None;
            on_screen(|screen| screen.web = None);
        } else if watch.is_none() {
            let (eyes, reader) = (self.eyes.clone(), self.reader.clone());
            let may_hear = move |app: &App| eyes.may_see(&app.id);
            let on_change = move || {
                let _ = reader.try_send(());
            };
            *watch = Some(FieldWatch::new(may_hear, on_change));
        }
        drop(watch);
        self.look();
        number
    }

    fn look(&mut self) -> u64 {
        let number = self.eyes.next();
        // When one waits already, that one begins after this too.
        let _ = self.reader.try_send(());
        number
    }

    fn look_around(&mut self) {
        // When one waits already, that one looks at the field of then.
        let _ = self.window_reader.try_send(());
    }

    fn show(&mut self, text: Option<(String, Box<Around>)>, number: u64) {
        let watch = self.watch.clone();
        let app = text.is_some().then(App::in_front).flatten();
        if text.is_some() {
            on_screen_after(Suggestion::LASTS, |screen| screen.suggestion.expire());
        }
        on_screen(move |screen| {
            let is_shown = match &text {
                Some((text, around)) => screen.show(text, around, app),
                None => {
                    screen.suggestion.hide();
                    false
                }
            };
            SHOWN.set((number, text.filter(|_| is_shown).map(|(text, _)| text).unwrap_or_default()));
            if let Some(watch) = &*watch.lock().unwrap_or_else(PoisonError::into_inner) {
                watch.set_shown(is_shown);
            }
        });
    }

    fn write(&mut self, text: String, place: Destination, key: KeyPress) {
        let inbox = self.links.inbox.clone();
        // One of its own, so that nothing that comes later can bring it back.
        self.is_off = Arc::default();
        let (is_off, eyes, app) = (self.is_off.clone(), self.eyes.clone(), place.app().id.clone());
        thread::spawn(move || {
            let result = place.insert_if(&text, &MayWrite { is_off, eyes, app, until: Instant::now() + LET_GO });
            let _ = inbox.send(Input::Written { result, key });
        });
    }

    fn call_off(&mut self) {
        self.is_off.store(true, Ordering::SeqCst);
    }

    fn give_back(&mut self, key: KeyPress) {
        if let Some(taken) = key.real {
            on_screen(move |screen| screen.suggestion.give_back(taken));
        }
    }

    fn ask(&mut self, ask: u64, model: PathBuf, prompt: String, most: u32) {
        self.thinker.ask(ask, model, prompt, most);
    }

    fn stop(&mut self, ask: u64) {
        self.thinker.stop(ask);
    }

    fn unload(&mut self) {
        self.thinker.unload();
    }

    fn use_servers(&mut self, servers: Vec<String>) {
        self.thinker.use_servers(servers);
    }

    fn clipboard(&mut self) -> Result<Option<String>, Closed> {
        run_on_main(|_| {
            let board = NSPasteboard::generalPasteboard();
            let behaviour = board.respondsToSelector(sel!(accessBehavior)).then(|| board.accessBehavior());
            // An older macOS never asks.
            if behaviour.is_some_and(|behaviour| behaviour != NSPasteboardAccessBehavior::AlwaysAllow) {
                return Err(Closed);
            }
            Ok(unless_it_changes(
                || board.changeCount(),
                || {
                    let types =
                        board.types().map(|types| types.iter().map(|name| name.to_string()).collect::<Vec<_>>());
                    // SAFETY: a constant of AppKit.
                    let text = unsafe { NSPasteboardTypeString };
                    let is_private = types.is_none_or(|types| is_private(&types));
                    (!is_private).then(|| board.stringForType(text)).flatten().map(|text| text.to_string())
                },
            ))
        })
    }

    fn words(&mut self, half: String) {
        let inbox = self.links.inbox.clone();
        DispatchQueue::main().exec_async(move || {
            let words = dictionary(&half);
            let _ = inbox.send(Input::Words { half, words });
        });
    }

    fn is_short_of_memory(&self) -> bool {
        calls::mac::pressure() > calls::Pressure::None
    }

    fn has_rival(&self) -> bool {
        !NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(RIVAL)).is_empty()
    }

    fn tell(&mut self, update: Update) {
        let _ = self.links.engine.send(engine::Input::Tab(update));
    }
}

impl Screen {
    fn show(&mut self, text: &str, around: &Around, app: Option<App>) -> bool {
        if self.web.as_ref().is_some_and(|(open, _)| app.as_ref() != Some(open)) {
            self.web = None;
        }
        if let Some(app) = app.filter(|_| self.web.is_none() && around.is_web_page && around.caret.is_none()) {
            let cursor = WebCursor::of(&app);
            self.web = Some((app, cursor));
        }
        self.suggestion.show(text, around)
    }
}

/// What was read, when the count is the same before and after. Otherwise the marks can belong to one copy and the text to
/// the next, which can be a password.
fn unless_it_changes<T>(count: impl Fn() -> isize, read: impl FnOnce() -> Option<T>) -> Option<T> {
    let before = count();
    read().filter(|_| count() == before)
}

/// Whether a password manager marked what is on the clipboard.
fn is_private(types: &[String]) -> bool {
    const PRIVATE: [&str; 3] =
        ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType", "com.agilebits.onepassword"];
    types.iter().any(|name| PRIVATE.contains(&name.as_str()))
}

/// The words in the dictionary of the Mac that begin like this.
fn dictionary(half: &str) -> Vec<String> {
    let (checker, text) = (NSSpellChecker::sharedSpellChecker(), NSString::from_str(half));
    let all = NSRange::new(0, text.length());
    let words = checker.completionsForPartialWordRange_inString_language_inSpellDocumentWithTag(all, &text, None, 0);
    let is_longer = |word: &String| word.len() > half.len() && word.to_lowercase().starts_with(&half.to_lowercase());
    let words = words.iter().flat_map(|words| words.iter().map(|word| word.to_string()).collect::<Vec<_>>());
    words.filter(is_longer).take(MOST_WORDS as usize).collect()
}

/// Asks the model, on threads of its own.
pub struct Thinker {
    texts: Arc<Texts>,
    local: Local,
    asked: HashMap<u64, AbortHandle>,
    log: Arc<Log>,
    inbox: Sender<Input>,
}

impl Thinker {
    pub fn new(texts: Arc<Texts>, servers: Vec<String>, log: Log, inbox: Sender<Input>) -> Self {
        let local = Local::new(texts.clone(), CONTEXT, servers, IDLE);
        Self { texts, local, asked: HashMap::new(), log: Arc::new(log), inbox }
    }

    pub fn ask(&mut self, ask: u64, model: PathBuf, prompt: String, most: u32) {
        self.asked.retain(|_, asked| !asked.is_finished());
        let (local, inbox, log) = (self.local.clone(), self.inbox.clone(), self.log.clone());
        let work = self.texts.runtime.spawn(async move {
            match local.model(&model).await {
                Ok(model) => {
                    let mut reply = model.ask(Request { prompt: Prompt::Continue(prompt), max_tokens: most });
                    loop {
                        match reply.next().await {
                            Some(Event::Text(text)) => drop(inbox.send(Input::Answer { ask, piece: Some(text) })),
                            Some(Event::End(Err(error))) => {
                                log.write(&format!("the model for Tab gives no answer: {error}"));
                                break;
                            }
                            Some(Event::End(Ok(_))) | None => break,
                            Some(_) => {}
                        }
                    }
                }
                Err(error) => log.write(&format!("the model for Tab doesn't open: {error}")),
            }
            local.leave_later();
            let _ = inbox.send(Input::Answer { ask, piece: None });
        });
        self.asked.insert(ask, work.abort_handle());
    }

    /// The server hears that nobody listens any more, and stops at once.
    pub fn stop(&mut self, ask: u64) {
        if let Some(asked) = self.asked.remove(&ask) {
            asked.abort();
        }
    }

    pub fn unload(&mut self) {
        self.asked.drain().for_each(|(_, asked)| asked.abort());
        self.local.leave();
    }

    pub fn use_servers(&mut self, servers: Vec<String>) {
        self.unload();
        self.local = Local::new(self.texts.clone(), CONTEXT, servers, IDLE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::{cell::Cell, sync::mpsc::channel};
    use steno_mac::Take;

    /// The main thread takes a key back that the Engine of Tab didn't take, because it hangs or is gone.
    #[test]
    fn a_key_goes_to_exactly_one_place() {
        let (inbox, engine) = channel();
        let key = || KeyPress { take: Take::Word, number: 1, text: "word".into(), real: None };
        let (pressed, time) = deliver(&inbox, key());
        assert!(!time.is_zero() && pressed.take().is_some());
        // It wakes up too late.
        let Ok(Input::Pressed(late)) = engine.recv() else { panic!("no key") };
        assert!(late.take().is_none());
        let (pressed, _) = deliver(&inbox, key());
        let Ok(Input::Pressed(in_time)) = engine.recv() else { panic!("no key") };
        assert!(in_time.take().is_some() && pressed.take().is_none());
        drop(engine);
        let (pressed, time) = deliver(&inbox, key());
        assert!(time.is_zero() && pressed.take().is_some());
    }

    /// Turning Tab off and on again gives a new permission, and not the old one back.
    #[test]
    fn a_write_that_was_called_off_stays_off() {
        let eyes = Arc::new(Eyes::new(Apps));
        let rules = || Some(Rules { others: true, ..Rules::default() });
        eyes.allow(rules());
        let is_off = Arc::<AtomicBool>::default();
        let app = "com.apple.Notes".to_owned();
        let permit = MayWrite { is_off: is_off.clone(), eyes: eyes.clone(), app, until: Instant::now() + LET_GO };
        assert!(permit.is_wanted() && permit.goes());
        eyes.allow(None);
        assert!(!permit.is_wanted() && !permit.goes());
        is_off.store(true, Ordering::SeqCst);
        eyes.allow(rules());
        assert!(!permit.is_wanted() && !permit.goes());
    }

    #[test]
    fn a_copy_that_comes_while_the_clipboard_is_read_isnt_used() {
        let count = Cell::new(1);
        assert_eq!(unless_it_changes(|| count.get(), || Some("mine")), Some("mine"));
        let read = || {
            count.set(2);
            Some("hunter2")
        };
        assert_eq!(unless_it_changes(|| count.get(), read), None);
    }

    #[test]
    fn a_password_on_the_clipboard_stays_there() {
        let text = "public.utf8-plain-text".to_owned();
        assert!(!is_private(std::slice::from_ref(&text)));
        assert!(is_private(&[text, "org.nspasteboard.ConcealedType".into()]));
    }
}
