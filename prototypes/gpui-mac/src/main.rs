//! Throwaway prototype for steno issue 19. A menu bar app that opens the four things to check.
mod ax;
mod boards;
mod overlay;
mod selftest;
mod transcript;

use futures::{StreamExt, channel::mpsc};
use gpui_kit::*;
use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};
use std::{
    io::Write,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem}};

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

/// Shows the macOS question that leads to the permission. Only a menu click calls this.
fn ask_permission() {
    let options = unsafe { CFDictionary::<CFString, CFBoolean>::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]) };
    let trusted = unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) };
    log(&format!("permission granted: {trusted}"));
}

fn icon() -> Icon {
    const SIDE: usize = 36;
    let pixels = (0..SIDE * SIDE).flat_map(|i| {
        let (x, y) = (i % SIDE, i / SIDE);
        let line = [8, 16, 24].iter().any(|top| (*top..top + 4).contains(&y)) && (6..if y < 24 { 30 } else { 20 }).contains(&x);
        [0, 0, 0, if line { 255 } else { 0 }]
    });
    Icon::from_rgba(pixels.collect(), SIDE as u32, SIDE as u32).expect("square icon")
}

fn menu_bar(cx: &mut App) -> (TrayIcon, Menu) {
    let overlay_on = Arc::new(AtomicBool::new(false));
    overlay::start(overlay_on.clone(), false, cx);

    let menu = Menu::new();
    for (id, label) in [
        ("transcript", "Open transcript"),
        ("boards", "Open whiteboard and PDF"),
        ("permission", "Ask for permission"),
        ("overlay", "Turn overlay on or off"),
    ] {
        menu.append(&MenuItem::with_id(id, label, true, None)).expect("menu item");
    }
    menu.append(&PredefinedMenuItem::separator()).expect("menu item");
    menu.append(&MenuItem::with_id("quit", "Quit Steno Prototype", true, None)).expect("menu item");

    let (send, mut clicks) = mpsc::unbounded();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        let _ = send.unbounded_send(event.id.0);
    })));
    cx.spawn(async move |cx| {
        while let Some(id) = clicks.next().await {
            log(&format!("menu: {id}"));
            cx.update(|cx| match id.as_str() {
                "transcript" => {
                    cx.activate(true);
                    open_transcript(cx).detach_and_log_err(cx);
                }
                "boards" => {
                    cx.activate(true);
                    open_boards(cx).detach_and_log_err(cx);
                }
                "permission" => ask_permission(),
                "overlay" => {
                    let was_on = overlay_on.fetch_xor(true, Ordering::Relaxed);
                    log(&format!("overlay on: {}, permission: {}", !was_on, ax::trusted()));
                }
                _ => cx.quit(),
            });
        }
    })
    .detach();

    let tray = TrayIconBuilder::new()
        .with_icon_templated(icon())
        .with_tooltip("Steno Prototype")
        .with_menu(Box::new(menu.clone()))
        .build()
        .expect("menu bar item");
    (tray, menu)
}

fn main() {
    std::panic::set_hook(Box::new(|panic| log(&format!("FAIL panic: {panic}"))));
    let arguments: Vec<String> = std::env::args().collect();
    let test = arguments.iter().position(|a| a == "--selftest").and_then(|i| arguments.get(i + 1)).cloned();
    application()
        .with_assets(assets::Assets)
        // "Headless" is how GPUI spells "no Dock icon" before launch. Windows still open.
        .with_windowing(WindowingRequest::Headless)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            init(cx);
            gpui_whiteboard::bind_keys(cx);
            log(&format!("started, permission: {}", ax::trusted()));
            match test.as_deref() {
                Some("overlay") => overlay::start(Arc::default(), true, cx),
                Some("transcript") => selftest::transcript(cx),
                Some("boards") => selftest::boards(cx),
                Some("menu") => {
                    let (tray, menu) = menu_bar(cx);
                    selftest::menu(tray, menu, cx);
                }
                _ => std::mem::forget(menu_bar(cx)),
            }
        });
}
