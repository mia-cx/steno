//! Check 1: grey text at the text cursor of the focused app, in a GPUI pop-up window.
use crate::{ax, log};
use futures::{StreamExt, channel::mpsc};
use gpui_kit::*;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSScreen, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask};
use objc2_core_foundation::CGRect;
use objc2_foundation::NSPoint;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    collections::HashMap,
    net::UdpSocket,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

const SIZE: (f32, f32) = (420., 44.);
const POLL: Duration = Duration::from_millis(16);
/// The test app sends cursor positions here, so the window can be tested without a permission.
pub const FEED: &str = "127.0.0.1:47811";

struct Ghost {
    height: f32,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // A line is about 1.2 times as tall as its font size.
        div()
            .size_full()
            .text_size(px(self.height / 1.2))
            .line_height(px(self.height))
            .text_color(rgba(0x8a8a8aff))
            .child("this is a suggestion from Steno")
    }
}

/// The AppKit window behind a GPUI window.
pub fn native(window: &Window) -> Retained<NSWindow> {
    let handle = HasWindowHandle::window_handle(window).expect("window handle");
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else { unreachable!("macOS only") };
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    view.window().expect("view is in a window")
}

fn make_passive(panel: &NSWindow) {
    panel.setStyleMask(panel.styleMask() & !(NSWindowStyleMask::Titled | NSWindowStyleMask::FullSizeContentView));
    panel.setHasShadow(false);
    panel.setHidesOnDeactivate(false);
    panel.setCanHide(false);
    panel.setIgnoresMouseEvents(true);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
}

/// Accessibility counts from the top of the main screen, AppKit from its bottom.
fn place(panel: &NSWindow, caret: CGRect) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let main_height = NSScreen::screens(mtm).firstObject().map_or(0., |s| s.frame().size.height);
    let x = caret.origin.x + caret.size.width;
    panel.setFrameTopLeftPoint(NSPoint::new(x, main_height - caret.origin.y));
}

/// Opens the hidden overlay. It shows and follows the cursor while `on` is true.
pub fn start(on: Arc<AtomicBool>, feed: bool, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(SIZE.0), px(SIZE.1))))),
        titlebar: None,
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        inactive_frame_interval: None,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let window = cx.open_window(options, |_, cx| cx.new(|_| Ghost { height: 18. }));
    let (send, mut carets) = mpsc::unbounded::<Option<CGRect>>();
    std::thread::spawn(move || if feed { read_feed(send) } else { follow(on, send) });
    cx.spawn(async move |cx| {
        let window = window.await?;
        let panel = window.update(cx, |_, window, _| native(window))?;
        make_passive(&panel);
        let frame = panel.frame();
        log(&format!("overlay window={} pid={} size={}x{} ignores_mouse={}", panel.windowNumber(), std::process::id(), frame.size.width, frame.size.height, panel.ignoresMouseEvents()));
        while let Some(caret) = carets.next().await {
            let Some(rect) = caret else {
                panel.orderOut(None);
                continue;
            };
            place(&panel, rect);
            if !panel.isVisible() {
                panel.orderFrontRegardless();
            }
            let height = rect.size.height.clamp(8., 40.) as f32;
            window.update(cx, |ghost, _, cx| {
                if ghost.height != height {
                    ghost.height = height;
                    cx.notify();
                }
            })?;
        }
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

fn read_feed(send: mpsc::UnboundedSender<Option<CGRect>>) {
    let socket = UdpSocket::bind(FEED).expect("feed port");
    let mut buffer = [0; 128];
    while let Ok(length) = socket.recv(&mut buffer) {
        let numbers: Vec<f64> = String::from_utf8_lossy(&buffer[..length]).split(' ').filter_map(|n| n.parse().ok()).collect();
        let caret = (numbers.len() == 3).then(|| CGRect::new((numbers[0], numbers[1]).into_point(), (0., numbers[2]).into_size()));
        if send.unbounded_send(caret).is_err() {
            return;
        }
    }
}

trait Pair {
    fn into_point(self) -> objc2_core_foundation::CGPoint;
    fn into_size(self) -> objc2_core_foundation::CGSize;
}
impl Pair for (f64, f64) {
    fn into_point(self) -> objc2_core_foundation::CGPoint {
        objc2_core_foundation::CGPoint::new(self.0, self.1)
    }
    fn into_size(self) -> objc2_core_foundation::CGSize {
        objc2_core_foundation::CGSize::new(self.0, self.1)
    }
}

/// Asks for the cursor about 60 times a second. A log line appears whenever the answer changes kind.
fn follow(on: Arc<AtomicBool>, send: mpsc::UnboundedSender<Option<CGRect>>) {
    let mut last_rect = None;
    let mut last_line = String::new();
    let mut failing: HashMap<i32, (Instant, u8)> = HashMap::new();
    let mut times: Vec<u128> = Vec::new();
    loop {
        std::thread::sleep(POLL);
        let active = on.load(Ordering::Relaxed);
        let started = Instant::now();
        let answer = if !active {
            Err("overlay is off".to_string())
        } else if !ax::trusted() {
            Err("permission missing".to_string())
        } else {
            ax::caret(None)
        };
        let front = ax::front_app();
        if answer.is_ok() {
            times.push(started.elapsed().as_micros());
            if times.len() == 600 {
                times.sort_unstable();
                log(&format!("overlay: finding the cursor took {} us (median), {} us (95th percentile)", times[300], times[570]));
                times.clear();
            }
        }
        if let (Err(reason), Some((pid, _))) = (&answer, &front)
            && reason.starts_with("no ")
        {
            // Web-based apps answer only after being asked; try the gentle request first.
            let (since, step) = failing.entry(*pid).or_insert((Instant::now(), 0));
            if *step == 0 {
                log(&format!("overlay: AXManualAccessibility -> {}", ax::wake(*pid, "AXManualAccessibility")));
                *step = 1;
            } else if *step == 1 && since.elapsed() > Duration::from_secs(3) {
                log(&format!("overlay: AXEnhancedUserInterface -> {}", ax::wake(*pid, "AXEnhancedUserInterface")));
                *step = 2;
            }
        }
        let app = front.map(|(_, name)| name).unwrap_or_default();
        let line = match &answer {
            Ok(caret) => format!("overlay: {app}: found by {}", caret.route),
            Err(reason) => format!("overlay: {app}: {reason}"),
        };
        if line != last_line {
            log(&line);
            last_line = line;
        }
        let rect = answer.ok().map(|caret| caret.rect);
        if rect != last_rect {
            last_rect = rect;
            if send.unbounded_send(rect).is_err() {
                return;
            }
        }
    }
}
