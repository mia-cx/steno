//! Steno: a menu bar app with one window and the bar for Talk.
//!
//! `--demo` fills it with made-up data, and `--demo <state>` also shows the pill (see `demo::bar`).
//! `--demo dictation` plays a whole one.
//! `--demo first-start` is a new installation, and `--demo call-…` opens the window of a Call (see `demo::calls`).
mod agents;
mod bar;
mod call_window;
mod calls;
mod demo;
mod engine;
mod guard;
mod look;
#[cfg(test)]
mod made_up;
mod menu;
mod models;
mod picture;
mod search;
mod state;
mod t3_code;
mod tab;
mod texts;
mod window;

use call_window::CallWindow;
use calls::{Change, Wish};
use engine::{
    Engine, Folders, Input, Log, Update,
    mac::{Mac, Paths},
};
use futures::{StreamExt, channel::mpsc};
use gpui_kit::{component::theme::Theme, *};
use menu::Line;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSWindow};
use objc2_foundation::{MainThreadMarker, NSProcessInfo};
use search::Search;
use state::{Action, Record, Shown, State, Steno};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        mpsc::{Sender, channel},
    },
    time::Duration,
};
use steno_mac::{GlobeUse, HoldKey, HoldPress, Press, Shortcut, Shortcuts, permissions::Permissions};
use steno_store::{CallId, PasswordStore, StenoTabKey};
use window::{Main, Page};

actions!(steno, [Quit, OpenSettings, CloseWindow, Hide]);

/// StenoTab's window: its size and its smallest size.
const NORMAL: Size<Pixels> = size(px(1020.), px(780.));
const SMALLEST: Size<Pixels> = size(px(820.), px(620.));

/// A script or a test runs the app while somebody works on this Mac. Its windows then stay behind everything else, and it
/// can't come to the front.
fn is_driven() -> bool {
    std::env::var_os("STENO_BEHIND").is_some()
        || cfg!(feature = "driver") && std::env::var_os("GPUI_KIT_DRIVER").is_some()
}

/// Puts a window on the screen without taking the focus.
fn show(window: &NSWindow) {
    if is_driven() {
        window.setLevel(0);
        window.orderBack(None);
    } else {
        window.orderFrontRegardless();
    }
}

struct Running {
    steno: Steno,
    window: Option<(AnyWindowHandle, Entity<Main>)>,
    calls: HashMap<CallId, OpenCall>,
}

/// The window of a Call. Its page is there before the window is.
struct OpenCall {
    page: Entity<calls::Page>,
    window: Option<(AnyWindowHandle, Entity<CallWindow>)>,
}

impl Global for Running {}

/// Steno has a Dock icon only while one of its windows is open.
fn come_forward(cx: &mut App) {
    if !is_driven() {
        cx.set_activation_policy(ActivationPolicy::Regular);
        cx.activate(true);
    }
}

fn step_back(cx: &mut App) {
    let running = cx.global::<Running>();
    if running.window.is_none() && running.calls.is_empty() {
        cx.set_activation_policy(ActivationPolicy::Accessory);
    }
}

fn options(title: String, normal: Size<Pixels>, smallest: Size<Pixels>, cx: &App) -> WindowOptions {
    let driven = is_driven();
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, normal, cx))),
        window_min_size: Some(smallest),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(12.), px(12.))),
        }),
        focus: !driven,
        show: !driven,
        inactive_frame_interval: None,
        ..Default::default()
    }
}

/// Opens the window, or brings the open one forward.
fn open(page: Page, cx: &mut App) {
    base::apply_system_reduce_motion(cx);
    let driven = is_driven();
    come_forward(cx);
    if let Some((window, main)) = cx.global::<Running>().window.clone() {
        let _ = window.update(cx, |_, window, cx| {
            main.update(cx, |main, cx| main.go(page, window, cx));
            if !driven {
                window.activate_window();
            }
        });
        return;
    }
    let options = options("Steno".into(), NORMAL, SMALLEST, cx);
    let steno = cx.global::<Running>().steno.clone();
    let opened = open_window(options, cx, move |window, cx| {
        window.observe_window_appearance(|window, cx| Theme::sync_system_appearance(Some(window), cx)).detach();
        window.on_window_should_close(cx, |_, cx| {
            cx.global_mut::<Running>().window = None;
            step_back(cx);
            true
        });
        cx.new(|cx| Main::new(steno, page, window, cx))
    });
    cx.spawn(async move |cx| {
        let opened = opened.await?;
        if driven {
            opened.0.update(cx, |_, window, _| show(&bar::native(window)))?;
        }
        cx.update(|cx| cx.global_mut::<Running>().window = Some(opened));
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Changes what the window of a Call shows. [`Change::Opened`] opens that window, or brings it forward.
fn change_call(call: CallId, change: Change, cx: &mut App) {
    let open = cx.global::<Running>().calls.get(&call);
    let window = open.and_then(|open| open.window.clone());
    match (open.map(|open| open.page.clone()), change) {
        (Some(page), change) => {
            let is_asked_for = matches!(change, Change::Opened(_));
            page.update(cx, |page, cx| {
                page.apply(change.clone());
                cx.emit(change);
            });
            if is_asked_for && let Some((window, _)) = window {
                come_forward(cx);
                let _ = window.update(cx, |_, window, _| {
                    if !is_driven() {
                        window.activate_window()
                    }
                });
            }
        }
        (None, Change::Opened(page)) => open_call(*page, cx),
        // Its window was closed a moment ago.
        (None, _) => {}
    }
}

/// What the window of this Call shows, when it is open.
fn page_of(call: CallId, cx: &App) -> Option<Entity<calls::Page>> {
    cx.global::<Running>().calls.get(&call).map(|open| open.page.clone())
}

fn open_call(page: calls::Page, cx: &mut App) {
    base::apply_system_reduce_motion(cx);
    come_forward(cx);
    let id = page.id;
    let options = options(page.title.clone(), call_window::NORMAL, call_window::SMALLEST, cx);
    let page = cx.new(|_| page);
    let steno = cx.global::<Running>().steno.clone();
    cx.global_mut::<Running>().calls.insert(id, OpenCall { page: page.clone(), window: None });
    let opened = open_window(options, cx, move |window, cx| {
        window.observe_window_appearance(|window, cx| Theme::sync_system_appearance(Some(window), cx)).detach();
        window.on_window_should_close(cx, move |_, cx| {
            forget_call(id, cx);
            true
        });
        cx.new(|cx| CallWindow::new(steno, page, window, cx))
    });
    cx.spawn(async move |cx| {
        let opened = opened.await?;
        if is_driven() {
            opened.0.update(cx, |_, window, _| show(&bar::native(window)))?;
        }
        cx.update(|cx| {
            if let Some(open) = cx.global_mut::<Running>().calls.get_mut(&id) {
                open.window = Some(opened);
            }
        });
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// The Engine hears what the owner is in the middle of, before it hears that the window is gone.
fn finish_call(call: CallId, cx: &mut App) {
    let window = cx.global::<Running>().calls.get(&call).and_then(|open| open.window.clone());
    window.into_iter().for_each(|(_, view)| view.update(cx, |view, cx| view.finish(cx)));
}

fn finish_calls(cx: &mut App) {
    let calls: Vec<_> = cx.global::<Running>().calls.keys().copied().collect();
    calls.into_iter().for_each(|call| finish_call(call, cx));
}

/// The Call goes on without its window.
fn forget_call(call: CallId, cx: &mut App) {
    finish_call(call, cx);
    cx.global_mut::<Running>().calls.remove(&call);
    let steno = cx.global::<Running>().steno.clone();
    steno.send(Action::Call(Wish::Close(call)), cx);
    step_back(cx);
}

/// Joins the window with made-up answers.
fn demo(scene: &str, cx: &mut App) -> Steno {
    let state = if scene == "first-start" { demo::first_start() } else { demo::state() };
    let state = cx.new(|_| state);
    let shown = cx.new(|_| Shown { bar: demo::bar(scene), levels: [0.7, 0.5, 0.8, 0.3], written_in: "Mail".into() });
    if scene == "dictation" {
        demo::dictate(&shown, cx);
    }
    let (answers, bar) = (state.clone(), shown.clone());
    let steno = Steno::new(state, shown, move |action, cx| demo::answer(&answers, &bar, action, cx));
    let steno = steno.with(calls::Images::default(), Search::made_up(demo::calls::find));
    if scene != "key-taken" {
        return steno;
    }
    steno.send(Action::SetTalkKey("right-meta".parse().expect("a key")), cx);
    steno.recording(demo::taken())
}

/// Joins the window with the Engine, which runs on a thread of its own until Steno quits.
fn real(again: u32, cx: &mut App) -> Steno {
    let gate = Arc::new(calls::Gate::default());
    let folder = std::env::home_dir().unwrap_or_default().join("Library/Application Support/Steno");
    let keys: engine::Keys = Arc::new(PasswordStore);
    let stenotab = folder.with_file_name("StenoTab/Personalization/personalization.sqlite");
    // A script that drives Steno never gets to what the owner wrote.
    let stenotab = (!is_driven()).then(|| (stenotab, Arc::new(StenoTabKey) as engine::OtherKeys));
    #[cfg(feature = "driver")]
    let (stenotab, folder, keys) = trial::place()
        .map(|(folder, keys)| {
            let stenotab = (folder.with_file_name("stenotab.sqlite"), keys.clone() as engine::OtherKeys);
            (Some(stenotab), folder, keys)
        })
        .unwrap_or((stenotab, folder, keys));
    let models = std::env::var_os("STENO_MODELS").map_or_else(|| folder.join("models"), PathBuf::from);
    let (inbox, input) = channel();
    let (window, mut updates) = mpsc::unbounded();
    let (answers, for_engine) = (inbox.clone(), gate.clone());
    let (images, search) = (calls::Images::default(), Search::default());
    let for_store = (images.clone(), search.clone());
    let tabs = channel();
    let for_tab = tabs.0.clone();
    // Goes away together with the Engine.
    let (is_there, has_left) = futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        let _is_there = is_there;
        // The log needs the folder, and the store says so itself when that can't be made.
        let _ = std::fs::create_dir_all(&folder);
        let log = folder.join("steno.log");
        let folders = Folders { log: Log::to(log.clone()), store: folder, models: models.clone() };
        let world = Mac::new(
            Paths { helper: helper("steno-speech-helper"), models, log, stenotab },
            again,
            for_engine,
            tabs,
            answers,
            window,
            for_store,
        );
        let memory = NSProcessInfo::processInfo().physicalMemory() >> 30;
        Engine::new(world, folders, keys, memory).run(&input);
    });
    // When the owner quits, `leave` came first and the Engine is gone already. When macOS ends Steno, such as at a
    // restart, there are only some tenths of a second, and the next start makes the rest.
    let last = inbox.clone();
    let has_left = RefCell::new(Some(has_left));
    cx.on_app_quit(move |cx| {
        finish_calls(cx);
        let _ = last.send(Input::Quit { loses: true });
        let has_left = has_left.take();
        async move {
            if let Some(has_left) = has_left {
                let _ = has_left.await;
            }
        }
    })
    .detach();
    cx.set_global(Leaves(inbox.clone(), gate.clone()));

    let state = cx.new(|_| State::default());
    let shown = cx.new(|_| Shown::default());
    let mut keys = TalkKeys::new(inbox.clone(), gate.clone(), for_tab);
    let record = keys.recorder();
    // The key to talk has the name that is printed on the keyboard in use.
    let named = state.clone();
    cx.on_keyboard_layout_change(move |cx| named.update(cx, |_, cx| cx.notify())).detach();
    let (for_state, for_bar) = (state.clone(), shown.clone());
    let watch = {
        let inbox = inbox.clone();
        Permissions::watch(move |now| drop(inbox.send(Input::Permissions(now))))
    };
    cx.spawn(async move |cx| {
        let _watch = watch;
        while let Some(update) = updates.next().await {
            cx.update(|cx| match update {
                Update::State(new) => for_state.update(cx, |state, cx| {
                    *state = *new;
                    cx.notify();
                }),
                Update::Bar(bar, written_in) => for_bar.update(cx, |shown, cx| {
                    shown.show(bar);
                    shown.written_in = written_in;
                    cx.notify();
                }),
                Update::Level(level) => for_bar.update(cx, |shown, cx| {
                    shown.hear(level);
                    cx.notify();
                }),
                Update::Call(call, change) => change_call(call, change, cx),
                Update::NoCall(call) => {
                    if let Some((window, _)) =
                        cx.global::<Running>().calls.get(&call).and_then(|open| open.window.clone())
                    {
                        forget_call(call, cx);
                        let _ = window.update(cx, |_, window, _| window.remove_window());
                    }
                }
                Update::TalkKey(key) => keys.talk_with(key),
                Update::Escape(is_on) => keys.take_escape(is_on),
                Update::Unsaved(call) => ask_to_lose(call, cx),
                Update::Left => cx.quit(),
            });
        }
    })
    .detach();
    let for_globe = inbox.clone();
    cx.spawn(async move |cx| {
        let mtm = MainThreadMarker::new().expect("the app's own tasks run on the main thread");
        let mut last = None;
        loop {
            let now = GlobeUse::now(mtm);
            if last.replace(now) != Some(now) && for_globe.send(Input::GlobeUse(now)).is_err() {
                return;
            }
            cx.background_executor().timer(Duration::from_secs(1)).await;
        }
    })
    .detach();
    let steno = Steno::new(state, shown, move |action, _| {
        // The moment of the click counts, and not the one when the Engine gets to it.
        if let Action::Call(wish) = &action {
            gate.hear(wish);
        }
        let _ = inbox.send(Input::Action(action));
    });
    let steno = steno.with(images, search);
    match record {
        Some(record) => steno.recording(record),
        None => steno,
    }
}

/// Tells the Engine to finish. It can still need the main thread, to give the clipboard back.
struct Leaves(Sender<Input>, Arc<calls::Gate>);

impl Global for Leaves {}

/// Quits, but a Call only ends when the owner says so.
fn ask_to_leave(cx: &mut App) {
    let call = cx.global::<Running>().steno.state.read(cx).call.as_ref().map(|call| call.id);
    let Some(call) = call else { return leave(cx) };
    ask_about(call, ("End the call and quit Steno?", None), ["End and Quit", "Cancel"], 0, leave, cx);
}

/// Quits, and opens Steno again after that.
fn open_again(cx: &mut App) {
    if !is_driven() && guard::open_after_this().is_ok() {
        ask_to_leave(cx);
    }
}

/// The owner quit, and the disk doesn't take the last of this Call. Steno waits, unless they give that up.
fn ask_to_lose(call: CallId, cx: &mut App) {
    let detail = "Steno can't write it to the disk. It quits by itself as soon as it can.";
    ask_about(call, ("The end of this call isn't saved yet", Some(detail)), ["Wait", "Quit Without It"], 1, lose, cx);
}

fn lose(cx: &mut App) {
    if let Some(Leaves(engine, _)) = cx.try_global::<Leaves>() {
        let _ = engine.send(Input::Quit { loses: true });
    }
}

/// Asks something in the window of this Call, which says what it is about, and does `then` after the answer with the number
/// `yes`.
fn ask_about(
    call: CallId,
    question: (&'static str, Option<&'static str>),
    answers: [&'static str; 2],
    yes: usize,
    then: fn(&mut App),
    cx: &mut App,
) {
    let window = move |cx: &App| cx.global::<Running>().calls.get(&call).and_then(|open| open.window.clone());
    let Some((window, _)) = window(cx) else {
        let steno = cx.global::<Running>().steno.clone();
        steno.send(Action::Call(Wish::Open(call)), cx);
        cx.spawn(async move |cx| {
            for _ in 0..20 {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                if cx.update(|cx| window(cx).is_some()) {
                    return cx.update(|cx| ask_about(call, question, answers, yes, then, cx));
                }
            }
        })
        .detach();
        return;
    };
    come_forward(cx);
    let answer = window.update(cx, |_, window, cx| {
        if !is_driven() {
            window.activate_window();
        }
        window.prompt(PromptLevel::Warning, question.0, question.1, &answers, cx)
    });
    let Ok(answer) = answer else { return };
    cx.spawn(async move |cx| {
        if answer.await == Ok(yes) {
            cx.update(then);
        }
    })
    .detach();
}

/// Quits once the last sound is kept and the text that is on its way has landed. The windows go at once.
fn leave(cx: &mut App) {
    let Some(Leaves(engine, gate)) = cx.try_global::<Leaves>() else { return cx.quit() };
    let (engine, gate) = (engine.clone(), gate.clone());
    gate.end();
    finish_calls(cx);
    if engine.send(Input::Quit { loses: false }).is_err() {
        return cx.quit();
    }
    let running = cx.global_mut::<Running>();
    let calls = running.calls.drain().filter_map(|(_, open)| Some(open.window?.0));
    let windows: Vec<_> = calls.chain(running.window.take().map(|(window, _)| window)).collect();
    step_back(cx);
    for window in windows {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
}

/// Closes the window in front.
fn close(cx: &mut App) {
    let Some(front) = cx.active_window() else { return };
    let running = cx.global_mut::<Running>();
    if running.window.as_ref().is_some_and(|(window, _)| *window == front) {
        running.window = None;
        step_back(cx);
    } else if let Some(call) =
        running.calls.iter().find(|(_, open)| open.window.as_ref().is_some_and(|(it, _)| *it == front))
    {
        let call = *call.0;
        forget_call(call, cx);
    }
    let _ = front.update(cx, |_, window, _| window.remove_window());
}

/// The keys that Steno hears in every app. They belong to the main thread.
struct TalkKeys {
    shortcuts: Option<Rc<Shortcuts>>,
    key: Option<HoldKey>,
    is_taken: bool,
    inbox: Sender<Input>,
    gate: Arc<calls::Gate>,
}

impl TalkKeys {
    fn new(inbox: Sender<Input>, gate: Arc<calls::Gate>, for_tab: Sender<tab::Input>) -> Self {
        let send = inbox.clone();
        let on_press = move |shortcut, press| {
            if !tab::mac::hear_key(shortcut, press) && (shortcut, press) == (Shortcut::ESCAPE, Press::Down) {
                let _ = send.send(Input::Escape);
            }
        };
        let mtm = MainThreadMarker::new().expect("the app starts on the main thread");
        // A test never takes a key from the person who works on this Mac, and shows nothing over their apps.
        let shortcuts = (!is_driven()).then(|| Rc::new(Shortcuts::new(on_press, mtm)));
        if let Some(shortcuts) = shortcuts.clone() {
            tab::mac::open_screen(shortcuts, for_tab, mtm);
        }
        Self { shortcuts, key: None, is_taken: false, inbox, gate }
    }

    fn talk_with(&mut self, key: Option<HoldKey>) {
        // Without shortcuts this is a test. One that was taken can be free by now.
        let Some(shortcuts) = self.shortcuts.as_ref().filter(|_| self.key != key || self.is_taken) else { return };
        self.key = key;
        self.is_taken = match key {
            Some(key) => {
                let (inbox, gate) = (self.inbox.clone(), self.gate.clone());
                shortcuts.hold(key, move |press| hear_talk_key(press, &gate, &inbox)).is_err()
            }
            None => {
                shortcuts.let_go();
                false
            }
        };
        let _ = self.inbox.send(Input::ShortcutTaken(self.is_taken));
    }

    fn take_escape(&self, is_on: bool) {
        let Some(shortcuts) = &self.shortcuts else { return };
        if is_on {
            // When another app has it, the owner can't throw a dictation away.
            let _ = shortcuts.turn_on(Shortcut::ESCAPE);
        } else {
            shortcuts.turn_off(Shortcut::ESCAPE);
        }
    }

    /// For a row in Settings that takes a key.
    fn recorder(&self) -> Option<Record> {
        let shortcuts = self.shortcuts.clone()?;
        let own = [tab::mac::ALL, tab::mac::WORD].map(|keys| keys.parse().expect("a shortcut"));
        Some(Rc::new(move |on_end| Box::new(shortcuts.record(&own, on_end))))
    }
}

fn hear_talk_key(press: HoldPress, gate: &calls::Gate, inbox: &Sender<Input>) {
    let input = match press {
        HoldPress::Down => {
            gate.key_down();
            Input::Press
        }
        HoldPress::Up => {
            gate.key_up();
            Input::Release
        }
        HoldPress::Combined => {
            gate.key_combined();
            Input::Combined
        }
    };
    let _ = inbox.send(input);
}

/// The speech helper, inside the bundle or beside the bare program during development.
fn helper(name: &str) -> PathBuf {
    let program = std::env::current_exe().unwrap_or_default();
    let folder = program.parent().unwrap_or(Path::new("."));
    let bundled = folder.with_file_name("Helpers").join(name);
    if bundled.exists() { bundled } else { folder.join(name) }
}

fn start(arguments: &[String], cx: &mut App) {
    if is_driven() {
        let mtm = MainThreadMarker::new().expect("the app starts on the main thread");
        NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    }
    look::apply(cx);
    let is_demo = arguments.first().is_some_and(|word| word == "--demo");
    let scene = arguments.get(1).map(String::as_str).unwrap_or_default();
    let steno = if is_demo { demo(scene, cx) } else { real(guard::again(arguments), cx) };
    let state = steno.state.clone();
    cx.set_global(Running { steno: steno.clone(), window: None, calls: HashMap::new() });

    let (send, mut chosen) = mpsc::unbounded();
    // It appears once it is known what this version has. A script puts nothing in the menu bar of who works on this Mac.
    let menu = Rc::new(RefCell::new(menu::StenoMenu::new(send)));
    if is_demo && !is_driven() {
        menu.borrow_mut().refresh(state.read(cx));
    }
    let mut is_first = !is_demo;
    let for_time = (menu.clone(), state.clone());
    cx.observe(&state, move |state, cx| {
        if !is_driven() {
            menu.borrow_mut().refresh(state.read(cx));
        }
        // The first state from the Engine says whether the owner still has something to do.
        if std::mem::take(&mut is_first) && state.read(cx).needs_setup() {
            open(Page::Setup, cx);
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        let (menu, state) = for_time;
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            cx.update(|cx| {
                if state.read(cx).in_call() {
                    menu.borrow().show_time(state.read(cx));
                }
            });
        }
    })
    .detach();
    let sender = steno.clone();
    cx.spawn(async move |cx| {
        while let Some(line) = chosen.next().await {
            cx.update(|cx| match line {
                Line::Open => open(Page::Home, cx),
                Line::Settings => open(Page::Settings, cx),
                Line::Permission => open(Page::Setup, cx),
                Line::Quit => ask_to_leave(cx),
                line => {
                    if let Some(action) = line.action(sender.state.read(cx)) {
                        sender.send(action, cx);
                    }
                }
            });
        }
    })
    .detach();

    bar::open(&steno, cx);
    if is_demo && !demo::calls::open(scene, &state, cx) {
        open(if scene == "first-start" { Page::Setup } else { Page::Home }, cx);
    }
}

fn main_menu(cx: &mut App) {
    use call_window::{MoveDown, MoveLeft, MoveRight, MoveUp, NextPane, Stack};
    use component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    cx.on_action(|_: &Quit, cx| ask_to_leave(cx));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &OpenSettings, cx| open(Page::Settings, cx));
    cx.on_action(|_: &CloseWindow, cx| close(cx));
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
    ]);
    call_window::bind_keys(cx);
    cx.set_menus([
        Menu::new("Steno").items([
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::action("Hide Steno", Hide),
            MenuItem::action("Quit Steno", Quit),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Next Pane", NextPane),
            MenuItem::separator(),
            MenuItem::action("Move Pane Left", MoveLeft),
            MenuItem::action("Move Pane Right", MoveRight),
            MenuItem::action("Move Pane Up", MoveUp),
            MenuItem::action("Move Pane Down", MoveDown),
            MenuItem::action("Stack Panes", Stack),
        ]),
        Menu::new("Window").items([MenuItem::action("Close Window", CloseWindow)]),
    ]);
}

/// Lets a script try the whole app on data of its own, in the folder that `STENO_TRIAL` names. So it never sees the
/// owner's data, and never asks for the key to it.
#[cfg(feature = "driver")]
mod trial {
    use super::{Arc, PathBuf, engine::Keys};
    use steno_store::{Error, KeyStore, Result, SecretStore};

    struct Files(PathBuf);

    impl KeyStore for Files {
        fn read(&self, name: &str) -> Result<Vec<u8>> {
            std::fs::read(self.0.join(name)).map_err(|_| Error::KeyMissing)
        }

        fn write(&self, name: &str, key: &[u8]) -> Result<()> {
            std::fs::create_dir_all(&self.0)?;
            Ok(std::fs::write(self.0.join(name), key)?)
        }
    }

    impl SecretStore for Files {
        fn delete(&self, name: &str) -> Result<()> {
            Ok(std::fs::remove_file(self.0.join(name))?)
        }
    }

    pub fn place() -> Option<(PathBuf, Keys)> {
        let folder = PathBuf::from(std::env::var_os("STENO_TRIAL")?);
        Some((folder.join("store"), Arc::new(Files(folder.join("keys")))))
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let [first, rest @ ..] = &arguments[..]
        && first == guard::GUARD
    {
        return guard::watch(rest);
    }
    let application = application()
        .with_assets(assets::Assets)
        // "Headless" is how GPUI spells "no Dock icon" before launch. Windows still open.
        .with_windowing(WindowingRequest::Headless)
        .with_quit_mode(QuitMode::Explicit);
    // Opening the app again, from Finder or Spotlight, brings the window back.
    application.on_reopen(|cx| open(Page::Home, cx));
    application.run(move |cx| {
        init(cx);
        main_menu(cx);
        start(&arguments, cx);
    });
}
