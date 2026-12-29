//! Proves insertion, checking and the clipboard's return in a window of our own at the back.
//! macOS answers accessibility questions about our own process on the asking thread, so all of this stays on
//! the main thread. Crossing into another app needs the permission and stays unproven here.
//! It sends no keys, never takes focus and uses a private clipboard, so the owner can keep working.
use crate::{SAMPLE_AT, ax::{self, Field}, clipboard::{Kind, Loan, Snapshot}, insert::{self, Landing, Plan, Reason, SAMPLE}, keys, notices::Watch, pump};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_core_foundation::CGPoint;
use objc2_foundation::{NSArray, NSData, NSPoint, NSRange, NSRect, NSSize, NSString, ns_string};
use std::{cell::Cell, hash::{DefaultHasher, Hash, Hasher}, process::Command, sync::mpsc, time::{Duration, Instant}};

/// macOS adds this format itself when it sees plain text. The other formats are what was really copied.
const DERIVED: &str = "public.utf16-external-plain-text";

/// Describes a clipboard for a reader in another process: every copied format with its size and a hash.
pub fn describe(name: &str) -> String {
    let board = NSPasteboard::pasteboardWithName(&NSString::from_str(name));
    let mut lines = Vec::new();
    for (index, item) in board.pasteboardItems().iter().flat_map(|items| items.iter()).enumerate() {
        for kind in item.types().iter().filter(|kind| kind.to_string() != DERIVED) {
            let bytes = item.dataForType(&kind).map(|data| data.to_vec()).unwrap_or_default();
            let mut hash = DefaultHasher::new();
            bytes.hash(&mut hash);
            lines.push(format!("{index} {kind} {} {:x}", bytes.len(), hash.finish()));
        }
    }
    lines.join("\n")
}

fn from_outside(board: &NSPasteboard) -> String {
    let output = Command::new(std::env::current_exe().expect("own path")).args(["describe", &board.name().to_string()]).output().expect("second process");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn fill(board: &NSPasteboard, items: &[&[(&str, &[u8])]]) {
    board.clearContents();
    let items: Vec<_> = items
        .iter()
        .map(|formats| {
            let item = NSPasteboardItem::new();
            for (kind, bytes) in *formats {
                item.setData_forType(&NSData::with_bytes(bytes), &NSString::from_str(kind));
            }
            objc2::runtime::ProtocolObject::from_retained(item)
        })
        .collect();
    assert!(board.writeObjects(&NSArray::from_retained_slice(&items)), "test clipboard");
}

/// Runs one part: `1` and `2` are Apple's two text engines, anything else is the rest.
pub fn run(part: &str, mtm: MainThreadMarker) -> bool {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    let failures = Cell::new(0);
    let check = |name: &str, right: bool, seen: String| {
        failures.set(failures.get() + !right as i32);
        println!("{} {name}: {seen}", if right { "PASS" } else { "FAIL" });
    };
    let frame = NSRect::new(NSPoint::new(SAMPLE_AT.0, SAMPLE_AT.1), NSSize::new(620., 300.));
    let main_height = NSScreen::screens(mtm).firstObject().map_or(0., |s| s.frame().size.height);
    let own_pid = std::process::id() as i32;
    let window = || {
        let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, NSWindowStyleMask::Titled, NSBackingStoreType::Buffered, false) };
        unsafe { window.setReleasedWhenClosed(false) };
        window
    };
    // A point well inside the field, counted from the top left of the main screen.
    let inside = CGPoint::new(frame.origin.x + 40., main_height - frame.origin.y - frame.size.height + 16.);
    let field = move || -> Option<Field> { ax::field_at_point(own_pid, inside.x as f32, inside.y as f32).ok() };
    let plan = |always_paste| insert::plan_for(field(), SAMPLE, always_paste);

    for new_engine in [false, true].into_iter().filter(|new| part == if *new { "2" } else { "1" }) {
        let engine = if new_engine { "text engine 2" } else { "text engine 1" };
        let window = window();
        let text = NSTextView::textViewUsingTextLayoutManager(new_engine, mtm);
        // Without this the view shrinks to its text, and the test point would hit the window.
        text.setVerticallyResizable(false);
        text.setFrame(NSRect::new(NSPoint::new(0., 0.), frame.size));
        window.setContentView(Some(&text));
        window.orderBack(None);
        pump(&app, Duration::from_millis(300));
        let start = |content: &str, at: usize, length: usize| {
            text.setString(&NSString::from_str(content));
            text.setSelectedRange(NSRange::new(at, length));
            pump(&app, Duration::from_millis(40));
        };

        start("één twee", 3, 0);
        let done = matches!(plan(false), Plan::Done(Landing::Landed));
        check(&format!("{engine}, written at the cursor and confirmed"), done && text.string().to_string() == format!("één{SAMPLE} twee"), format!("confirmed {done}"));

        start("één WEG twee", 4, 3);
        let done = matches!(plan(false), Plan::Done(Landing::Landed));
        check(&format!("{engine}, selected text is replaced"), done && text.string().to_string() == format!("één {SAMPLE} twee"), format!("confirmed {done}"));

        start(SAMPLE, 0, 0);
        let done = matches!(plan(false), Plan::Done(Landing::Landed));
        check(&format!("{engine}, a second copy also counts as landed"), done, format!("confirmed {done}"));

        start("vast", 0, 0);
        text.setEditable(false);
        let refused = matches!(plan(false), Plan::Paste { reason: Reason::WriteRefused(_) | Reason::WriteIgnored | Reason::NoField, .. });
        check(&format!("{engine}, a locked field falls back to pasting"), refused && text.string().to_string() == "vast", format!("falls back {refused}"));
        text.setEditable(true);

        // The whole paste except the key press: loan, read by the field, check, return.
        let picture: Vec<u8> = (0..200_000u32).map(|n| (n * 31 % 251) as u8).collect();
        let image: [(&str, &[u8]); 2] = [("public.png", &picture), ("public.tiff", &picture)];
        let copied: [(&str, Kind, Vec<&[(&str, &[u8])]>); 4] = [
            ("formatted text", Kind::FormattedText, vec![&[("public.rtf", br"{\rtf1 \b vet}"), ("public.html", b"<b>vet</b>"), ("public.utf8-plain-text", b"vet")]]),
            ("an image", Kind::Image, vec![&image]),
            ("two files", Kind::File, vec![&[("public.file-url", b"file:///tmp/a.txt"), ("public.utf8-plain-text", b"a.txt")], &[("public.file-url", b"file:///tmp/b.txt")]]),
            ("an empty clipboard", Kind::Empty, vec![]),
        ];
        for (name, kind, items) in copied {
            let board = NSPasteboard::pasteboardWithUniqueName();
            fill(&board, &items);
            let before = from_outside(&board);
            start("één twee", 3, 0);
            let (field, count) = match plan(true) {
                Plan::Paste { reason: Reason::AlwaysPaste, field: Some(field), before } => (field, before),
                other => {
                    check(&format!("{engine}, paste over {name}"), false, format!("{other:?}"));
                    continue;
                }
            };
            let sent = Instant::now();
            let loan = Loan::new(board.clone(), SAMPLE).expect("loan");
            let unread = loan.first_read(sent).is_none();
            text.readSelectionFromPasteboard(&board);
            let read = loan.first_read(sent);
            let landing = insert::landed(&field, SAMPLE, count);
            let pasted = text.string().to_string() == format!("één{SAMPLE} twee");
            let returned = loan.give_back();
            let after = from_outside(&board);
            check(
                &format!("{engine}, paste over {name}"),
                unread && read.is_some() && landing == Landing::Landed && pasted && returned.kind == kind && returned.same && before == after,
                format!("read noticed {}, {landing:?}, {} items in {} formats, same for us {}, same for another process {}", read.is_some(), returned.items, returned.formats, returned.same, before == after),
            );
            board.clearContents();
        }
        window.close();
    }

    if part == "1" || part == "2" {
        return failures.get() == 0;
    }

    // Somebody copies something new while the text is on loan.
    let board = NSPasteboard::pasteboardWithUniqueName();
    fill(&board, &[&[("public.utf8-plain-text", b"oud")]]);
    let loan = Loan::new(board.clone(), SAMPLE).expect("loan");
    fill(&board, &[&[("public.utf8-plain-text", b"nieuw")]]);
    let returned = loan.give_back();
    let kept = Snapshot::take(&board).kind() == Kind::PlainText && board.stringForType(unsafe { NSPasteboardTypeString }).is_some_and(|s| s.to_string() == "nieuw");
    check("a newer copy stays on the clipboard", returned.newer_copy && !returned.same && kept, format!("kept {kept}"));
    board.clearContents();

    // A password field.
    let password_window = window();
    let password = NSSecureTextField::new(mtm);
    password.setFrame(NSRect::new(NSPoint::new(0., 0.), frame.size));
    password.setStringValue(ns_string!("geheim"));
    password_window.setContentView(Some(&password));
    password_window.orderBack(None);
    pump(&app, Duration::from_millis(300));
    let kept = [false, true].map(|always| matches!(plan(always), Plan::Keep(Reason::Password)));
    check("a password field is refused", kept == [true, true] && password.stringValue().to_string() == "geheim", format!("{kept:?}"));
    password_window.close();

    // The keys, looked at the way an app sees them, without sending them.
    let events = keys::paste_keys(keys::v_key()).map(|events| events.map(|event| NSEvent::eventWithCGEvent(&event)));
    let press = events.as_ref().and_then(|events| events[1].as_ref());
    let letters = press.and_then(|event| event.charactersIgnoringModifiers()).map(|s| s.to_string());
    let command = press.is_some_and(|event| event.modifierFlags().contains(NSEventModifierFlags::Command) && !event.modifierFlags().contains(NSEventModifierFlags::Option));
    check("the paste keys read as Command+V on this layout", letters.as_deref() == Some("v") && command, format!("{letters:?} on key {}", keys::v_key()));

    // Change notices from our own field.
    let notice_window = window();
    let text = NSTextView::textViewUsingTextLayoutManager(true, mtm);
    text.setFrame(NSRect::new(NSPoint::new(0., 0.), frame.size));
    notice_window.setContentView(Some(&text));
    notice_window.orderBack(None);
    notice_window.makeFirstResponder(Some(&text));
    pump(&app, Duration::from_millis(300));
    let (send, answer) = mpsc::channel();
    let (ready, started) = mpsc::channel();
    std::thread::spawn(move || {
        let watch = Watch::new(own_pid);
        let _ = ready.send(());
        let _ = send.send(watch.map(|watch| watch.listen(Duration::from_millis(1200)).0).map_err(|e| e.0));
    });
    while started.try_recv().is_err() {
        pump(&app, Duration::from_millis(1));
    }
    for _ in 0..10 {
        unsafe { text.insertText_replacementRange(ns_string!("a"), NSRange::new(usize::MAX >> 1, 0)) };
        pump(&app, Duration::from_millis(30));
    }
    let heard = loop {
        match answer.try_recv() {
            Ok(heard) => break heard,
            Err(_) => pump(&app, Duration::from_millis(1)),
        }
    };
    check("change notices arrive for ten changes", heard.is_ok_and(|n| n >= 10), format!("{heard:?} notices"));
    notice_window.close();

    failures.get() == 0
}

/// A window at the back with some text, for Steno's own check of the whole app.
pub fn wait(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    let frame = NSRect::new(NSPoint::new(SAMPLE_AT.0, SAMPLE_AT.1), NSSize::new(620., 300.));
    let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, NSWindowStyleMask::Titled, NSBackingStoreType::Buffered, false) };
    let text = NSTextView::textViewUsingTextLayoutManager(true, mtm);
    text.setString(ns_string!("één twee"));
    window.setContentView(Some(&text));
    window.orderBack(None);
    window.makeFirstResponder(Some(&text));
    pump(&app, Duration::from_secs(12));
}
