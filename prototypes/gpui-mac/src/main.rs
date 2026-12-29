//! Throwaway prototype for steno issues 19 and 20: a menu bar app whose window proves typing into other apps.
mod access;
mod ax;
mod boards;
mod clipboard;
mod insert;
mod keys;
mod look;
mod menu;
mod notices;
mod overlay;
mod results;
mod selftest;
mod settings;
mod steno;
mod transcript;

use futures::channel::mpsc;
use global_hotkey::hotkey::HotKey;
use gpui_kit::*;
use results::Results;
use settings::Settings;
use std::{cell::RefCell, io::Write, rc::Rc};
use steno::{OpenWindow, Page, Steno};

pub const LOG: &str = "/tmp/steno-prototype.log";

/// Appends to a log file, because an app opened from Finder has no terminal.
pub fn log(line: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::var("STENO_LOG").unwrap_or(LOG.into())) {
        let _ = writeln!(file, "{line}");
    }
}

pub fn window_options(width: f32, height: f32, title: &'static str, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(width), px(height)), cx))),
        titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
        inactive_frame_interval: None,
        ..Default::default()
    }
}

pub fn open_transcript(cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<transcript::Transcript>)>> {
    let options = window_options(820., 640., "Steno Prototype: transcript", cx);
    open_window(options, cx, |_, cx| cx.new(|cx| transcript::Transcript::new(2000, cx)))
}

pub fn open_boards(cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<boards::Boards>)>> {
    let options = window_options(1200., 700., "Steno Prototype: whiteboard and PDF", cx);
    open_window(options, cx, |_, cx| cx.new(boards::Boards::new))
}

/// StenoTab's window: its size, its smallest size and its see-through title bar.
pub fn settings_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1020.), px(780.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(820.), px(620.))),
        titlebar: Some(TitlebarOptions { title: Some("Steno Prototype".into()), appears_transparent: true, traffic_light_position: Some(point(px(9.), px(9.))) }),
        inactive_frame_interval: None,
        ..Default::default()
    }
}

/// The one Steno of this process.
struct Running(Entity<Steno>);
impl Global for Running {}

type OpenSettings = Rc<RefCell<Option<(AnyWindowHandle, Entity<Settings>)>>>;

/// Opens the window, or brings the open one forward. Steno has a Dock icon only while it is open.
fn open_settings(steno: &Entity<Steno>, open: &OpenSettings, page: Page, cx: &mut App) {
    if let Some((window, view)) = open.borrow().clone() {
        cx.activate(true);
        view.update(cx, |view, cx| view.go(page, cx));
        let _ = window.update(cx, |_, window, _| window.activate_window());
        return;
    }
    cx.set_activation_policy(ActivationPolicy::Regular);
    cx.activate(true);
    let (view_of, open, closing, state) = (steno.clone(), open.clone(), open.clone(), steno.clone());
    let window = open_window(settings_options(cx), cx, move |window, cx| {
        window.observe_window_appearance(|window, cx| look::apply(Some(window.appearance()), cx)).detach();
        window.on_window_should_close(cx, move |_, cx| {
            closing.borrow_mut().take();
            state.update(cx, |steno, cx| steno.show(None, cx));
            cx.set_activation_policy(ActivationPolicy::Accessory);
            true
        });
        cx.new(|cx| Settings::new(view_of, page, window, cx))
    });
    cx.spawn(async move |_| {
        *open.borrow_mut() = Some(window.await?);
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Everything except the window, which opens on `OpenWindow`.
pub fn run_app(hold: HotKey, may_restart: bool, cx: &mut App) -> Entity<Steno> {
    look::apply(None, cx);
    let (send, events) = mpsc::unbounded();
    let steno = cx.new(|cx| {
        let mut steno = Steno::new(Results::load());
        steno.start(hold, may_restart, send.clone(), events, cx);
        steno
    });
    cx.set_global(Running(steno.clone()));
    let menu = menu::StenoMenu::new(send);
    menu.refresh(steno.read(cx));
    cx.observe(&steno, move |steno, cx| menu.refresh(steno.read(cx))).detach();
    let open = OpenSettings::default();
    cx.subscribe(&steno, move |steno, OpenWindow(page), cx| open_settings(&steno, &open, *page, cx)).detach();
    steno
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    // Asked by the running app, to see what a new process may do. It ends before any window exists.
    if arguments.first().is_some_and(|word| word == "--access") {
        println!("{}", access::describe(&arguments[1..]));
        return;
    }
    std::panic::set_hook(Box::new(|panic| log(&format!("FAIL panic: {panic}"))));
    let application = application()
        .with_assets(assets::Assets)
        // "Headless" is how GPUI spells "no Dock icon" before launch. Windows still open.
        .with_windowing(WindowingRequest::Headless)
        .with_quit_mode(QuitMode::Explicit);
    // Opening the app again, from Finder or a terminal, brings the window back.
    application.on_reopen(|cx| {
        if let Some(Running(steno)) = cx.try_global::<Running>() {
            steno.clone().update(cx, |_, cx| cx.emit(OpenWindow(Page::Setup)));
        }
    });
    application.run(move |cx| {
        init(cx);
        gpui_whiteboard::bind_keys(cx);
        match (arguments.first().map(String::as_str), arguments.get(1).map(String::as_str)) {
            (Some("--selftest"), Some("overlay")) => overlay::start(overlay::Source::Feed, cx),
            (Some("--selftest"), Some("transcript")) => selftest::transcript(cx),
            (Some("--selftest"), Some("boards")) => selftest::boards(cx),
            (Some("--selftest"), Some("menu")) => selftest::menu(cx),
            (Some("--selftest"), Some("window")) => selftest::window(&arguments[2..], cx),
            (Some("--selftest"), Some("live")) => selftest::live(&arguments[2..], cx),
            // Never start for real by mistake: that takes Option+Space and the front of the screen.
            (Some("--selftest"), name) => {
                log(&format!("FAIL no self test called {name:?}"));
                cx.quit();
            }
            (first, _) => run_app(steno::option_space(), first != Some("--restarted"), cx).update(cx, |_, cx| cx.emit(OpenWindow(Page::Setup))),
        }
    });
}
