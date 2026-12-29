//! Steno: a menu bar app with one window and the bar for Talk.
//!
//! `--demo` fills it with made-up data, and `--demo <state>` also shows the bar (see `demo::bar`).
//! `--demo first-start` is a new installation.
mod bar;
mod demo;
mod look;
mod menu;
mod models;
mod state;
mod window;

use futures::{StreamExt, channel::mpsc};
use gpui_kit::{component::theme::Theme, *};
use menu::Line;
use objc2_app_kit::NSWindow;
use objc2_foundation::NSProcessInfo;
use state::{Action, Mode, Now, State, Steno, Switch};
use window::{Main, Page};

actions!(steno, [Quit, OpenSettings, CloseWindow, Hide]);

/// StenoTab's window: its size and its smallest size.
const NORMAL: Size<Pixels> = size(px(1020.), px(780.));
const SMALLEST: Size<Pixels> = size(px(820.), px(620.));

/// A script is driving the app, so its windows stay behind everything else.
fn is_driven() -> bool {
    cfg!(feature = "driver") && std::env::var_os("GPUI_KIT_DRIVER").is_some()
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

/// What a new installation starts with, until the Engine reads what the owner saved.
fn fresh() -> State {
    let mut state = demo::first_start();
    state.memory = NSProcessInfo::processInfo().physicalMemory() >> 30;
    state.modes = Mode::ALL.map(|mode| (mode, Now::Loading)).into();
    state.downloaded.clear();
    state.on.remove(&Switch::LaunchAtLogin);
    state.apply(Action::PickModels);
    state
}

fn start(arguments: &[String], cx: &mut App) {
    look::apply(cx);
    let is_demo = arguments.first().is_some_and(|word| word == "--demo");
    let scene = arguments.get(1).map(String::as_str).unwrap_or_default();
    let state = match scene {
        _ if !is_demo => fresh(),
        "first-start" => demo::first_start(),
        scene => State { bar: demo::bar(scene), ..demo::state() },
    };
    let state = cx.new(|_| state);
    let steno = Steno::new(state.clone(), {
        let state = state.clone();
        move |action, cx| {
            if is_demo {
                demo::answer(&state, action, cx);
            } else {
                state.update(cx, |state, cx| {
                    state.apply(action);
                    cx.notify();
                });
            }
        }
    });
    cx.set_global(Running { steno: steno.clone(), window: None });

    let (send, mut chosen) = mpsc::unbounded();
    let menu = menu::StenoMenu::new(state.read(cx), send);
    cx.observe(&state, move |state, cx| menu.refresh(state.read(cx))).detach();
    let sender = steno.clone();
    cx.spawn(async move |cx| {
        while let Some(line) = chosen.next().await {
            cx.update(|cx| match line {
                Line::Open => open(Page::Home, cx),
                Line::Settings => open(Page::Settings, cx),
                Line::Permission => open(Page::Setup, cx),
                Line::Quit => cx.quit(),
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
    let first = if scene == "first-start" { Page::Setup } else { Page::Home };
    if is_demo {
        open(first, cx);
    } else if state.read(cx).lacks_permission() {
        open(Page::Setup, cx);
    }
}

fn main_menu(cx: &mut App) {
    use component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &OpenSettings, cx| open(Page::Settings, cx));
    cx.on_action(|_: &CloseWindow, cx| {
        if let Some((window, _)) = cx.global_mut::<Running>().window.take() {
            cx.set_activation_policy(ActivationPolicy::Accessory);
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    });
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
