//! A row that shows a key to hold, and takes another one. It doesn't know what the key is for.
use crate::{
    look::{CAPTION, Look, push},
    state::{Action, Steno},
};
use gpui_kit::{component::live_region::LiveRegion, *};
use steno_mac::{HoldKey, Owner, Recorded, WrongKey};

pub struct KeyRow {
    title: &'static str,
    /// The second line while there is nothing to say about a key.
    detail: &'static str,
    now: fn(&Steno, &App) -> HoldKey,
    choose: fn(HoldKey) -> Action,
    steno: Steno,
    focus: FocusHandle,
    /// Is there while it waits for a key.
    waits: Option<Task<()>>,
    /// The last key couldn't be it.
    wrong: Option<WrongKey>,
}

impl KeyRow {
    pub fn new(
        title: &'static str,
        detail: &'static str,
        now: fn(&Steno, &App) -> HoldKey,
        choose: fn(HoldKey) -> Action,
        steno: Steno,
        cx: &mut App,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        Self { title, detail, now, choose, steno, focus, waits: None, wrong: None }
    }

    /// The owner went somewhere else.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        (self.waits, self.wrong) = (None, None);
        cx.notify();
    }

    pub fn detail(&self, cx: &App) -> String {
        match self.wrong {
            _ if self.waits.is_some() => {
                let now = (self.now)(&self.steno, cx).name();
                format!("Any key, keys together or an extra mouse button. Escape keeps {now}.")
            }
            Some(wrong) => why(wrong),
            None => self.detail.into(),
        }
    }

    fn click(&mut self, cx: &mut Context<Self>) {
        let was_waiting = self.waits.is_some();
        self.stop(cx);
        if was_waiting {
            return;
        }
        let (send, answer) = futures::channel::oneshot::channel::<Recorded>();
        let recording = (self.steno.record)(Box::new(move |recorded| {
            let _ = send.send(recorded);
        }));
        self.waits = Some(cx.spawn(async move |row, cx| {
            let answer = answer.await;
            // From here on the keys do what they usually do.
            drop(recording);
            let _ = row.update(cx, |row, cx| {
                row.stop(cx);
                match answer {
                    Ok(Some(Ok(key))) => row.steno.clone().send((row.choose)(key), cx),
                    Ok(Some(Err(wrong))) => row.wrong = Some(wrong),
                    Ok(None) | Err(_) => {}
                }
            });
        }));
    }
}

fn why(wrong: WrongKey) -> String {
    match wrong {
        WrongKey::NeedsModifier(key) => format!("{} needs ⌃, ⌥, ⌘ or 🌐 with it", key.name()),
        WrongKey::CapsLock => "macOS doesn't say when Caps Lock is let go".into(),
        WrongKey::Taken(key, owner) => {
            let owner = match owner {
                Owner::Steno => "Steno already",
                Owner::MacOs => "macOS",
                Owner::AnotherApp => "Another app",
            };
            format!("{owner} uses {}", key.name())
        }
    }
}

impl Render for KeyRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, now) = (Look::of(cx), (self.now)(&self.steno, cx));
        let waits = self.waits.is_some();
        let shown = match () {
            () if waits => "Press a Key…".into(),
            () if now == HoldKey::GLOBE => "🌐 (Fn)".into(),
            () => now.name(),
        };
        let key = push(self.title, shown.clone())
            .track_focus(&self.focus)
            .accessibility_label(format!("{}: {shown}", self.title))
            .on_click(cx.listener(|row, _, _, cx| row.click(cx)));
        let usual = (now != HoldKey::GLOBE && !waits).then(|| {
            push("usual key", "Use 🌐").accessibility_label(format!("{}: Use 🌐", self.title)).on_click(cx.listener(
                |row, _, window, cx| {
                    // This button goes away now.
                    row.focus.focus(window, cx);
                    row.stop(cx);
                    row.steno.clone().send((row.choose)(HoldKey::GLOBE), cx);
                },
            ))
        });
        // VoiceOver says a second line when it changes, so it also says what this waits for.
        let detail = LiveRegion::new("detail", self.detail(cx))
            .text_size(px(CAPTION))
            .line_height(px(15.))
            .text_color(look.secondary)
            .into_any_element();
        let controls = usual.into_iter().chain([key]).map(IntoElement::into_any_element);
        look.row_with(self.title, Some(detail), controls)
    }
}
