//! The bar at the bottom of the screen while somebody dictates. It never takes the focus from the app being typed in.
use crate::{
    look::{self, Look, push, symbol},
    state::{Action, Bar, Notice, Shown, Steno, Why},
};
use gpui_kit::{
    component::{
        IconName, Sizable,
        button::{Button, ButtonVariants},
        clipboard::Clipboard,
        live_region::LiveRegion,
        spinner::Spinner,
        theme::Theme,
    },
    *,
};
use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSPanel, NSScreen, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask};
use objc2_foundation::{MainThreadMarker, NSPoint, NSPointInRect};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

const WIDTH: f32 = 440.;
const HEIGHT: f32 = 60.;
/// The space between the bar and the bottom of the screen or the Dock.
const MARGIN: f64 = 16.;
/// How strongly each line of the meter follows the voice, so they read as one shape.
const METER: [f32; 5] = [0.45, 0.8, 1., 0.7, 0.4];

struct View {
    steno: Steno,
    /// Kept after the bar closes, so it doesn't change while it leaves the screen.
    bar: Bar,
    level: f32,
}

impl View {
    fn meter(&self, level: f32, look: Look, cx: &App) -> Div {
        div().flex().items_center().gap(px(3.)).children(METER.map(|share| {
            let (height, strength) = line(share, level, cx.reduce_motion());
            div().w(px(3.)).h(px(height)).rounded(px(2.)).bg(look.accent_ink.opacity(strength))
        }))
    }
}

/// The height and strength of one line of the meter. With reduced motion only the strength follows the voice.
fn line(share: f32, level: f32, is_still: bool) -> (f32, f32) {
    if is_still { (4. + 12. * share, 0.3 + 0.7 * level) } else { (4. + 20. * share * level, 1.) }
}

/// Two lines at most, and the newest words when there are more.
fn words(text: &str, look: Look) -> Div {
    div()
        .h(px(34.))
        .overflow_hidden()
        .flex()
        .flex_col()
        .justify_end()
        .text_color(look.label)
        .child(div().flex_none().child(text.to_string()))
}

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let one_line = |text: String| div().child(LiveRegion::new("said", text));
        let quiet = |name| symbol(name, 20., look.secondary);
        let titled = |title: String, detail: String| {
            let title = div().font_weight(FontWeight::BOLD).child(LiveRegion::new("said", title));
            div().child(title).child(div().truncate().text_color(look.secondary).child(detail))
        };
        let (lead, text) = match &self.bar {
            Bar::Listening { is_deaf: true, .. } => {
                (quiet("mic.slash"), one_line("No sound from the microphone".into()))
            }
            Bar::Listening { words: said, .. } if said.is_empty() => {
                (self.meter(self.level, look, cx), one_line("Listening".into()))
            }
            Bar::Listening { words: said, .. } => (self.meter(self.level, look, cx), words(said, look)),
            Bar::Finishing { words: said } => (
                div().child(Spinner::new().small().color(look.secondary)),
                words(said, look).text_color(look.secondary),
            ),
            Bar::Done => {
                let app = &self.steno.shown.read(cx).written_in;
                let text = if app.is_empty() { "Inserted".into() } else { format!("Inserted in {app}") };
                (symbol("checkmark.circle.fill", 20., look.green), one_line(text))
            }
            Bar::NotWritten { why, text } => (quiet("text.cursor"), titled(reason(*why).into(), text.clone())),
            Bar::Notice(notice) => {
                let (title, detail) = message(*notice);
                let text = if detail.is_empty() { one_line(title.into()) } else { titled(title.into(), detail.into()) };
                (quiet("exclamationmark.circle"), text)
            }
            Bar::Ask { from, to } => (
                quiet("character.book.closed"),
                titled(format!("Always write “{to}”?"), format!("Instead of “{from}”")),
            ),
        };
        let send = |action: Action| {
            let steno = self.steno.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| steno.send(action.clone(), cx)
        };
        let controls = match &self.bar {
            Bar::NotWritten { text, .. } => vec![
                Clipboard::new("copy").small().label("Copy").value(text.clone()).into_any_element(),
                Button::new("close")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .accessibility_label("Close")
                    .on_click(send(Action::CloseBar))
                    .into_any_element(),
            ],
            Bar::Ask { .. } => vec![
                push("no", "No").on_click(send(Action::Correct(false))).into_any_element(),
                push("always", "Always").primary().on_click(send(Action::Correct(true))).into_any_element(),
            ],
            _ => vec![],
        };
        div()
            .id("bar")
            .role(Role::Group)
            .aria_label("Talk")
            .size_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .rounded(px(18.))
            .border_1()
            .border_color(look.divider)
            .bg(look.window)
            .text_color(look.label)
            .text_size(px(look::BODY))
            .line_height(px(17.))
            .child(div().flex_none().w(px(28.)).flex().justify_center().child(lead))
            .child(text.flex_1().min_w_0())
            .children(controls)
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
        Why::Refused => "This app didn't take the text",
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
        Notice::SpeechBroken => ("The speech model doesn't work", "Install Steno again."),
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
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(Point::default(), size(px(WIDTH), px(HEIGHT))))),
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
            cx.new(|_| View { steno, bar: Bar::Done, level: 0. })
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
                let (bar, level) = (shown.read(cx).bar.clone(), shown.read(cx).level);
                if bar.is_some() && !panel.isVisible() {
                    // GPUI Kit reads this once at the start, and the owner can change it any time.
                    base::apply_system_reduce_motion(cx);
                }
                show(&panel, bar.as_ref());
                if let Some(bar) = bar {
                    view.update(cx, |view, cx| {
                        (view.bar, view.level) = (bar, level);
                        cx.notify();
                    });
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
    // Without this a click on Copy takes the keyboard from the app in front.
    panel.downcast_ref::<NSPanel>().expect("GPUI makes pop-ups as panels").setBecomesKeyOnlyIfNeeded(true);
}

fn show(panel: &NSWindow, bar: Option<&Bar>) {
    let Some(bar) = bar else { return panel.orderOut(None) };
    // Clicks go to the app below, except when there is something to click.
    panel.setIgnoresMouseEvents(!matches!(bar, Bar::NotWritten { .. } | Bar::Ask { .. }));
    if panel.isVisible() {
        return;
    }
    let pointer = NSEvent::mouseLocation();
    let screens = NSScreen::screens(MainThreadMarker::new().expect("main thread"));
    if let Some(screen) = screens.iter().find(|screen| NSPointInRect(pointer, screen.frame())) {
        let room = screen.visibleFrame();
        let x = room.origin.x + (room.size.width - f64::from(WIDTH)) / 2.;
        panel.setFrameOrigin(NSPoint::new(x, room.origin.y + MARGIN));
    }
    crate::show(panel);
}

#[cfg(test)]
mod tests {
    use super::{METER, line};

    #[test]
    fn with_reduced_motion_the_meter_changes_without_moving() {
        for share in METER {
            let [(quiet, faint), (loud, strong)] = [0., 1.].map(|level| line(share, level, true));
            assert!(quiet == loud && faint < strong);
            assert!(line(share, 0., false).0 < line(share, 1., false).0);
        }
    }
}
