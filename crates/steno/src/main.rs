//! Steno: a menu bar app with one window and the bar for Talk.
//!
//! `--demo` fills it with made-up data, and `--demo <state>` also shows the bar (see `demo::bar`).
//! `--demo first-start` is a new installation.
mod bar;
#[allow(dead_code, reason = "the window of a Call comes next")]
mod calls;
mod demo;
mod engine;
mod look;
#[cfg(test)]
mod made_up;
mod menu;
mod models;
mod state;
mod window;

use engine::{Engine, Folders, Input, Log, Update, mac::Mac};
use futures::{StreamExt, channel::mpsc};
use gpui_kit::{component::theme::Theme, *};
use menu::Line;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSWindow};
use objc2_foundation::{MainThreadMarker, NSProcessInfo};
use state::{Shown, State, Steno};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Sender, channel},
    },
};
use steno_mac::{Press, Shortcut, Shortcuts, permissions::Permissions};
use steno_store::PasswordStore;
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
}

impl Global for Running {}

/// Opens the window, or brings the open one forward. Steno has a Dock icon only while it is open.
fn open(page: Page, cx: &mut App) {
    base::apply_system_reduce_motion(cx);
    let driven = is_driven();
    if !driven {
        cx.set_activation_policy(ActivationPolicy::Regular);
        cx.activate(true);
    }
    if let Some((window, main)) = cx.global::<Running>().window.clone() {
        let _ = window.update(cx, |_, window, cx| {
            main.update(cx, |main, cx| main.go(page, window, cx));
            if !driven {
                window.activate_window();
            }
        });
        return;
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, NORMAL, cx))),
        window_min_size: Some(SMALLEST),
        titlebar: Some(TitlebarOptions {
            title: Some("Steno".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(12.), px(12.))),
        }),
        focus: !driven,
        show: !driven,
        inactive_frame_interval: None,
        ..Default::default()
    };
    let steno = cx.global::<Running>().steno.clone();
    let opened = open_window(options, cx, move |window, cx| {
        window.observe_window_appearance(|window, cx| Theme::sync_system_appearance(Some(window), cx)).detach();
        window.on_window_should_close(cx, |_, cx| {
            cx.global_mut::<Running>().window = None;
            cx.set_activation_policy(ActivationPolicy::Accessory);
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

/// Joins the window with made-up answers.
fn demo(scene: &str, cx: &mut App) -> Steno {
    let state = if scene == "first-start" { demo::first_start() } else { demo::state() };
    let state = cx.new(|_| state);
    let shown = cx.new(|_| Shown { bar: demo::bar(scene), level: 0.7, written_in: "Mail".into() });
    let (answers, bar) = (state.clone(), shown.clone());
    Steno::new(state, shown, move |action, cx| demo::answer(&answers, &bar, action, cx))
}

/// Joins the window with the Engine, which runs on a thread of its own until Steno quits.
fn real(cx: &mut App) -> Steno {
    let folder = std::env::home_dir().unwrap_or_default().join("Library/Application Support/Steno");
    let models = std::env::var_os("STENO_MODELS").map_or_else(|| folder.join("models"), PathBuf::from);
    let (inbox, input) = channel();
    let (window, mut updates) = mpsc::unbounded();
    let answers = inbox.clone();
    // Goes away together with the Engine.
    let (is_there, has_left) = futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        let _is_there = is_there;
        // The log needs the folder, and the store says so itself when that can't be made.
        let _ = std::fs::create_dir_all(&folder);
        let folders = Folders { log: Log::to(folder.join("steno.log")), store: folder, models: models.clone() };
        let world = Mac::new(helper(), models, answers, window);
        let memory = NSProcessInfo::processInfo().physicalMemory() >> 30;
        Engine::new(world, folders, Arc::new(PasswordStore), memory).run(&input);
    });
    // When the owner quits, `leave` came first and the Engine is gone already. When macOS ends Steno, such as at a
    // restart, there are only some tenths of a second, and the next start makes the rest.
    let last = inbox.clone();
    let has_left = RefCell::new(Some(has_left));
    cx.on_app_quit(move |_| {
        let _ = last.send(Input::Quit);
        let has_left = has_left.take();
        async move {
            if let Some(has_left) = has_left {
                let _ = has_left.await;
            }
        }
    })
    .detach();
    cx.set_global(Leaves(inbox.clone()));

    let state = cx.new(|_| State::default());
    let shown = cx.new(|_| Shown::default());
    let mut keys = TalkKeys::new(inbox.clone());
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
                    (shown.bar, shown.written_in) = (bar, written_in);
                    cx.notify();
                }),
                Update::Level(level) => for_bar.update(cx, |shown, cx| {
                    shown.level = level;
                    cx.notify();
                }),
                Update::Keys { talk, escape } => keys.set(talk, escape),
                Update::Left => cx.quit(),
            });
        }
    })
    .detach();
    Steno::new(state, shown, move |action, _| drop(inbox.send(Input::Action(action))))
}

/// Tells the Engine to finish. It can still need the main thread, to give the clipboard back.
struct Leaves(Sender<Input>);

impl Global for Leaves {}

/// Quits once the last sound is kept and the text that is on its way has landed. The window goes at once.
fn leave(cx: &mut App) {
    let Some(Leaves(engine)) = cx.try_global::<Leaves>() else { return cx.quit() };
    if engine.send(Input::Quit).is_err() {
        return cx.quit();
    }
    close(cx);
}

fn close(cx: &mut App) {
    if let Some((window, _)) = cx.global_mut::<Running>().window.take() {
        cx.set_activation_policy(ActivationPolicy::Accessory);
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
}

/// The keys that Steno takes from every other app. They belong to the main thread.
struct TalkKeys {
    shortcuts: Option<Shortcuts>,
    inbox: Sender<Input>,
    is_on: [bool; 2],
}

impl TalkKeys {
    fn new(inbox: Sender<Input>) -> Self {
        let send = inbox.clone();
        let on_press = move |shortcut, press| {
            let input = match press {
                Press::Down if shortcut == escape() => Input::Escape,
                Press::Down => Input::Press,
                Press::Up if shortcut == escape() => return,
                Press::Up => Input::Release,
            };
            let _ = send.send(input);
        };
        let mtm = MainThreadMarker::new().expect("the app starts on the main thread");
        Self { shortcuts: Shortcuts::new(on_press, mtm).ok(), inbox, is_on: [false; 2] }
    }

    fn set(&mut self, talk: bool, throws_away: bool) {
        // A test never takes a key from the person who works on this Mac.
        let Some(shortcuts) = self.shortcuts.as_ref().filter(|_| !is_driven()) else { return };
        let to_talk = "alt+space".parse().expect("a shortcut");
        for ((shortcut, wanted), is_on) in [(to_talk, talk), (escape(), throws_away)].into_iter().zip(&mut self.is_on) {
            if wanted == *is_on {
                continue;
            }
            *is_on = wanted;
            if !wanted {
                shortcuts.turn_off(shortcut);
                continue;
            }
            let is_taken = shortcuts.turn_on(shortcut).is_err();
            *is_on = !is_taken;
            if shortcut == to_talk {
                let _ = self.inbox.send(Input::ShortcutTaken(is_taken));
            }
        }
    }
}

fn escape() -> Shortcut {
    "escape".parse().expect("a shortcut")
}

/// The speech helper, inside the bundle or beside the bare program during development.
fn helper() -> PathBuf {
    const NAME: &str = "steno-speech-helper";
    let program = std::env::current_exe().unwrap_or_default();
    let folder = program.parent().unwrap_or(Path::new("."));
    let bundled = folder.with_file_name("Helpers").join(NAME);
    if bundled.exists() { bundled } else { folder.join(NAME) }
}

fn start(arguments: &[String], cx: &mut App) {
    if is_driven() {
        let mtm = MainThreadMarker::new().expect("the app starts on the main thread");
        NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    }
    look::apply(cx);
    let is_demo = arguments.first().is_some_and(|word| word == "--demo");
    let scene = arguments.get(1).map(String::as_str).unwrap_or_default();
    let steno = if is_demo { demo(scene, cx) } else { real(cx) };
    let state = steno.state.clone();
    cx.set_global(Running { steno: steno.clone(), window: None });

    let (send, mut chosen) = mpsc::unbounded();
    // The menu can't change its lines later, so it is made when it is known what this version has.
    let mut menu = is_demo.then(|| menu::StenoMenu::new(state.read(cx), send.clone()));
    let mut is_first = !is_demo;
    cx.observe(&state, move |state, cx| {
        menu.get_or_insert_with(|| menu::StenoMenu::new(state.read(cx), send.clone())).refresh(state.read(cx));
        // The first state from the Engine says whether the owner still has something to do.
        if std::mem::take(&mut is_first) && state.read(cx).needs_setup() {
            open(Page::Setup, cx);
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
                Line::Quit => leave(cx),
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
    if is_demo {
        open(if scene == "first-start" { Page::Setup } else { Page::Home }, cx);
    }
}

fn main_menu(cx: &mut App) {
    use component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    cx.on_action(|_: &Quit, cx| leave(cx));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &OpenSettings, cx| open(Page::Settings, cx));
    cx.on_action(|_: &CloseWindow, cx| close(cx));
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
    ]);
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
        Menu::new("Window").items([MenuItem::action("Close Window", CloseWindow)]),
    ]);
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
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
