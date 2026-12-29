//! The state behind the window and the menu, and everything that changes it.
use crate::{
    access::{self, App as FrontApp, Status}, ax::{self, Reply}, clipboard::Loan, insert::{self, Landing, Plan, Reason, Route, SAMPLE}, keys, log,
    notices::{self, Watch}, overlay::{self, Sight, Source, Switches, SUGGESTION}, results::{Accept, GreyText, Insertion, Notices, Pass, PassResults, Results},
};
use futures::{StreamExt, channel::mpsc};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::{Code, HotKey, Modifiers}};
use gpui_kit::*;
use objc2::rc::Retained;
use objc2_app_kit::NSPasteboard;
use std::{collections::BTreeMap, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};

/// Apps to try, with their bundle IDs. Only the installed ones get a row.
const APPS: [(&str, &str); 13] = [
    ("TextEdit", "com.apple.TextEdit"),
    ("Notes", "com.apple.Notes"),
    ("Mail", "com.apple.mail"),
    ("Safari", "com.apple.Safari"),
    ("Helium", "net.imput.helium"),
    ("Chrome", "com.google.Chrome"),
    ("Slack", "com.tinyspeck.slackmacgap"),
    ("Discord", "com.hnc.Discord"),
    ("VS Code", "com.microsoft.VSCode"),
    ("Terminal", "com.apple.Terminal"),
    ("Ghostty", "com.mitchellh.ghostty"),
    ("Claude", "com.anthropic.claudefordesktop"),
    ("T3 Code", "com.t3tools.t3code"),
];

/// How long some app gets to read the text after Command+V.
const READ: Duration = Duration::from_secs(3);
/// A clipboard manager may read first, so the text stays a little longer for the real app.
const AFTER_READ: Duration = Duration::from_secs(1);
/// How long the owner gets to let go of Option before Command+V goes out.
const LET_GO: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_millis(30);

pub enum Event {
    Status(Status),
    Key(u32, HotKeyState),
    Sight(Sight),
    Notices(String, usize, Vec<f64>),
    Menu(String),
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Setup,
    Apps,
    Clipboard,
    Tab,
}

pub struct Row {
    pub id: String,
    pub name: String,
    pub path: String,
}

struct Keys {
    manager: GlobalHotKeyManager,
    hold: HotKey,
    accept: HotKey,
}

pub struct Steno {
    pub status: Status,
    pub results: Results,
    pub rows: Vec<Row>,
    /// The page on screen, or `None` while the window is closed.
    pub page: Option<Page>,
    pub switches: Arc<Switches>,
    pub sight: Sight,
    pub accepts_with_tab: bool,
    pub tab_is_ours: bool,
    /// When the hold key went down, and the app in front at that moment.
    pub held: Option<(Instant, Option<FrontApp>)>,
    pub last_hold: Option<Duration>,
    pub key_error: Option<String>,
    /// The latest attempt: the app's name and a sentence about it.
    pub latest: Option<(String, Result<Insertion, String>)>,
    /// Text that did not get in and waits for Copy.
    pub kept: Option<&'static str>,
    pub busy: bool,
    pub(crate) saves: bool,
    listening: Arc<AtomicBool>,
    delays: BTreeMap<(Pass, String), Vec<f64>>,
    keys: Option<Keys>,
}

pub fn option_space() -> HotKey {
    HotKey::new(Some(Modifiers::ALT), Code::Space)
}

/// Sent when the window should open or come forward.
pub struct OpenWindow(pub Page);
impl EventEmitter<OpenWindow> for Steno {}

impl Steno {
    /// The state alone, with no keys and no look at other apps.
    pub fn new(results: Results) -> Self {
        let rows = APPS.iter().filter_map(|(name, id)| Some(Row { id: id.to_string(), name: name.to_string(), path: access::place_of(id)? })).collect();
        let switches = Switches { disabled: results.disabled.clone().into(), ..Default::default() };
        Self {
            status: Status::default(),
            results,
            rows,
            page: None,
            switches: Arc::new(switches),
            sight: Sight { app: None, answer: Err("off".into()) },
            accepts_with_tab: false,
            tab_is_ours: false,
            held: None,
            last_hold: None,
            key_error: None,
            latest: None,
            kept: None,
            busy: false,
            saves: false,
            listening: Arc::default(),
            delays: BTreeMap::new(),
            keys: None,
        }
    }

    /// Starts the keys and the threads that follow the app in front.
    pub fn start(&mut self, hold: HotKey, may_restart: bool, send: mpsc::UnboundedSender<Event>, mut events: mpsc::UnboundedReceiver<Event>, cx: &mut Context<Self>) {
        self.saves = true;
        self.results.macos = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersionString().to_string();
        match GlobalHotKeyManager::new().and_then(|manager| manager.register(hold).map(|()| manager)) {
            Ok(manager) => self.keys = Some(Keys { manager, hold, accept: HotKey::new(None, Code::Tab) }),
            Err(error) => self.key_error = Some(error.to_string()),
        }
        let key_events = send.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            let _ = key_events.unbounded_send(Event::Key(event.id, event.state));
        }));
        let ids: Vec<String> = self.rows.iter().map(|row| row.id.clone()).collect();
        let status = send.clone();
        std::thread::spawn(move || access::watch(ids, may_restart, status));
        let (listening, heard) = (self.listening.clone(), send.clone());
        std::thread::spawn(move || listen(&listening, &heard));
        overlay::start(Source::FrontApp(self.switches.clone(), send), cx);
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this.update(cx, |this, cx| this.handle(event, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn handle(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Status(status) => {
                if status.pass() != self.status.pass() {
                    log(&format!("permission: {}", status.pass().name()));
                }
                self.status = status;
            }
            Event::Key(id, state) => self.key(id, state, cx),
            Event::Sight(sight) => self.see(sight),
            Event::Notices(app, count, delays) => self.hear(app, count, delays),
            Event::Menu(id) => self.choose(&id, cx),
            Event::Restart => {
                log("restarting, because this process does not get the new permission");
                restart(cx);
            }
        }
        cx.notify();
    }

    pub fn pass(&self) -> Pass {
        self.status.pass()
    }

    pub fn here(&mut self) -> &mut PassResults {
        let pass = self.pass();
        self.results.passes.entry(pass).or_default()
    }

    pub fn save(&self) {
        if self.saves {
            self.results.save();
        }
    }

    pub fn show(&mut self, page: Option<Page>, cx: &mut Context<Self>) {
        self.page = page;
        self.listening.store(page == Some(Page::Tab), Ordering::Relaxed);
        cx.notify();
    }

    pub fn completions_are_on(&self) -> bool {
        self.switches.on.load(Ordering::Relaxed)
    }

    pub fn set_completions(&mut self, on: bool, cx: &mut Context<Self>) {
        self.switches.on.store(on, Ordering::Relaxed);
        if !on {
            self.sight.answer = Err("off".into());
            self.update_tab();
        }
        cx.notify();
    }

    pub fn set_accepts_with_tab(&mut self, on: bool, cx: &mut Context<Self>) {
        self.accepts_with_tab = on;
        if on {
            self.set_completions(true, cx);
        }
        self.update_tab();
        cx.notify();
    }

    pub fn is_disabled(&self, id: &str) -> bool {
        self.results.disabled.contains(id)
    }

    pub fn toggle_app(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.results.disabled.remove(id) {
            self.results.disabled.insert(id.into());
        }
        *self.switches.disabled.lock().expect("switches") = self.results.disabled.clone();
        self.save();
        cx.notify();
    }

    fn choose(&mut self, id: &str, cx: &mut Context<Self>) {
        match id {
            "completions" => self.set_completions(!self.completions_are_on(), cx),
            "app" => {
                if let Some(app) = self.status.front.clone() {
                    self.toggle_app(&app.id, cx);
                }
            }
            "permission" => cx.emit(OpenWindow(Page::Setup)),
            "settings" => cx.emit(OpenWindow(self.page.unwrap_or(Page::Setup))),
            "quit" => cx.quit(),
            _ => {}
        }
    }

    fn see(&mut self, sight: Sight) {
        if let (Ok(route), Some((pid, id))) = (&sight.answer, &sight.app) {
            let found = GreyText { found_by: route.to_string(), in_full_screen: ax::is_full_screen(*pid) };
            let app = self.here().apps.entry(id.clone()).or_default();
            // Keep the full-screen proof when she goes back to a normal window.
            if app.grey_text.as_ref().is_none_or(|old| *old != found && !old.in_full_screen) {
                app.grey_text = Some(found);
                self.save();
            }
        }
        self.sight = sight;
        self.update_tab();
    }

    /// Tab belongs to Steno only while grey text shows. The hold key is never touched here.
    fn update_tab(&mut self) {
        let wanted = self.accepts_with_tab && self.sight.answer.is_ok() && self.completions_are_on();
        let Some(keys) = self.keys.as_ref().filter(|_| wanted != self.tab_is_ours) else { return };
        let answer = if wanted { keys.manager.register(keys.accept) } else { keys.manager.unregister(keys.accept) };
        self.tab_is_ours = wanted && answer.is_ok();
        let error = answer.err().map(|error| error.to_string());
        let accept: &mut Accept = &mut self.here().accept;
        accept.registered += (wanted && error.is_none()) as u32;
        accept.error = error;
        self.save();
    }

    fn key(&mut self, id: u32, state: HotKeyState, cx: &mut Context<Self>) {
        let Some(keys) = &self.keys else { return };
        let is_hold = id == keys.hold.id();
        match state {
            HotKeyState::Pressed if is_hold => {
                self.held = Some((Instant::now(), front_app()));
                cx.spawn(async move |this, cx| {
                    while this.update(cx, |this, cx| {
                        cx.notify();
                        this.held.is_some()
                    }).unwrap_or(false)
                    {
                        cx.background_executor().timer(Duration::from_millis(100)).await;
                    }
                })
                .detach();
            }
            HotKeyState::Released if is_hold => self.released(cx),
            HotKeyState::Pressed => self.accept(cx),
            HotKeyState::Released => {}
        }
    }

    fn released(&mut self, cx: &mut Context<Self>) {
        let Some((since, app)) = self.held.take() else { return };
        let time = since.elapsed();
        self.last_hold = Some(time);
        let secure = self.status.secure_input.is_some();
        let here = self.here();
        let hold = if secure { &mut here.hold_with_secure_input } else { &mut here.hold }.get_or_insert_default();
        hold.longest_ms = hold.longest_ms.max(time.as_millis() as u64);
        hold.presses += 1;
        hold.apps.extend(app.iter().map(|app| app.id.clone()));
        self.save();
        // The Setup page is for holding only.
        if self.page != Some(Page::Setup) {
            self.insert(app, SAMPLE, cx);
        }
    }

    fn accept(&mut self, cx: &mut Context<Self>) {
        self.here().accept.accepted += 1;
        let app = front_app();
        self.insert(app, SUGGESTION, cx);
    }

    fn insert(&mut self, app: Option<FrontApp>, text: &'static str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(app) = app else {
            self.latest = Some(("Steno".into(), Err("Click in a text field in another app first.".into())));
            return;
        };
        if self.is_disabled(&app.id) {
            self.latest = Some((app.name.clone(), Err(format!("Steno is disabled in {}.", app.name))));
            return;
        }
        self.busy = true;
        self.kept = None;
        let always_paste = self.page == Some(Page::Clipboard);
        let pass = self.pass();
        let allowed = self.status.allows(&app.id);
        let switches = self.switches.clone();
        cx.spawn(async move |this, cx| {
            *switches.quiet_until.lock().expect("switches") = Some(Instant::now() + Duration::from_secs(30));
            let insertion = insert_into(app.pid, text, always_paste, pass, allowed, Hands::real(), cx).await;
            *switches.quiet_until.lock().expect("switches") = Some(Instant::now() + Duration::from_secs(2));
            this.update(cx, |this, cx| {
                this.finish(app, text, pass, insertion);
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    fn finish(&mut self, app: FrontApp, text: &'static str, pass: Pass, insertion: Insertion) {
        self.busy = false;
        let got_in = insertion.route != Route::Kept && insertion.landing != Landing::Missing && (insertion.route == Route::Written || insertion.read_after_ms.is_some());
        self.kept = (!got_in).then_some(text);
        // The permission can change meanwhile. The result belongs to the one it started with.
        let results = self.results.passes.entry(pass).or_default();
        if text == SUGGESTION {
            results.accept.insertions.insert(app.id, insertion.clone());
        } else {
            if let Some(returned) = &insertion.clipboard {
                results.clipboard.insert(returned.kind, returned.clone());
            }
            let row = results.apps.entry(app.id).or_default();
            row.insertion = Some(insertion.clone());
            row.insertion_right = None;
        }
        self.latest = Some((app.name, Ok(insertion)));
        self.save();
    }

    fn hear(&mut self, app: String, count: usize, delays: Vec<f64>) {
        let all = self.delays.entry((self.status.pass(), app.clone())).or_default();
        all.extend(delays);
        all.sort_by(f64::total_cmp);
        let heard = Notices {
            notices: count,
            presses: all.len(),
            median_ms: all.get(all.len() / 2).copied().unwrap_or_default(),
            worst_ms: all.last().copied().unwrap_or_default(),
        };
        self.here().notices.insert(app, heard);
        self.save();
    }

    pub fn copy_kept(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.kept.take() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
            cx.notify();
        }
    }
}

pub fn restart(cx: &mut App) {
    cx.set_restart_arguments(vec!["--restarted".into()]);
    cx.restart();
}

fn front_app() -> Option<FrontApp> {
    let (pid, id) = notices::other_app()?;
    let name = APPS.iter().find(|(_, known)| *known == id).map(|(name, _)| name.to_string());
    let running = || objc2_app_kit::NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?.localizedName().map(|name| name.to_string());
    Some(FrontApp { pid, name: name.or_else(running).unwrap_or_else(|| id.clone()), id })
}

/// What a paste goes through. A self test passes its own, so it needs no keys and no real clipboard.
pub struct Hands {
    pub board: Retained<NSPasteboard>,
    pub is_in_front: fn(i32) -> bool,
    pub paste: Box<dyn Fn() -> bool>,
}

impl Hands {
    fn real() -> Self {
        Self { board: NSPasteboard::generalPasteboard(), is_in_front: |pid| ax::front_app().is_some_and(|(front, _)| front == pid), paste: Box::new(keys::paste) }
    }
}

pub async fn insert_into(pid: i32, text: &'static str, always_paste: bool, pass: Pass, allowed: bool, hands: Hands, cx: &mut AsyncApp) -> Insertion {
    let kept = |reason| Insertion { route: Route::Kept, landing: Landing::Missing, reason: Some(reason), allowed, read_after_ms: None, clipboard: None };
    let background = cx.background_executor().clone();
    let plan = background
        .spawn(async move {
            // Chosen apps are worth a try even when macOS refuses to answer about this one.
            if pass == Pass::NoPermission && ax::reply(pid) == Reply::Refused {
                return Plan::Keep(Reason::NoPermission);
            }
            insert::plan(pid, text, always_paste)
        })
        .await;
    let (reason, field, before) = match plan {
        Plan::Done(landing) => return Insertion { route: Route::Written, landing, reason: None, allowed, read_after_ms: None, clipboard: None },
        Plan::Keep(reason) => return kept(reason),
        Plan::Paste { reason, field, before } => (reason, field, before),
    };
    let asked = Instant::now();
    while keys::modifier_is_down() && asked.elapsed() < LET_GO {
        background.timer(TICK).await;
    }
    if !(hands.is_in_front)(pid) {
        return kept(Reason::OtherApp);
    }
    let Some(loan) = Loan::new(hands.board, text) else { return kept(Reason::NoClipboard) };
    let sent = Instant::now();
    let read = if (hands.paste)() {
        while loan.first_read(sent).is_none() && sent.elapsed() < READ {
            background.timer(TICK).await;
        }
        loan.first_read(sent)
    } else {
        None
    };
    let landing = match field {
        Some(field) => background.spawn(async move { insert::landed(&field, text, before) }).await,
        None => Landing::Unknown,
    };
    if let Some(read) = read {
        background.timer((read + AFTER_READ).saturating_sub(sent.elapsed())).await;
    }
    Insertion { route: Route::Pasted, landing, reason: Some(reason), allowed, read_after_ms: read.map(|read| read.as_millis() as u64), clipboard: Some(loan.give_back()) }
}

/// Listens to the app in front while the Tab Key page is open.
fn listen(on: &AtomicBool, send: &mpsc::UnboundedSender<Event>) {
    const STEP: Duration = Duration::from_millis(300);
    // The app that is followed. An app that refuses stays here without a watch, so it is asked once.
    let mut followed: Option<(i32, String, Option<Watch>)> = None;
    let mut reported = 0;
    loop {
        let app = notices::other_app().filter(|_| on.load(Ordering::Relaxed));
        if app.as_ref().map(|(pid, _)| *pid) != followed.as_ref().map(|(pid, ..)| *pid) {
            reported = 0;
            followed = app.map(|(pid, id)| {
                let watch = Watch::new(pid).inspect_err(|error| log(&format!("{id} sends no change notices ({})", error.0))).ok();
                (pid, id, watch)
            });
        }
        let Some((_, id, Some(watch))) = &followed else {
            std::thread::sleep(STEP);
            continue;
        };
        let (count, delays) = watch.listen(STEP);
        if count != reported {
            reported = count;
            if send.unbounded_send(Event::Notices(id.clone(), count, delays)).is_err() {
                return;
            }
        }
    }
}
