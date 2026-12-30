//! The real fields, screen, keys and model for Tab.
//!
//! The grey text and the keys belong to the main thread. What they need is in [`SCREEN`], and only that thread uses it.
use super::{
    Input, Update,
    eyes::{Eyes, Fields},
    parts::{KeyPress, Parts, Rules},
};
use crate::{
    calls,
    engine::{self, Log},
    state::AppRule,
    texts::{Local, Texts},
};
use dispatch2::{DispatchQueue, run_on_main};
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
        mpsc::{Sender, channel},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use steno_mac::{
    App, Around, Destination, FieldWatch, Insertion, Press, Refusal, Shortcut, Shortcuts, Suggestion, WebCursor,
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
const RIVAL: &str = "cx.mia.stenotab";

thread_local! {
    static SCREEN: RefCell<Option<Screen>> = const { RefCell::new(None) };
}

struct Screen {
    suggestion: Suggestion,
    /// Makes a browser say where its cursor is.
    web: Option<(App, WebCursor)>,
    inbox: Sender<Input>,
}

/// Runs this on the main thread, soon. Without a screen, such as in a test, nothing happens.
fn on_screen(work: impl FnOnce(&mut Screen) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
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
        // Soon, and not now: turning a key off reports its release from inside the call that turned it off.
        on_screen(move |screen| {
            if let Some(taken) = screen.suggestion.pressed(shortcut, press) {
                let _ = screen.inbox.send(Input::Pressed(KeyPress { take: taken.take, real: Some(taken) }));
            }
        });
    }
    is_ours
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

    fn read(&self, field: &Destination) -> Option<Around> {
        field.around()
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
    /// Shared with the main thread, which knows whether the suggestion really shows.
    watch: Arc<Mutex<Option<FieldWatch>>>,
    writer: Sender<(String, String, KeyPress)>,
    pub thinker: Thinker,
}

impl Mac {
    pub fn new(links: Links, servers: Vec<String>, log: Log) -> Self {
        let eyes = Arc::new(Eyes::new(Apps));
        let (writer, texts) = channel();
        let (inbox, for_writer) = (links.inbox.clone(), eyes.clone());
        // One after another, so that two words never change places.
        thread::spawn(move || {
            for (text, field, key) in texts {
                let (text, field): (String, String) = (text, field);
                let result = write(&for_writer, &text, &field);
                let _ = inbox.send(Input::Written { result, key });
            }
        });
        let thinker = Thinker::new(links.texts.clone(), servers, log, links.inbox.clone());
        Self { links, eyes, watch: Arc::default(), writer, thinker }
    }
}

fn write(eyes: &Eyes<Apps>, text: &str, field: &str) -> Insertion {
    let place = match Destination::at_cursor() {
        Ok(place) => place,
        Err(refusal) => return Insertion::Refused(refusal),
    };
    if place.field() != field || !eyes.may_see(&place.app().id) {
        return Insertion::Refused(Refusal::FieldChanged);
    }
    place.insert(text)
}

fn seconds() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

fn look(eyes: &Eyes<Apps>, inbox: &Sender<Input>) {
    // One at a time, or an older text could come after a newer one.
    let _turn = eyes.turn.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(seen) = eyes.look() {
        let _ = inbox.send(Input::Seen(seen));
    }
}

impl Parts for Mac {
    fn time(&self) -> f64 {
        seconds()
    }

    fn follow(&mut self, rules: Option<Rules>) {
        let is_on = rules.is_some() && !self.links.is_driven;
        self.eyes.allow(rules.filter(|_| is_on));
        let mut watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        if !is_on {
            *watch = None;
            on_screen(|screen| screen.web = None);
        } else if watch.is_none() {
            let (eyes, for_front, inbox) = (self.eyes.clone(), self.eyes.clone(), self.links.inbox.clone());
            // An app that the owner keeps out isn't even asked to say when something changes in it.
            let front = move || App::in_front().filter(|app| for_front.may_see(&app.id));
            *watch = Some(FieldWatch::with_front_app(front, move || look(&eyes, &inbox)));
        }
        drop(watch);
        self.look();
    }

    fn look(&mut self) {
        let (eyes, inbox) = (self.eyes.clone(), self.links.inbox.clone());
        // An app can take its time to answer.
        thread::spawn(move || look(&eyes, &inbox));
    }

    fn show(&mut self, text: Option<(String, Box<Around>)>) {
        let watch = self.watch.clone();
        let app = text.is_some().then(App::in_front).flatten();
        on_screen(move |screen| {
            let is_shown = match &text {
                Some((text, around)) => screen.show(text, around, app),
                None => {
                    screen.suggestion.hide();
                    false
                }
            };
            if let Some(watch) = &*watch.lock().unwrap_or_else(PoisonError::into_inner) {
                watch.set_shown(is_shown);
            }
        });
    }

    fn write(&mut self, text: String, field: String, key: KeyPress) {
        let _ = self.writer.send((text, field, key));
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

    fn clipboard(&mut self) -> Option<String> {
        run_on_main(|_| {
            let board = NSPasteboard::generalPasteboard();
            let behaviour = board.respondsToSelector(sel!(accessBehavior)).then(|| board.accessBehavior());
            let types = board.types()?;
            let types: Vec<_> = types.iter().map(|name| name.to_string()).collect();
            // SAFETY: a constant of AppKit.
            let text = unsafe { NSPasteboardTypeString };
            is_open(behaviour, &types).then(|| board.stringForType(text)).flatten().map(|text| text.to_string())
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

/// Whether Steno may read the clipboard: macOS doesn't have to ask the owner, and no password manager marked it.
fn is_open(behaviour: Option<NSPasteboardAccessBehavior>, types: &[String]) -> bool {
    const PRIVATE: [&str; 3] =
        ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType", "com.agilebits.onepassword"];
    // An older macOS never asks.
    behaviour.is_none_or(|it| it == NSPasteboardAccessBehavior::AlwaysAllow)
        && !types.iter().any(|name| PRIVATE.contains(&name.as_str()))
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

    #[test]
    fn a_clipboard_with_a_password_or_a_question_stays_closed() {
        use NSPasteboardAccessBehavior as Behaviour;
        let text = || vec!["public.utf8-plain-text".to_owned()];
        assert!(is_open(None, &text()) && is_open(Some(Behaviour::AlwaysAllow), &text()));
        for asks in [Behaviour::Default, Behaviour::Ask, Behaviour::AlwaysDeny] {
            assert!(!is_open(Some(asks), &text()), "macOS would ask the owner");
        }
        let hidden = [text(), vec!["org.nspasteboard.ConcealedType".into()]].concat();
        assert!(!is_open(Some(Behaviour::AlwaysAllow), &hidden));
    }
}
