//! A plain AppKit window with a text field. It types into its own field, tells the overlay where the
//! cursor is, and measures what the overlay does. Start the app with `--selftest overlay` first.
#[path = "../ax.rs"]
mod ax;
#[path = "../clipboard.rs"]
mod clipboard;
#[allow(dead_code)]
#[path = "../insert.rs"]
mod insert;
#[path = "insert_test.rs"]
mod insert_test;
#[allow(dead_code)]
#[path = "../keys.rs"]
mod keys;
#[path = "../notices.rs"]
mod notices;

use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEventMask, NSFont, NSScreen, NSTextInputClient, NSTextView, NSWindow, NSWindowStyleMask,
};
use objc2_core_foundation::{CFDictionary, CFString, CGPoint, CGRect};
use objc2_core_graphics::{CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowBounds};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRange, NSRect, NSSize, NSString};
use std::{io::Write, net::UdpSocket, sync::mpsc, time::{Duration, Instant}};

const LOG: &str = "/tmp/steno-prototype.log";
const STEPS: usize = 240;
/// Where the insertion test puts its window.
const SAMPLE_AT: (f64, f64) = (200., 260.);

fn log(line: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(LOG) {
        let _ = writeln!(file, "{line}");
    }
}

fn pump(app: &NSApplication, time: Duration) {
    let end = Instant::now() + time;
    while Instant::now() < end {
        let until = NSDate::dateWithTimeIntervalSinceNow(0.001);
        let event = app.nextEventMatchingMask_untilDate_inMode_dequeue(NSEventMask::Any, Some(&until), unsafe { NSDefaultRunLoopMode }, true);
        if let Some(event) = event {
            app.sendEvent(&event);
        }
    }
}

/// Where macOS itself says the overlay window is. Asks about that one window only.
fn overlay_origin(window: u32) -> Option<CGPoint> {
    let list = CGWindowListCopyWindowInfo(CGWindowListOption::OptionIncludingWindow, window)?;
    if list.count() == 0 {
        return None;
    }
    let info: &CFDictionary = unsafe { list.value_at_index(0).cast::<CFDictionary>().as_ref()? };
    let key: *const CFString = unsafe { kCGWindowBounds };
    let bounds = unsafe { info.value(key.cast()).cast::<CFDictionary>().as_ref()? };
    let mut rect = CGRect::default();
    unsafe { CGRectMakeWithDictionaryRepresentation(Some(bounds), &mut rect) }.then_some(rect.origin)
}

fn percentile(values: &mut [f64], part: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(((values.len() as f64 - 1.) * part) as usize).copied().unwrap_or(f64::NAN)
}

/// Compares the cursor `ax` finds with the line it is really on. The window stays at the back and never takes focus.
fn positions(mtm: MainThreadMarker) -> bool {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    let frame = NSRect::new(NSPoint::new(200., 260.), NSSize::new(620., 300.));
    let main_height = NSScreen::screens(mtm).firstObject().map_or(0., |s| s.frame().size.height);
    let own_pid = std::process::id() as i32;
    let mut all_right = true;
    // Text, cursor, and the line it is on. No line means there is nothing to measure from, so no answer is right.
    let cases = [
        ("woord woord", 11, Some(0.)),
        ("a\nb\nwoord", 9, Some(2.)),
        ("a\nwoord woord\nc", 7, Some(1.)),
        ("woord\nwoord", 5, Some(0.)),
        ("woord\nwoord", 6, Some(1.)),
        ("woord\n", 6, Some(1.)),
        ("woord\n\nwoord", 6, Some(1.)),
        ("woord", 0, Some(0.)),
        ("", 0, None),
    ];
    for new_engine in [false, true] {
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, NSWindowStyleMask::Titled, NSBackingStoreType::Buffered, false)
        };
        unsafe { window.setReleasedWhenClosed(false) };
        let text = NSTextView::textViewUsingTextLayoutManager(new_engine, mtm);
        text.setFrame(NSRect::new(NSPoint::new(0., 0.), frame.size));
        text.setFont(Some(&NSFont::systemFontOfSize(18.)));
        window.setContentView(Some(&text));
        window.orderBack(None);
        pump(&app, Duration::from_millis(300));
        for (content, at, line) in cases {
            text.setString(&NSString::from_str(content));
            text.setSelectedRange(NSRange::new(at, 0));
            pump(&app, Duration::from_millis(60));
            let first = unsafe { text.firstRectForCharacterRange_actualRange(NSRange::new(0, 0), std::ptr::null_mut()) };
            let top = main_height - first.origin.y - first.size.height;
            let (send, answers) = mpsc::channel();
            let (x, y) = (first.origin.x as f32 + 2., top as f32 + 8.);
            std::thread::spawn(move || send.send(ax::caret_at_point(own_pid, x, y)));
            let found = loop {
                match answers.try_recv() {
                    Ok(found) => break found,
                    Err(_) => pump(&app, Duration::from_millis(1)),
                }
            };
            let off = found.as_ref().ok().map(|caret| (caret.rect.origin.y - top) / first.size.height);
            let right = match (off, line) {
                (Some(off), Some(line)) => (off - line).abs() < 0.1,
                (None, None) => true,
                _ => false,
            };
            all_right &= right;
            println!("{} engine {} {content:?} at {at}: line {line:?}, found {off:?} {}", if right { "PASS" } else { "FAIL" }, new_engine as u8 + 1, found.map_or_else(|e| e, |c| c.route.into()));
        }
        window.close();
    }
    all_right
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("describe") {
        println!("{}", insert_test::describe(&std::env::args().nth(2).expect("clipboard name")));
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("wait") {
        insert_test::wait(MainThreadMarker::new().expect("main thread"));
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("insert") {
        let right = insert_test::run(&std::env::args().nth(2).unwrap_or_default(), MainThreadMarker::new().expect("main thread"));
        std::process::exit(!right as i32);
    }
    if std::env::args().nth(1).as_deref() == Some("positions") {
        let right = positions(MainThreadMarker::new().expect("main thread"));
        std::process::exit(!right as i32);
    }
    let overlay: u32 = std::env::args().nth(1).and_then(|n| n.parse().ok()).expect("overlay window number");
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app.finishLaunching();
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable;
    let frame = NSRect::new(NSPoint::new(200., 260.), NSSize::new(620., 460.));
    let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, style, NSBackingStoreType::Buffered, false) };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str("Steno field test"));
    let text = NSTextView::initWithFrame(NSTextView::alloc(mtm), frame);
    text.setFont(Some(&NSFont::systemFontOfSize(18.)));
    window.setContentView(Some(&text));
    window.makeKeyAndOrderFront(None);
    window.makeFirstResponder(Some(&text));
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    pump(&app, Duration::from_millis(1200));
    let was_active = app.isActive() && window.isKeyWindow();
    log(&format!("field test: active and key before the overlay shows: {was_active}"));

    let socket = UdpSocket::bind("127.0.0.1:0").expect("socket");
    let main_height = NSScreen::screens(mtm).firstObject().map_or(0., |s| s.frame().size.height);
    let own_pid = std::process::id() as i32;
    let (ask, questions) = mpsc::channel::<()>();
    let (answer, answers) = mpsc::channel();
    std::thread::spawn(move || {
        while questions.recv().is_ok() {
            let started = Instant::now();
            let _ = answer.send((ax::caret(Some(own_pid)), started.elapsed()));
        }
    });

    let (mut lag, mut query, mut error) = (Vec::new(), Vec::new(), Vec::new());
    let (mut late, mut lost_focus, mut blocked_click, mut hits, mut ax_failures) = (0, 0, 0, 0, 0);
    let mut reason = String::new();
    let begun = Instant::now();
    let mut steps = 0;
    for step in 0..STEPS {
        if begun.elapsed() > Duration::from_secs(40) {
            break;
        }
        steps += 1;
        let piece = if step % 30 == 29 { "\n" } else { "woord " };
        unsafe { text.insertText_replacementRange(&NSString::from_str(piece), NSRange::new(usize::MAX >> 1, 0)) };
        if step == STEPS / 2 {
            window.setFrameOrigin(NSPoint::new(420., 330.));
        }
        pump(&app, Duration::from_millis(4));

        // What AppKit itself says, to judge the accessibility answer by.
        let selection = text.selectedRange();
        let truth = unsafe { text.firstRectForCharacterRange_actualRange(NSRange::new(selection.location, 0), std::ptr::null_mut()) };
        let truth_top = main_height - truth.origin.y - truth.size.height;
        let _ = ask.send(());
        let found = loop {
            match answers.try_recv() {
                Ok(found) => break found,
                Err(_) => pump(&app, Duration::from_millis(1)),
            }
        };
        let (x, y, height) = match found {
            (Ok(caret), time) => {
                query.push(time.as_secs_f64() * 1e3);
                let x = caret.rect.origin.x + caret.rect.size.width;
                error.push((x - truth.origin.x).abs().max((caret.rect.origin.y - truth_top).abs()));
                (x, caret.rect.origin.y, caret.rect.size.height)
            }
            (Err(why), _) => {
                ax_failures += 1;
                reason = why;
                (truth.origin.x, truth_top, truth.size.height)
            }
        };

        let started = Instant::now();
        let _ = socket.send_to(format!("{x} {y} {height}").as_bytes(), "127.0.0.1:47811");
        let arrived = loop {
            if overlay_origin(overlay).is_some_and(|at| (at.x - x).abs() <= 1. && (at.y - y).abs() <= 1.) {
                break true;
            }
            if started.elapsed() > Duration::from_millis(250) {
                break false;
            }
            std::thread::sleep(Duration::from_micros(300));
        };
        if arrived { lag.push(started.elapsed().as_secs_f64() * 1e3) } else { late += 1 }

        pump(&app, Duration::from_millis(25));
        if !(app.isActive() && window.isKeyWindow()) {
            lost_focus += 1;
        }
        // Which window a click would land on, right on top of the grey text.
        let point = NSPoint::new(x + 30., main_height - y - height / 2.);
        if NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(point, 0, mtm) == window.windowNumber() {
            hits += 1;
        } else if window.frame().origin.x + window.frame().size.width > point.x {
            blocked_click += 1;
        }
    }
    let typed = text.string().length();
    log(&format!("field test: {steps} steps, {typed} characters typed; not in place within 250 ms: {late}"));
    log(&format!("field test: overlay lag ms median {:.1}, p95 {:.1}, worst {:.1}", percentile(&mut lag, 0.5), percentile(&mut lag, 0.95), percentile(&mut lag, 1.)));
    log(&format!("field test: focus lost in {lost_focus} steps; clicks reach the field in {hits}, blocked in {blocked_click}"));
    log(&format!("field test: accessibility answers {}, failures {ax_failures} {reason}", query.len()));
    log(&format!("field test: accessibility ms median {:.2}, p95 {:.2}; error px median {:.2}, worst {:.2}", percentile(&mut query, 0.5), percentile(&mut query, 0.95), percentile(&mut error, 0.5), percentile(&mut error, 1.)));
    log("READY overlay over the field");
    pump(&app, Duration::from_secs(4));
    log("DONE field test");
}
