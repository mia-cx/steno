//! Tests the app on itself. Mouse and scroll events go straight into our own window, never through macOS.
use crate::{log, open_boards, open_transcript, overlay::native, transcript::{Place, Transcript}};
use gpui_kit::*;
use objc2_app_kit::{NSApplication, NSWindowOcclusionState, NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;
use std::time::{Duration, Instant};
use tray_icon::{TrayIcon, menu::{ContextMenu, Menu}};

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
fn choose(menu: &Menu, index: isize) -> bool {
    let Some(menu) = (unsafe { menu.ns_menu().cast::<objc2_app_kit::NSMenu>().as_ref() }) else { return false };
    menu.performActionForItemAtIndex(index);
    true
}

pub fn menu(tray: TrayIcon, menu: Menu, cx: &mut App) {
    cx.spawn(async move |cx| {
        wait(cx, 1500).await;
        let mtm = objc2::MainThreadMarker::new().expect("main thread");
        let visible = || NSApplication::sharedApplication(mtm).windows().iter().filter(|w| w.isVisible() && w.styleMask().contains(objc2_app_kit::NSWindowStyleMask::Closable)).count();
        check("starts with no window", visible() == 0);
        check("no Dock icon (accessory app)", NSApplication::sharedApplication(mtm).activationPolicy().0 == 1);
        check("menu bar item exists", tray.rect().is_some_and(|r| r.size.width > 0));
        for round in 1..=2 {
            check(&format!("menu action runs, round {round}"), choose(&menu, 0));
            wait(cx, 1500).await;
            check(&format!("transcript window opens, round {round}"), visible() == 1);
            for window in NSApplication::sharedApplication(mtm).windows().iter().filter(|w| w.isVisible() && w.styleMask().contains(objc2_app_kit::NSWindowStyleMask::Closable)) {
                window.performClose(None);
            }
            wait(cx, 1500).await;
            check(&format!("app still runs with no window, round {round}"), visible() == 0);
            check(&format!("still no Dock icon, round {round}"), NSApplication::sharedApplication(mtm).activationPolicy().0 == 1);
        }
        log(&format!("MEMORY in the menu bar only: {} MB", memory_mb()));
        log("DONE");
        cx.update(|cx| cx.quit());
    })
    .detach();
}
