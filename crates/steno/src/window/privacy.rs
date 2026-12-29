//! What leaves this Mac, what Tab reads and learns, and how long things are kept.
use super::Main;
use crate::{
    look::{BODY, choice, push, toggle},
    state::{Action, Context as Read, Detail, Kept, Switch},
};
use gpui_kit::{
    component::{
        Disableable, Sizable, WindowExt,
        button::ButtonVariant,
        input::{IndentInline, OutdentInline, Textarea},
    },
    *,
};

impl Main {
    pub(super) fn privacy(&self, cx: &mut Context<Self>) -> AnyElement {
        let hidden = [
            (Detail::Passwords, "Passwords and keys"),
            (Detail::Bank, "Bank details"),
            (Detail::Cards, "Payment cards"),
            (Detail::Identity, "ID numbers"),
            (Detail::Names, "Names"),
            (Detail::Dates, "Dates"),
            (Detail::Addresses, "Addresses"),
            (Detail::Phones, "Phone numbers"),
            (Detail::Emails, "Email addresses"),
        ];
        let read = [
            (Read::Place, "Where I'm typing", "App, website and kind of text field"),
            (Read::Screen, "Text in the window", "Needs Screen Recording"),
            (Read::Clipboard, "Clipboard", ""),
            (Read::Recent, "What I wrote recently", ""),
            (Read::Similar, "Texts like this one", ""),
            (Read::Voice, "How I write", "Sentence length, capitals and punctuation"),
        ];
        let kept = [
            (Kept::DictatedText, "Dictated text"),
            (Kept::DictatedSound, "Sound of dictated text"),
            (Kept::CallSound, "Sound of Calls"),
            (Kept::Writing, "Writing that Tab learned from"),
        ];
        let state = self.state(cx);
        let look = self.look;
        let empty = state.stored_bytes == 0;
        let stored = look.row(
            "Everything Steno saved",
            megabytes(state.stored_bytes),
            [
                push("export", "Export…")
                    .disabled(empty)
                    .on_click(cx.listener(|this, _, _, cx| this.export(cx)))
                    .into_any_element(),
                push("delete all", "Delete All…")
                    .disabled(empty)
                    .on_click(cx.listener(|this, _, window, cx| this.delete_everything(window, cx)))
                    .into_any_element(),
            ],
        );
        self.sections(vec![
            look.section(
                "Hide from Cloud Models",
                hidden.map(|(detail, name)| self.switch(name, "", Switch::Hide(detail), cx)),
            ),
            look.section(
                "Tab May Use",
                read.map(|(what, name, detail)| self.switch(name, detail, Switch::Read(what), cx)),
            ),
            look.section("About Me", [self.about_me()]),
            look.section(
                "Tab Learns From",
                [
                    self.switch("Suggestions I accept", "", Switch::LearnSuggestions, cx),
                    self.switch("Everything I type", "", Switch::LearnTyping, cx),
                ],
            ),
            look.section(
                "Keep",
                kept.map(|(what, name)| {
                    let now = state.keep.get(&what).copied().unwrap_or_default();
                    let options = [7, 30, 90, 365, 0].map(|days| (span(days), Action::Keep(what, days)));
                    look.row(name, "", [choice(name, span(now), &self.steno, options.into())]).into_any_element()
                }),
            ),
            look.section("Stored Data", [stored.into_any_element()]),
        ])
    }

    pub(super) fn switch(&self, name: &'static str, detail: &'static str, switch: Switch, cx: &App) -> AnyElement {
        let on = self.state(cx).is_on(switch);
        self.look
            .row(name, detail, [toggle(name, on, &self.steno, move |on| Action::Set(switch, on))])
            .into_any_element()
    }

    fn about_me(&self) -> AnyElement {
        let text =
            Textarea::new(&self.about_me).small().h(px(76.)).py(px(4.)).text_size(px(BODY)).aria_label("About me");
        // Tab leaves the field, as it does everywhere else in the window.
        div()
            .capture_action(|_: &IndentInline, window, cx| {
                cx.stop_propagation();
                window.focus_next(cx);
            })
            .capture_action(|_: &OutdentInline, window, cx| {
                cx.stop_propagation();
                window.focus_prev(cx);
            })
            .child(text)
            .into_any_element()
    }

    fn export(&self, cx: &mut Context<Self>) {
        let (steno, home) = (self.steno.clone(), std::env::home_dir().unwrap_or_default());
        let path = cx.prompt_for_new_path(&home, Some("Steno Export.json"));
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(path))) = path.await {
                cx.update(|cx| steno.send(Action::Export(path), cx));
            }
        })
        .detach();
    }

    fn delete_everything(&self, window: &mut Window, cx: &mut Context<Self>) {
        let steno = self.steno.clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let steno = steno.clone();
            dialog
                .title("Delete everything Steno saved?")
                .description("Dictated texts, Calls and what Tab learned can't be brought back.")
                .ok_text("Delete All")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("Cancel")
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    steno.send(Action::DeleteEverything, cx);
                    true
                })
        });
    }
}

fn span(days: u16) -> String {
    match days {
        0 => "Forever".into(),
        365 => "1 year".into(),
        days => format!("{days} days"),
    }
}

fn megabytes(bytes: u64) -> String {
    if bytes == 0 { "Nothing yet".into() } else { format!("{:.1} MB", bytes as f64 / 1e6) }
}
