//! Tests the app on itself. Mouse and scroll events go straight into our own window, never through macOS.
use crate::{
    access::Status, ax::Reply, clipboard::{Kind, Returned}, insert::{Landing, Reason, Route}, log, menu::StenoMenu, open_boards, open_transcript, overlay::native,
    results::{Accept, AppResult, GreyText, Hold, Insertion, Notices, Pass, Results}, settings::Settings, steno::{Event, Hands, Page, Steno, insert_into}, transcript::{Place, Transcript},
};
use global_hotkey::{HotKeyState, hotkey::{self, Code, HotKey}};
use gpui_kit::*;
use objc2_app_kit::{NSApplication, NSWindowOcclusionState, NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;
use std::time::{Duration, Instant};
use tray_icon::menu::{ContextMenu, Menu};

fn memory_mb() -> u64 {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    unsafe { libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut info).cast()) };
    info.ri_phys_footprint / 1_048_576
}

fn check(name: &str, ok: bool) {
    log(&format!("{} {name}", if ok { "PASS" } else { "FAIL" }));
}

async fn wait(cx: &AsyncApp, milliseconds: u64) {
    cx.background_executor().timer(Duration::from_millis(milliseconds)).await;
}

/// A byte on a character boundary, about a third into the turn, right after a space.
fn some_byte(text: &str) -> usize {
    text.match_indices(' ').nth(text.matches(' ').count() / 3).map_or(0, |(i, _)| i + 1)
}

fn send(window: AnyWindowHandle, event: impl InputEvent, cx: &mut AsyncApp) -> Result<()> {
    window.update(cx, |_, window, cx| {
        window.dispatch_event(event.to_platform_input(), cx);
    })
}

/// Behind the lock screen macOS calls every window hidden and GPUI stops drawing. This asks GPUI for
/// frames the way AppKit does, so layout, text and Metal still run; only the display's pacing is missing.
fn draw_while_hidden(window: AnyWindowHandle, cx: &mut AsyncApp) -> Result<()> {
    let native = window.update(cx, |_, window, _| native(window))?;
    let visible = move || native.occlusionState().contains(NSWindowOcclusionState::Visible);
    log(&format!("window visible: {}", visible()));
    cx.spawn(async move |cx| {
        let native = window.update(cx, |_, window, _| crate::overlay::native(window))?;
        let view = native.contentView().and_then(|view| view.subviews().firstObject().or(Some(view))).expect("GPUI view");
        loop {
            wait(cx, 8).await;
            window.update(cx, |_, _, _| {})?; // stops when the window closes
            if !visible()
                && let Some(layer) = view.layer()
            {
                let _: () = unsafe { objc2::msg_send![&*view, displayLayer: &*layer] };
            }
        }
        #[allow(unreachable_code)]
        anyhow::Ok(())
    })
    .detach();
    Ok(())
}

struct Frames {
    window: AnyWindowHandle,
    before: gpui::profiler::FrameDurationSnapshot,
    started: Instant,
}

impl Frames {
    fn start(window: AnyWindowHandle, cx: &mut AsyncApp) -> Result<Self> {
        let before = window.update(cx, |_, window, _| window.frame_duration_snapshot())?;
        Ok(Self { window, before, started: Instant::now() })
    }

    fn report(self, name: &str, cx: &mut AsyncApp) -> Result<()> {
        let after = self.window.update(cx, |_, window, _| window.frame_duration_snapshot())?;
        let (mut draw, mut gap) = (after.draw_duration_histogram, after.present_interval_histogram);
        draw.subtract(self.before.draw_duration_histogram).ok();
        gap.subtract(self.before.present_interval_histogram).ok();
        let ms = |ns: u64| ns as f64 / 1e6;
        log(&format!(
            "FRAMES {name}: {} drawn in {:.1} s; draw ms median {:.2}, p99 {:.2}, worst {:.2}; gap ms median {:.2}, p99 {:.2}, worst {:.2} ({} gaps)",
            draw.len(), self.started.elapsed().as_secs_f64(),
            ms(draw.value_at_quantile(0.5)), ms(draw.value_at_quantile(0.99)), ms(draw.max()),
            ms(gap.value_at_quantile(0.5)), ms(gap.value_at_quantile(0.99)), ms(gap.max()), gap.len(),
        ));
        Ok(())
    }
}

/// Scrolls by real scroll events, one per frame, until `done`.
async fn scroll(window: AnyWindowHandle, view: &Entity<Transcript>, step: f32, done: impl Fn(&Transcript) -> bool, cx: &mut AsyncApp) -> Result<()> {
    for _ in 0..1500 {
        if view.read_with(cx, |this, _| done(this)) {
            return Ok(());
        }
        let (tell, frame) = futures::channel::oneshot::channel();
        window.update(cx, |_, window, cx| {
            let position = point(px(400.), px(300.));
            window.dispatch_event(ScrollEvent { position, delta: ScrollDelta::Pixels(point(px(0.), px(step))), ..Default::default() }.to_platform_input(), cx);
            window.on_next_frame(move |_, _| {
                let _ = tell.send(());
            });
        })?;
        futures::future::select(frame, Box::pin(cx.background_executor().timer(Duration::from_millis(200)))).await;
    }
    log("scroll gave up after 1500 frames");
    Ok(())
}

/// Drags from one place to a later one, holding the pointer below the list so that it scrolls by itself.
async fn drag(window: AnyWindowHandle, view: &Entity<Transcript>, from: Place, to: Place, cx: &mut AsyncApp) -> Result<bool> {
    let Some(start) = view.read_with(cx, |this, _| this.position_of(from)) else { return Ok(false) };
    send(window, MouseDownEvent { button: MouseButton::Left, position: start, click_count: 1, ..Default::default() }, cx)?;
    let hold = |position| MouseMoveEvent { position, pressed_button: Some(MouseButton::Left), modifiers: Modifiers::default() };
    let below = view.read_with(cx, |this, _| this.list.viewport_bounds().bottom()) + px(10.);
    for _ in 0..1000 {
        if let Some(end) = view.read_with(cx, |this, _| this.position_of(to).filter(|p| p.y < this.list.viewport_bounds().bottom() - px(40.))) {
            send(window, hold(end), cx)?;
            send(window, MouseUpEvent { button: MouseButton::Left, position: end, ..Default::default() }, cx)?;
            return Ok(true);
        }
        send(window, hold(point(px(400.), below)), cx)?;
        wait(cx, 16).await;
    }
    Ok(false)
}

/// Copies through a private pasteboard, so the owner's clipboard stays as it is.
fn through_pasteboard(text: &str) -> String {
    let board = NSPasteboard::pasteboardWithUniqueName();
    board.clearContents();
    let kind = unsafe { NSPasteboardTypeString };
    board.setString_forType(&NSString::from_str(text), kind);
    let back = board.stringForType(kind).map(|s| s.to_string()).unwrap_or_default();
    board.clearContents();
    back
}

pub fn transcript(cx: &mut App) {
    cx.spawn(async move |cx| {
        if let Err(error) = run_transcript(cx).await {
            log(&format!("FAIL transcript test stopped: {error}"));
        }
        log("DONE");
        cx.update(|cx| cx.quit());
    })
    .detach();
}

async fn run_transcript(cx: &mut AsyncApp) -> Result<()> {
    log(&format!("MEMORY before the window: {} MB", memory_mb()));
    let (window, view) = cx.update(open_transcript).await?;
    wait(cx, 1000).await;
    draw_while_hidden(window, cx)?;
    wait(cx, 500).await;
    window.update(cx, |_, window, _| log(&format!("window={} scale={}", native(window).windowNumber(), window.scale_factor())))?;
    log(&format!("MEMORY with 2,000 turns: {} MB", memory_mb()));

    let frames = Frames::start(window, cx)?;
    wait(cx, 8000).await;
    frames.report("following the end, 20 words a second", cx)?;
    check("still follows the end", view.read_with(cx, |this, _| this.list.is_following_tail()));

    // Known places, chosen from the data, so the expected text does not depend on the code under test.
    let (from, to, expected) = view.read_with(cx, |this, _| {
        let place = |turn: usize| Place { turn, byte: some_byte(&this.turns[turn]) };
        let (from, to) = (place(1002), place(1053));
        let mut expected = this.turns[1002][from.byte..].to_string();
        for turn in 1003..1053 {
            expected.push('\n');
            expected.push_str(&this.turns[turn]);
        }
        expected.push('\n');
        expected.push_str(&this.turns[1053][..to.byte]);
        (from, to, expected)
    });
    view.update(cx, |this, cx| {
        this.list.scroll_to(ListOffset { item_ix: 1000, offset_in_item: px(0.) });
        cx.notify();
    });
    wait(cx, 300).await;

    let frames = Frames::start(window, cx)?;
    let reached = drag(window, &view, from, to, cx).await?;
    frames.report("dragging a selection over 52 turns", cx)?;
    check("the drag reached its end", reached);
    check("selection starts and ends at the exact characters", view.read_with(cx, |this, _| this.selection() == Some((from, to))));
    let turns_at_selection = view.read_with(cx, |this, _| this.turns.len());

    let frames = Frames::start(window, cx)?;
    scroll(window, &view, 1200., |this| this.list.logical_scroll_top().item_ix == 0, cx).await?;
    frames.report("fast scroll to the start", cx)?;
    check("selection survives far away", view.read_with(cx, |this, _| this.drawn.borrow().is_empty() && this.selection() == Some((from, to))));
    let frames = Frames::start(window, cx)?;
    scroll(window, &view, -1200., |this| this.list.is_following_tail(), cx).await?;
    frames.report("fast scroll to the end", cx)?;
    log(&format!("MEMORY after scrolling through everything: {} MB", memory_mb()));

    let frames = Frames::start(window, cx)?;
    scroll(window, &view, 300., |this| this.list.logical_scroll_top().item_ix <= 1010, cx).await?;
    frames.report("scroll back to the selection", cx)?;
    wait(cx, 300).await;
    let (matches, rows) = view.read_with(cx, |this, _| {
        let drawn = this.drawn.borrow();
        let first = this.list.logical_scroll_top().item_ix;
        let whole = drawn.iter().all(|(turn, range)| *turn > from.turn && *turn < to.turn && *range == (0..this.turns[*turn].len()));
        (whole && drawn.contains_key(&(first + 1)), drawn.len())
    });
    check(&format!("the highlight is redrawn exactly on return ({rows} rows)"), matches);

    let (copied, added) = view.read_with(cx, |this, _| (this.selected_text(), this.turns.len() - turns_at_selection));
    check(&format!("copy is exact: {} characters, {} bytes, {added} turns arrived meanwhile", copied.chars().count(), copied.len()), through_pasteboard(&copied) == expected && added > 0);
    log(&format!("READY window shows the selection, first visible turn {}", view.read_with(cx, |this, _| this.list.logical_scroll_top().item_ix)));
    wait(cx, 5000).await;

    // The hard case: the selection ends inside the turn that is still being written.
    view.update(cx, |this, cx| {
        this.growing = false;
        this.list.set_follow_mode(FollowMode::Tail);
        cx.notify();
    });
    wait(cx, 300).await;
    let (from, to, expected) = view.read_with(cx, |this, _| {
        let last = this.turns.len() - 1;
        let (from, to) = (Place { turn: last - 2, byte: 0 }, Place { turn: last, byte: this.turns[last].len() });
        (from, to, this.turns[last - 2..].join("\n"))
    });
    let ends = view.read_with(cx, |this, _| (this.position_of(from), this.position_of(to)));
    if let (Some(start), Some(end)) = ends {
        send(window, MouseDownEvent { button: MouseButton::Left, position: start, click_count: 1, ..Default::default() }, cx)?;
        send(window, MouseMoveEvent { position: end, pressed_button: Some(MouseButton::Left), modifiers: Modifiers::default() }, cx)?;
        send(window, MouseUpEvent { button: MouseButton::Left, position: end, ..Default::default() }, cx)?;
    }
    view.update(cx, |this, _| this.growing = true);
    wait(cx, 3000).await;
    let (copied, grown) = view.read_with(cx, |this, _| (this.selected_text(), this.turns.len() > to.turn + 1 || this.turns[to.turn].len() > to.byte));
    check("copy stays exact when it ends in the turn being written", grown && copied == expected);

    let total = view.read_with(cx, |this, _| this.turns.len());
    log(&format!("MEMORY at the end, {total} turns: {} MB", memory_mb()));
    Ok(())
}

pub fn boards(cx: &mut App) {
    cx.spawn(async move |cx| {
        log(&format!("MEMORY before the window: {} MB", memory_mb()));
        let (window, view) = cx.update(open_boards).await?;
        wait(cx, 1000).await;
        draw_while_hidden(window, cx)?;
        wait(cx, 2000).await;
        window.update(cx, |_, window, _| log(&format!("window={}", native(window).windowNumber())))?;
        let error = view.read_with(cx, |this, cx| this.pdf.read(cx).load_error().cloned());
        check(&format!("PDF loads (error: {error:?})"), error.is_none());
        let shapes = gpui_whiteboard::Scene::from_json(crate::boards::BOARD).elements.len();
        check(&format!("whiteboard reads the JSON board ({shapes} of 4 elements)"), shapes == 4);
        log(&format!("MEMORY with whiteboard and PDF: {} MB", memory_mb()));
        log("READY page 1");
        wait(cx, 4000).await;
        view.update(cx, |this, cx| this.pdf.update(cx, |pdf, cx| pdf.go_to_page(2, cx)));
        wait(cx, 1500).await;
        log("READY page 3");
        wait(cx, 4000).await;
        log("DONE");
        cx.update(|cx| cx.quit());
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Runs the menu's own action, which is what a click does after macOS closes the menu.
fn choose(menu: &Menu, index: isize) {
    let menu = unsafe { menu.ns_menu().cast::<objc2_app_kit::NSMenu>().as_ref() }.expect("menu");
    menu.performActionForItemAtIndex(index);
}

/// The title as macOS shows it.
fn title(menu: &Menu, index: isize) -> String {
    let menu = unsafe { menu.ns_menu().cast::<objc2_app_kit::NSMenu>().as_ref() }.expect("menu");
    menu.itemAtIndex(index).map(|item| item.title().to_string()).unwrap_or_default()
}

/// Every menu item must say how things are now.
pub fn menu(cx: &mut App) {
    let (send, mut chosen) = futures::channel::mpsc::unbounded();
    let menu = StenoMenu::new(send);
    let steno = cx.new(|_| example("start"));
    cx.spawn(async move |cx| {
        wait(cx, 500).await;
        let app = NSApplication::sharedApplication(objc2::MainThreadMarker::new().expect("main thread"));
        check("no Dock icon while no window is open", app.activationPolicy().0 == 1);
        check("menu bar item exists", menu.tray.rect().is_some_and(|rect| rect.size.width > 0));
        let mut says = |state: &'static str, change: fn(&mut Steno, &mut Context<Steno>), wanted: [&str; 3], checked: bool| {
            steno.update(cx, |steno, cx| {
                steno.status = example(state).status;
                change(steno, cx);
                menu.refresh(steno);
            });
            let texts = [0, 2, 4].map(|index| title(&menu.menu, index));
            check(&format!("menu says {texts:?}, completions checked {checked}"), texts == wanted && menu.completions.is_checked() == checked);
        };
        let nothing = |_: &mut Steno, _: &mut Context<Steno>| {};
        says("start", nothing, ["System & App Protection Override ✗", "Disable Steno in TextEdit", "Fix Missing Permission…"], false);
        says("chosen", |steno, cx| steno.set_completions(true, cx), ["System & App Protection Override ✓ Chosen apps", "Disable Steno in TextEdit", "Permissions Granted"], true);
        says("all", |steno, cx| steno.toggle_app("com.apple.TextEdit", cx), ["System & App Protection Override ✓ All apps", "Enable Steno in TextEdit", "Permissions Granted"], true);
        for (index, id) in [(1, "completions"), (2, "app"), (6, "settings"), (8, "quit")] {
            choose(&menu.menu, index);
            wait(cx, 50).await;
            let got = chosen.try_recv().ok().map(|event| matches!(event, Event::Menu(got) if got == id));
            check(&format!("choosing item {index} reports {id}"), got == Some(true));
        }
        log("DONE");
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// Made-up results for looking at the window. They are never saved.
fn example(state: &str) -> Steno {
    let mut steno = Steno::new(Results::default());
    let app = |id: &str, name: &str| crate::access::App { pid: 0, id: id.into(), name: name.into() };
    steno.status = Status { everywhere: Some(state == "all"), trusted: state != "start", keys: state == "all", front: Some(app("com.apple.TextEdit", "TextEdit")), reply: Some(if state == "start" { Reply::Refused } else { Reply::Answers }), ..Default::default() };
    if state == "start" {
        return steno;
    }
    steno.status.allowed = steno.rows.iter().filter(|row| row.name != "Mail").map(|row| row.id.clone()).collect();
    let insertion = |route, landing, reason, read| Insertion { route, landing, reason, allowed: true, read_after_ms: read, clipboard: None };
    let results = [
        ("com.apple.TextEdit", insertion(Route::Written, Landing::Landed, None, None), Some(true)),
        ("com.apple.Notes", insertion(Route::Written, Landing::Landed, None, None), None),
        ("com.apple.mail", insertion(Route::Pasted, Landing::Unknown, Some(Reason::NoField), None), Some(false)),
        ("com.apple.Safari", insertion(Route::Pasted, Landing::Landed, Some(Reason::WebPage), Some(38)), None),
        ("com.apple.Terminal", insertion(Route::Pasted, Landing::Unknown, Some(Reason::WriteRefused(-25205)), Some(21)), None),
        ("com.hnc.Discord", insertion(Route::Kept, Landing::Missing, Some(Reason::Password), None), None),
    ];
    for pass in if state == "all" { vec![Pass::ChosenApps, Pass::AllApps] } else { vec![Pass::ChosenApps] } {
        let here = steno.results.passes.entry(pass).or_default();
        for (id, insertion, right) in results.clone() {
            here.apps.insert(id.into(), AppResult { insertion: Some(insertion), insertion_right: right, ..Default::default() });
        }
        let textedit = here.apps.get_mut("com.apple.TextEdit").expect("added above");
        textedit.grey_text = Some(GreyText { found_by: "cursor".into(), in_full_screen: true });
        let returned = |kind, formats, same| Returned { kind, items: 1, formats, unreadable: 0, same, newer_copy: false, read_ms: 4 };
        here.clipboard = [(Kind::FormattedText, returned(Kind::FormattedText, 5, true)), (Kind::File, returned(Kind::File, 12, false))].into();
        here.hold = Some(Hold { longest_ms: 11_400, presses: 4, apps: ["com.apple.TextEdit".into(), "com.apple.Notes".into()].into() });
        here.notices = [("com.apple.TextEdit".into(), Notices { notices: 128, presses: 61, median_ms: 9., worst_ms: 24. })].into();
        here.accept = Accept { registered: 5, accepted: 2, error: None, insertions: [("com.apple.TextEdit".into(), results[0].1.clone())].into() };
    }
    steno.results.passes.entry(Pass::NoPermission).or_default().hold = Some(Hold { longest_ms: 10_200, presses: 1, apps: ["com.apple.TextEdit".into()].into() });
    steno.last_hold = Some(Duration::from_millis(1840));
    steno.latest = Some(("Mail".into(), Ok(results[2].1.clone())));
    steno.kept = Some(crate::insert::SAMPLE);
    steno
}

/// Runs the whole app without its window or Option+Space, and lets it look only at the test app `field-test wait`.
/// The hold key's presses come from here, not from the keyboard. Arguments: that app's process, bundle ID and path.
pub fn live(arguments: &[String], cx: &mut App) {
    let pid: i32 = arguments[0].parse().expect("process");
    let test_app = arguments[2].clone();
    crate::notices::ONLY.set((pid, arguments[1].clone())).expect("set once");
    // Nobody presses this one, and it still proves that a key can be registered without a permission.
    let hold = HotKey::new(Some(hotkey::Modifiers::ALT | hotkey::Modifiers::CONTROL | hotkey::Modifiers::SHIFT | hotkey::Modifiers::META), Code::F19);
    let steno = crate::run_app(hold, false, cx);
    cx.spawn(async move |cx| {
        wait(cx, 2500).await;
        steno.read_with(cx, |steno, _| {
            check(&format!("the key registers ({:?})", steno.key_error), steno.key_error.is_none());
            check(&format!("macOS blocks an app that isn't allowed ({:?}, {:?})", steno.status.pass(), steno.status.reply), steno.status.pass() == Pass::NoPermission && steno.status.reply == Some(Reply::Refused));
        });
        steno.update(cx, |steno, cx| steno.set_completions(true, cx));
        wait(cx, 800).await;
        steno.read_with(cx, |steno, _| check(&format!("grey text says why it is hidden ({:?})", steno.sight.answer), steno.sight.answer.as_ref().is_err_and(|why| why.contains(crate::overlay::REFUSED))));
        steno.update(cx, |steno, cx| steno.handle(Event::Key(hold.id(), HotKeyState::Pressed), cx));
        wait(cx, 1000).await;
        steno.update(cx, |steno, cx| steno.handle(Event::Key(hold.id(), HotKeyState::Released), cx));
        wait(cx, 1000).await;
        steno.read_with(cx, |steno, _| {
            let held = steno.results.passes.get(&Pass::NoPermission).and_then(|results| results.hold.as_ref()).map(|hold| hold.longest_ms);
            check(&format!("a hold of a second is measured ({held:?} ms)"), held.is_some_and(|ms| (950..1200).contains(&ms)));
            let kept = steno.latest.as_ref().is_some_and(|(_, latest)| latest.as_ref().is_ok_and(|insertion| insertion.route == Route::Kept && insertion.reason == Some(Reason::NoPermission)));
            check("without a permission the text is kept for Copy", kept && steno.kept.is_some() && !steno.busy);
            check("results.json holds the same results after reading it back", Results::load() == steno.results);
        });
        // Side by side, each on its own clipboard.
        let runs = [true, false].map(|reads| {
            let test_app = test_app.clone();
            cx.spawn(async move |cx| paste_sequence(pid, test_app, reads, cx).await)
        });
        futures::future::join_all(runs).await;
        log("DONE");
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// The whole paste on a private clipboard. The test app reads it from its own process in place of Command+V.
async fn paste_sequence(pid: i32, test_app: String, reads: bool, cx: &mut AsyncApp) {
    let board = NSPasteboard::pasteboardWithUniqueName();
    let rtf = objc2_foundation::NSData::with_bytes(br"{\rtf1 \b vet}");
    board.clearContents();
    board.setData_forType(Some(&rtf), unsafe { objc2_app_kit::NSPasteboardTypeRTF });
    let name = board.name().to_string();
    let paste = move || !reads || std::process::Command::new(&test_app).args(["describe", &name]).stdout(std::process::Stdio::null()).spawn().is_ok();
    let hands = Hands { board: board.clone(), is_in_front: |_| true, paste: Box::new(paste) };
    let started = Instant::now();
    let insertion = insert_into(pid, crate::insert::SAMPLE, false, Pass::ChosenApps, false, hands, cx).await;
    let time = started.elapsed();
    let returned = insertion.clipboard.as_ref().is_some_and(|clip| clip.same && clip.kind == Kind::FormattedText);
    // A second after the read, or three seconds when nobody reads.
    let waited = if reads { insertion.read_after_ms.is_some_and(|ms| time.as_millis() as u64 >= ms + 1000) } else { insertion.read_after_ms.is_none() && time.as_secs() >= 3 };
    check(
        &format!("paste with another process reading: {reads} (read after {:?} ms, done after {} ms, clipboard back {returned})", insertion.read_after_ms, time.as_millis()),
        insertion.route == Route::Pasted && returned && waited,
    );
    board.clearContents();
}

/// Shows one page at the back with made-up results, clicks through the sidebar and stays for a capture.
/// Arguments: page, light or dark, state, and `small` for the smallest window.
pub fn window(arguments: &[String], cx: &mut App) {
    let word = |index: usize| arguments.get(index).cloned().unwrap_or_default();
    let page = match word(0).as_str() {
        "apps" => Page::Apps,
        "clipboard" => Page::Clipboard,
        "tab" => Page::Tab,
        _ => Page::Setup,
    };
    crate::look::apply(Some(if word(1) == "dark" { WindowAppearance::Dark } else { WindowAppearance::Light }), cx);
    let steno = cx.new(|_| example(&word(2)));
    let small = word(3) == "small";
    cx.spawn(async move |cx| {
        let (window, view) = cx
            .update(|cx| {
                let mut options = WindowOptions { focus: false, show: false, ..crate::settings_options(cx) };
                if small {
                    options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(None, size(px(820.), px(620.)), cx)));
                }
                open_window(options, cx, move |window, cx| cx.new(|cx| Settings::new(steno, page, window, cx)))
            })
            .await?;
        window.update(cx, |_, window, _| native(window).orderBack(None))?;
        draw_while_hidden(window, cx)?;
        wait(cx, 400).await;
        for (index, wanted) in [Page::Setup, Page::Apps, Page::Clipboard, Page::Tab].into_iter().enumerate() {
            let position = point(px(100.), px(crate::look::SIDEBAR_TOP + crate::look::SIDEBAR_ROW * (index as f32 + 0.5)));
            send(window, MouseDownEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() }, cx)?;
            send(window, MouseUpEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() }, cx)?;
            wait(cx, 100).await;
            check(&format!("a click opens {wanted:?}"), view.read_with(cx, |view, _| view.page == wanted));
        }
        view.update(cx, |view, cx| view.go(page, cx));
        wait(cx, 400).await;
        window.update(cx, |_, window, _| log(&format!("window={}", native(window).windowNumber())))?;
        wait(cx, 8000).await;
        cx.update(|cx| cx.quit());
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}
