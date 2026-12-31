//! The pill at the bottom of the screen while somebody dictates. It never takes the focus from the app being typed in.
//!
//! Its window always has the size of the largest state, and everything around the pill is transparent.
use crate::{
    look::{self, Look, symbol},
    state::{Action, Bar, Notice, Said, Shown, Steno, Why},
};
use gpui_kit::{
    component::{live_region::LiveRegion, theme::Theme},
    *,
};
use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSPanel, NSScreen, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask};
use objc2_foundation::{MainThreadMarker, NSPoint, NSPointInRect};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::RefCell, ops::Range, rc::Rc, time::Duration};

/// With words.
const LARGE: (f32, f32) = (440., 60.);
/// With nothing but the lines.
const SMALL: (f32, f32) = (LINES + 32., 36.);
const LINES: f32 = 39.;
const BUTTON: f32 = 24.;
const GAP: f32 = 12.;
/// The space between the window and the bottom of the screen or the Dock.
const MARGIN: f64 = 16.;
/// How strongly each line follows the voice. The middle one shows it now, and the others what was before.
const METER: [f32; 4] = [1., 0.8, 0.6, 0.4];
const GROWS: Duration = Duration::from_millis(180);
const SETTLES: Duration = Duration::from_millis(250);
/// How often to look whether the pointer is on a button.
const LOOK: Duration = Duration::from_millis(30);

/// Where the buttons are in the window, as they were drawn last.
type Spots = Rc<RefCell<Vec<Bounds<Pixels>>>>;

struct View {
    steno: Steno,
    /// Dark in both modes, because it stands over any app.
    look: Look,
    /// Kept after the pill closes, so it doesn't change while it leaves the screen.
    bar: Bar,
    levels: [f32; 4],
    /// The size it had, and the one it has now or grows to.
    size: [(f32, f32); 2],
    /// What became settled last, which gets its colour slowly.
    settles: Range<usize>,
    /// Counts the movements, so that each one runs once.
    moves: usize,
    is_copied: bool,
    /// This dictation has buttons, or had them. Without this, its words would move when they go.
    has_room: bool,
    spots: Spots,
    /// Somebody looks where the pointer is.
    is_watched: bool,
}

impl View {
    fn new(steno: Steno, cx: &App) -> Self {
        Self {
            steno,
            look: Look::dark(cx),
            bar: Bar::Done(String::new()),
            levels: [0.; 4],
            size: [SMALL; 2],
            settles: 0..0,
            moves: 0,
            is_copied: false,
            has_room: false,
            spots: Spots::default(),
            is_watched: false,
        }
    }

    /// `is_new` is a pill that wasn't on the screen, so nothing moves.
    fn follow(&mut self, bar: Bar, levels: [f32; 4], is_new: bool) {
        self.levels = levels;
        if self.bar == bar && !is_new {
            return;
        }
        let (before, now) = (settled(&self.bar), settled(&bar));
        let same = before.char_indices().zip(now.chars()).find(|((_, old), new)| old != new);
        let same = same.map_or(before.len().min(now.len()), |((at, _), _)| at);
        let (settles, size) = (if is_new { now.len() } else { same }..now.len(), size_of(&bar));
        if !settles.is_empty() || size != self.size[1] || is_new {
            self.moves += 1;
            self.size = [if is_new { size } else { self.size[1] }, size];
            self.settles = settles;
        }
        self.has_room = match bar {
            Bar::Listening { is_hands_free, .. } => is_hands_free,
            Bar::Finishing(_) | Bar::Done(_) => self.has_room && !is_new,
            _ => false,
        };
        (self.bar, self.is_copied) = (bar, false);
    }

    fn lines(&self, levels: [f32; 4], cx: &App) -> Div {
        div().flex_none().w(px(LINES)).flex().items_center().justify_center().gap(px(3.)).children(
            [3, 2, 1, 0, 1, 2, 3].map(|place: usize| {
                let (height, strength) = line(METER[place], levels[place], cx.reduce_motion());
                div().w(px(3.)).h(px(height)).rounded(px(2.)).bg(self.look.accent_ink.opacity(strength))
            }),
        )
    }

    /// Two lines at most, and the newest words when there are more.
    fn words(&self, said: Said, width: f32, cx: &App) -> AnyElement {
        let (look, settled, fresh) = (self.look, said.settled.len(), self.settles.clone());
        let gap = if said.settled.is_empty() || said.loose.is_empty() { "" } else { " " };
        let text = SharedString::from(format!("{}{gap}{}", said.settled, said.loose));
        let draw = move |frame: Div, done: f32| {
            // A colour that one can see through would mix with the one of the whole text.
            let ink = |ink: Hsla| HighlightStyle { color: Some(look.window.blend(ink)), ..Default::default() };
            let fresh = fresh.start.min(settled)..fresh.end.min(settled);
            let strength = look.secondary.a + (look.label.a - look.secondary.a) * done;
            let parts = [(fresh, ink(look.label.alpha(strength))), (settled..text.len(), ink(look.secondary))];
            let parts = parts.into_iter().filter(|(part, _)| !part.is_empty());
            frame.child(div().flex_none().child(StyledText::new(text.clone()).with_highlights(parts)))
        };
        let frame = div()
            .flex_none()
            .w(px(width))
            .max_h(px(34.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .justify_end()
            .text_color(look.label);
        if cx.reduce_motion() {
            return draw(frame, 1.).into_any_element();
        }
        frame.with_animation(("settles", self.moves), Animation::new(SETTLES), draw).into_any_element()
    }

    /// A button of its own, because those of GPUI Kit are light in light mode. With an icon it is round.
    fn button(
        &self,
        name: &'static str,
        icon: Option<&'static str>,
        is_main: bool,
        on_click: impl Fn(&mut App) + 'static,
    ) -> Div {
        let (look, spots) = (self.look, self.spots.clone());
        let (back, ink) = if is_main { (look.accent, white()) } else { (look.button, look.label) };
        let face = match icon {
            Some(icon) => div().w(px(BUTTON)).flex().justify_center().child(symbol(icon, 11., ink)),
            None => div().px(px(12.)).child(name),
        };
        let button = div()
            .id(name)
            .test_support()
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .items_center()
            .h(px(BUTTON))
            .rounded(px(if icon.is_some() { BUTTON / 2. } else { 6. }))
            .bg(back)
            .text_color(ink)
            .hover(|style| style.opacity(0.85))
            .on_click(move |_, _, cx| on_click(cx))
            .child(face);
        let seen = move |bounds: Vec<Bounds<Pixels>>, _: &mut Window, _: &mut App| spots.borrow_mut().extend(bounds);
        div().flex_none().on_children_prepainted(seen).child(button)
    }
}

/// The height and strength of one line. With reduced motion only the strength follows the voice.
fn line(share: f32, level: f32, is_still: bool) -> (f32, f32) {
    if is_still { (4. + 12. * share, 0.3 + 0.7 * level) } else { (3. + 19. * share * level, 1.) }
}

fn settled(bar: &Bar) -> &str {
    match bar {
        Bar::Listening { said, .. } | Bar::Finishing(said) => &said.settled,
        Bar::Done(text) => text,
        _ => "",
    }
}

fn has_buttons(bar: &Bar) -> bool {
    is_hands_free(bar) || matches!(bar, Bar::NotWritten { .. } | Bar::Ask { .. })
}

fn is_hands_free(bar: &Bar) -> bool {
    matches!(bar, Bar::Listening { is_hands_free: true, .. })
}

fn size_of(bar: &Bar) -> (f32, f32) {
    match bar {
        Bar::Listening { said, is_deaf: false, .. } | Bar::Finishing(said) if said.is_empty() => {
            // The ends of the pill are half circles around the round buttons.
            if is_hands_free(bar) { (LINES + 2. * (BUTTON + 6. + GAP), SMALL.1) } else { SMALL }
        }
        _ => LARGE,
    }
}

/// What VoiceOver hears where only lines or words show. It never hears the live words.
fn says(bar: &Bar, written_in: &str) -> Option<String> {
    match bar {
        Bar::Listening { is_deaf: false, .. } => Some("Listening".into()),
        Bar::Done(_) if written_in.is_empty() => Some("Inserted".into()),
        Bar::Done(_) => Some(format!("Inserted in {written_in}")),
        _ => None,
    }
}

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.spots.borrow_mut().clear();
        let look = self.look;
        let is_large = size_of(&self.bar) == LARGE;
        let quiet =
            |name| div().w(px(LINES)).flex_none().flex().justify_center().child(symbol(name, 20., look.secondary));
        let titled = |title: String, detail: String| {
            let title = div().font_weight(FontWeight::BOLD).child(LiveRegion::new("said", title));
            let detail = (!detail.is_empty()).then(|| div().truncate().text_color(look.secondary).child(detail));
            Some(div().flex_1().min_w_0().child(title).children(detail).into_any_element())
        };
        let mut width = LARGE.0 - 2. - 2. * 14. - LINES - GAP;
        if self.has_room {
            width -= 2. * (BUTTON + GAP);
        }
        let (lead, text) = match self.bar.clone() {
            Bar::Listening { is_deaf: true, .. } => {
                (quiet("mic.slash"), titled("No sound from the microphone".into(), String::new()))
            }
            Bar::Listening { said, .. } => {
                (self.lines(self.levels, cx), (!said.is_empty()).then(|| self.words(said, width, cx)))
            }
            Bar::Finishing(said) => {
                let words = (!said.is_empty()).then(|| self.words(said, width, cx));
                (self.lines([0.; 4], cx).opacity(0.5), words)
            }
            Bar::Done(text) => {
                let check = symbol("checkmark.circle.fill", 20., look.green);
                let check = div().w(px(LINES)).flex_none().flex().justify_center().child(check);
                (check, Some(self.words(Said { settled: text, loose: String::new() }, width, cx)))
            }
            Bar::NotWritten { why, text } => (quiet("text.cursor"), titled(reason(why).into(), text)),
            Bar::Notice(notice) => {
                let (title, detail) = message(notice);
                (quiet("exclamationmark.circle"), titled(title.into(), detail.into()))
            }
            Bar::Ask { from, to } => (
                quiet("character.book.closed"),
                titled(format!("Always write “{to}”?"), format!("Instead of “{from}”")),
            ),
        };
        let send = |action: Action| {
            let steno = self.steno.clone();
            move |cx: &mut App| steno.send(action.clone(), cx)
        };
        let (before, after) = match &self.bar {
            bar if is_hands_free(bar) => (
                Some(self.button("Throw Away", Some("xmark"), false, send(Action::ThrowDictationAway))),
                vec![self.button("Insert", Some("checkmark"), true, send(Action::InsertDictation))],
            ),
            Bar::NotWritten { text, .. } => {
                let (text, view) = (text.clone(), cx.entity());
                let copy = move |cx: &mut App| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    view.update(cx, |view, cx| {
                        view.is_copied = true;
                        cx.notify();
                    });
                };
                let copy = self.button(if self.is_copied { "Copied" } else { "Copy" }, None, true, copy);
                (None, vec![copy, self.button("Close", Some("xmark"), false, send(Action::CloseBar))])
            }
            Bar::Ask { .. } => (
                None,
                vec![
                    self.button("No", None, false, send(Action::Correct(false))),
                    self.button("Always", None, true, send(Action::Correct(true))),
                ],
            ),
            _ if is_large && self.has_room => (Some(div().flex_none().w(px(BUTTON))), vec![]),
            _ => (None, vec![]),
        };
        let says = says(&self.bar, &self.steno.shown.read(cx).written_in);
        let says = says.map(|text| LiveRegion::new("said", text).absolute().size_0().overflow_hidden());
        let pill = div()
            .id("bar")
            .role(Role::Group)
            .aria_label("Talk")
            .flex()
            .items_center()
            .gap(px(GAP))
            .overflow_hidden()
            .rounded(px(18.))
            .border_1()
            .border_color(look.label.opacity(0.18))
            .bg(look.window)
            .text_color(look.label)
            .text_size(px(look::BODY))
            .line_height(px(17.))
            .children(before)
            .child(lead)
            .children(text)
            .children(after)
            .children(says);
        let pill = if is_large { pill.px(px(14.)) } else { pill.justify_center() };
        let [from, to] = self.size;
        let pill = if from == to || cx.reduce_motion() {
            pill.w(px(to.0)).h(px(to.1)).into_any_element()
        } else {
            let grow = move |pill: Stateful<Div>, done: f32| {
                pill.w(px(from.0 + (to.0 - from.0) * done)).h(px(from.1 + (to.1 - from.1) * done))
            };
            let growing = Animation::new(GROWS).with_easing(ease_out_quint());
            pill.with_animation(("grows", self.moves), growing, grow).into_any_element()
        };
        div().size_full().flex().items_center().justify_center().child(pill)
    }
}

/// Why a text isn't in the field, in a few words.
fn reason(why: Why) -> &'static str {
    match why {
        Why::NoField => "No text field",
        Why::NoPermission => "Steno may not write here yet",
        Why::Password => "This is a password field",
        Why::Moved => "The cursor is somewhere else now",
        Why::KeysHeld => "A key was still down",
        Why::Refused => "Your text is ready to copy",
        Why::Unsure => "Check if the text is there",
        Why::Incomplete => "A part is missing",
    }
}

fn message(notice: Notice) -> (&'static str, &'static str) {
    match notice {
        Notice::HeardNothing => ("Nothing heard", ""),
        Notice::NoText => ("This didn't become text", "The sound is kept, and the next start tries again."),
        Notice::NoMicrophonePermission => ("Steno may not use the microphone", "Allow it in Setup."),
        Notice::NoMicrophone => ("The microphone doesn't work", ""),
        Notice::ModelNotThere => ("The speech model isn't here yet", "Setup shows how far the download is."),
        Notice::SpeechBroken => ("The speech model doesn't work", "Choose another one in Models, or install Steno again."),
        Notice::DiskFull => ("The disk is full", "The sound of this dictation isn't kept."),
        Notice::NothingKept => ("This dictation isn't kept", "Steno can't open its data."),
    }
}

/// The AppKit window behind a GPUI window.
pub fn native(window: &Window) -> Retained<NSWindow> {
    let handle = HasWindowHandle::window_handle(window).expect("window handle");
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else { unreachable!("macOS only") };
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    view.window().expect("view is in a window")
}

/// Opens the hidden bar. From then on it follows the state.
pub fn open(steno: &Steno, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(Point::default(), size(px(LARGE.0), px(LARGE.1))))),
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
    let steno = steno.clone();
    let window = open_window(options, cx, {
        let steno = steno.clone();
        |window, cx| {
            window.observe_window_appearance(|window, cx| Theme::sync_system_appearance(Some(window), cx)).detach();
            cx.new(|cx| View::new(steno, cx))
        }
    });
    cx.spawn(async move |cx| {
        let (window, view) = window.await?;
        let panel = window.update(cx, |_, window, cx| {
            // GPUI Kit fills every window, also behind the round corners.
            base::Root::update(window, cx, |root, _, _| root.style().background = Some(transparent_black().into()));
            native(window)
        })?;
        prepare(&panel);
        cx.update(|cx| {
            let follow = move |shown: &Entity<Shown>, cx: &mut App| {
                let (bar, levels) = (shown.read(cx).bar.clone(), shown.read(cx).levels);
                let is_new = !panel.isVisible();
                if bar.is_some() && is_new {
                    // GPUI Kit reads this once at the start, and the owner can change it any time.
                    base::apply_system_reduce_motion(cx);
                }
                show(&panel, bar.is_some());
                if let Some(bar) = bar {
                    view.update(cx, |view, cx| {
                        view.follow(bar, levels, is_new);
                        cx.notify();
                    });
                    watch_pointer(&panel, &view, cx);
                }
            };
            follow(&steno.shown, cx);
            cx.observe(&steno.shown, move |shown, cx| follow(&shown, cx)).detach();
        });
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

fn prepare(panel: &NSWindow) {
    panel.setStyleMask(panel.styleMask() & !(NSWindowStyleMask::Titled | NSWindowStyleMask::FullSizeContentView));
    panel.setHidesOnDeactivate(false);
    panel.setCanHide(false);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    // Clicks go to the app below, until the pointer is on a button.
    panel.setIgnoresMouseEvents(true);
    // Without this a click on Copy takes the keyboard from the app in front.
    panel.downcast_ref::<NSPanel>().expect("GPUI makes pop-ups as panels").setBecomesKeyOnlyIfNeeded(true);
}

/// Clicks go to the app below, except on a button.
fn watch_pointer(panel: &Retained<NSWindow>, view: &Entity<View>, cx: &mut App) {
    let needs_it = |view: &View| has_buttons(&view.bar);
    if !needs_it(view.read(cx)) || view.update(cx, |view, _| std::mem::replace(&mut view.is_watched, true)) {
        return;
    }
    let (panel, view) = (panel.clone(), view.clone());
    cx.spawn(async move |cx| {
        while panel.isVisible() && view.read_with(cx, |view, _| needs_it(view)) {
            let at = panel.convertPointFromScreen(NSEvent::mouseLocation());
            let at = point(px(at.x as f32), px(LARGE.1 - at.y as f32));
            let is_on_button = view.read_with(cx, |view, _| view.spots.borrow().iter().any(|spot| spot.contains(&at)));
            panel.setIgnoresMouseEvents(!is_on_button);
            cx.background_executor().timer(LOOK).await;
        }
        panel.setIgnoresMouseEvents(true);
        view.update(cx, |view, _| view.is_watched = false);
    })
    .detach();
}

fn show(panel: &NSWindow, is_shown: bool) {
    if !is_shown {
        return panel.orderOut(None);
    }
    if panel.isVisible() {
        return;
    }
    let pointer = NSEvent::mouseLocation();
    let screens = NSScreen::screens(MainThreadMarker::new().expect("main thread"));
    if let Some(screen) = screens.iter().find(|screen| NSPointInRect(pointer, screen.frame())) {
        let room = screen.visibleFrame();
        let x = room.origin.x + (room.size.width - f64::from(LARGE.0)) / 2.;
        panel.setFrameOrigin(NSPoint::new(x, room.origin.y + MARGIN));
    }
    crate::show(panel);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{made_up::Hands, state::State};
    use core::prelude::v1::test;
    use gpui_kit::test::TestWindowExt;

    fn said(settled: &str, loose: &str, is_hands_free: bool) -> Bar {
        let said = Said { settled: settled.into(), loose: loose.into() };
        Bar::Listening { said, is_deaf: false, is_hands_free }
    }

    #[gpui_kit::test]
    fn every_state_has_its_size_its_buttons_and_its_words_for_voiceover(cx: &mut TestAppContext) {
        let sent = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            gpui_kit::init(cx);
            look::apply(cx);
        });
        let (state, shown) = (cx.new(|_| State::default()), cx.new(|_| Shown::default()));
        let for_steno = sent.clone();
        let steno = Steno::new(state, shown, move |action, _| for_steno.borrow_mut().push(action));
        let size = size(px(LARGE.0), px(LARGE.1));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Point::default(), size))),
            ..Default::default()
        };
        let opened = cx.update(|cx| open_window(options, cx, move |_, cx| cx.new(|cx| View::new(steno, cx))));
        cx.run_until_parked();
        let (window, view) = futures::executor::block_on(opened).expect("a window");
        let hands = Hands(window);

        let ask = Bar::Ask { from: "text aisle".into(), to: "Textile".into() };
        let left = Bar::NotWritten { why: Why::NoField, text: "we meet".into() };
        let done = Bar::Done("We meet on Friday.".into());
        let hears = |text: &str| Some(text.to_owned());
        let states: [(Bar, &[&str], Option<String>, bool); 8] = [
            (said("", "", false), &[], hears("Listening"), false),
            (said("", "", true), &["Throw Away", "Insert"], hears("Listening"), false),
            (said("We meet", "on friday", false), &[], hears("Listening"), true),
            (said("We meet", "on friday", true), &["Throw Away", "Insert"], hears("Listening"), true),
            (Bar::Finishing(Said::default()), &[], None, false),
            (done, &[], hears("Inserted in Mail"), true),
            // Their titles are read out where they stand.
            (left, &["Copy", "Close"], None, true),
            (ask, &["No", "Always"], None, true),
        ];
        for (bar, buttons, hears, is_large) in states {
            hands.step(cx, |_, cx| {
                view.update(cx, |view, cx| {
                    view.follow(bar.clone(), [0.5; 4], true);
                    cx.notify();
                })
            });
            let elements = hands.elements(cx);
            let of = |role| elements.iter().filter(move |it| it.role() == Some(role)).filter_map(|it| it.label());
            assert_eq!(of(Role::Button).collect::<Vec<_>>(), buttons, "{bar:?}");
            assert_eq!(cx.read(|cx| view.read(cx).spots.borrow().len()), buttons.len(), "{bar:?}");
            assert_eq!(size_of(&bar) == LARGE, is_large, "{bar:?}");
            assert_eq!(says(&bar, "Mail"), hears, "{bar:?}");
            for name in buttons.iter().filter(|name| **name != "Copy") {
                hands.step(cx, |window, cx| window.click(*name, cx));
            }
        }
        let clicked: Vec<_> = sent.borrow().iter().map(|action| format!("{action:?}")).collect();
        let hands_free = ["ThrowDictationAway", "InsertDictation"];
        assert_eq!(clicked[..4], [hands_free, hands_free].concat());
        assert_eq!(clicked[4..], ["CloseBar", "Correct(false)", "Correct(true)"]);
    }

    #[test]
    fn it_grows_once_and_only_new_words_get_their_colour() {
        let cx = TestAppContext::single();
        let mut view = cx.update(|cx| {
            gpui_kit::init(cx);
            look::apply(cx);
            let (state, shown) = (cx.new(|_| State::default()), cx.new(|_| Shown::default()));
            View::new(Steno::new(state, shown, |_, _| {}), cx)
        });
        let mut follow = |bar, is_new| {
            view.follow(bar, [0.; 4], is_new);
            (view.moves, view.size, view.settles.clone())
        };
        let (first, size, _) = follow(said("", "", false), true);
        assert_eq!(size, [SMALL; 2]);
        let (grown, size, _) = follow(said("", "we", false), false);
        assert_eq!((grown, size), (first + 1, [SMALL, LARGE]));
        assert_eq!(follow(said("", "we meet", false), false).0, grown, "more words move nothing");
        assert_eq!(follow(said("We meet.", "", false), false).2, 0..8);
        assert_eq!(follow(said("We meet. At ten.", "", false), false).2, 8..16);
        // Only the size could move now, and it doesn't.
        assert_eq!(follow(Bar::Done("We meet. At ten.".into()), false).0, grown + 2, "nothing is new");
    }

    #[test]
    fn with_reduced_motion_the_meter_changes_without_moving() {
        for share in METER {
            let [(quiet, faint), (loud, strong)] = [0., 1.].map(|level| line(share, level, true));
            assert!(quiet == loud && faint < strong);
            assert!(line(share, 0., false).0 < line(share, 1., false).0);
        }
    }
}
