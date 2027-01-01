//! What leaves this Mac, what Tab reads and learns, and how long things are kept.
use super::Main;
use crate::{
    look::{BODY, choice, field, push, toggle},
    state::{Action, Context as Read, Detail, Export, Kept, Mode, Permission, Switch},
};
use gpui_kit::{
    component::{
        Disableable, Sizable, WindowExt,
        button::ButtonVariant,
        input::{IndentInline, InputState, OutdentInline, Textarea},
    },
    prelude::FluentBuilder,
    *,
};

use std::cell::Cell;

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
        let state = self.state(cx);
        let clipboard = if state.is_clipboard_closed && state.is_on(Switch::Read(Read::Clipboard)) {
            "macOS asks before every look, so Tab leaves it alone until you allow it in System Settings"
        } else {
            ""
        };
        let screen = if state.granted.contains(&Permission::Screen) {
            "Read on this Mac, and never saved"
        } else {
            "macOS has to allow it first, in Setup"
        };
        let read = [
            (Read::Place, "Where I'm typing", "App, website and kind of text field"),
            (Read::Screen, "Text in the window I'm typing in", screen),
            (Read::Clipboard, "Clipboard", clipboard),
            (Read::Recent, "What I wrote recently", ""),
        ];
        let kept = [
            (Kept::DictatedText, "Dictated text"),
            (Kept::DictatedSound, "Sound of dictated text"),
            (Kept::CallSound, "Sound of Calls"),
            (Kept::Writing, "Writing that Tab learned from"),
        ];
        let look = self.look;
        let empty = state.stored_bytes == 0;
        let detail = match state.export {
            None => megabytes(state.stored_bytes),
            Some(Export::Running) => "Exporting…".into(),
            Some(Export::Done(0)) => "Exported.".into(),
            Some(Export::Done(1)) => "Exported, without 1 recording that is damaged.".into(),
            Some(Export::Done(count)) => format!("Exported, without {count} recordings that are damaged."),
            Some(Export::Failed) => "The export didn't work. Try another folder.".into(),
        };
        let stored = look.row(
            "Everything Steno saved",
            detail,
            [
                push("export", "Export…")
                    .disabled(empty || state.export == Some(Export::Running))
                    .on_click(cx.listener(|this, _, window, cx| this.export(window, cx)))
                    .into_any_element(),
                push("delete all", "Delete All…")
                    .disabled(empty)
                    .on_click(cx.listener(|this, _, window, cx| this.delete_everything(window, cx)))
                    .into_any_element(),
            ],
        );
        // Nothing goes to a cloud model before one of these Modes is there.
        let (has_call, has_tab) = (!state.later.contains(&Mode::Call), !state.later.contains(&Mode::Tab));
        let kept = kept.into_iter().filter(|(what, _)| match what {
            Kept::DictatedText | Kept::DictatedSound => true,
            Kept::CallSound => has_call,
            Kept::Writing => has_tab,
        });
        let mut sections = Vec::new();
        if has_call || has_tab {
            sections.push(look.section(
                "Hide from Cloud Models",
                hidden.map(|(detail, name)| self.switch(name, "", Switch::Hide(detail), cx)),
            ));
        }
        if has_tab {
            sections.push(look.section(
                "Tab May Use",
                read.map(|(what, name, detail)| self.switch(name, detail, Switch::Read(what), cx)),
            ));
            sections.push(look.section("About Me", [self.about_me()]));
            sections.push(
                look.section(
                    "Tab Learns From",
                    [
                        self.switch("Suggestions I accept", "", Switch::LearnSuggestions, cx),
                        self.switch("Everything I type", "Except in private browser windows", Switch::LearnTyping, cx),
                        self.learned(cx),
                    ]
                    .into_iter()
                    .chain(state.learned_words.as_deref().map(|words| self.learned_words(words, cx))),
                ),
            );
        }
        sections.extend([
            look.section(
                "Keep",
                kept.map(|(what, name)| {
                    let now = state.keep.get(&what).copied().unwrap_or_default();
                    let options = [7, 30, 90, 365, 0].map(|days| (span(days), Action::Keep(what, days)));
                    look.row(name, "", [choice(name, span(now), &self.steno, options.into())]).into_any_element()
                }),
            ),
            look.section("Stored Data", [stored.into_any_element()]),
        ]);
        self.sections(sections)
    }

    pub(super) fn switch(&self, name: &'static str, detail: &'static str, switch: Switch, cx: &App) -> AnyElement {
        let on = self.state(cx).is_on(switch);
        self.look
            .row(name, detail, [toggle(name, on, &self.steno, move |on| Action::Set(switch, on))])
            .into_any_element()
    }

    /// What it is made of is private, so the window only says how much there is until the owner asks for the words.
    fn learned(&self, cx: &Context<Self>) -> AnyElement {
        let state = self.state(cx);
        let (count, is_open) = (state.learned, state.learned_words.is_some());
        let detail = match count {
            0 => "Nothing yet".into(),
            1 => "1 text".into(),
            count => format!("{count} texts"),
        };
        let show = push("show learned", if is_open { "Hide Words" } else { "Show Words" })
            .accessibility_label(if is_open {
                "Hide the words that Tab learned"
            } else {
                "Show the words that Tab learned"
            })
            .disabled(count == 0)
            .on_click(self.sends(Action::ShowLearned(!is_open)));
        let delete = push("delete learned", "Delete…")
            .accessibility_label("Delete what Tab learned")
            .disabled(count == 0)
            .on_click(cx.listener(|this, _, window, cx| {
                let what = "Tab starts again without your words and your way of writing.";
                this.confirm_deleting("Delete what Tab learned?", what, "Delete", || Action::ForgetWriting, window, cx)
            }));
        self.look
            .row("What Tab learned", detail, [show.into_any_element(), delete.into_any_element()])
            .into_any_element()
    }

    /// The words that save the most, and the search finds the rest.
    fn learned_words(&self, words: &[String], cx: &Context<Self>) -> AnyElement {
        /// Nobody reads through more than this.
        const MOST: usize = 60;
        let search = self.searched(cx);
        let found = words.iter().filter(|word| word.to_lowercase().contains(&search)).take(MOST);
        let chips: Vec<_> = found.map(|word| self.chip(word, Action::RemoveLearned(word.clone()))).collect();
        let none = if words.is_empty() { "No word came back often enough yet" } else { "No words found" };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.search_field())
            .when(chips.is_empty(), |this| this.child(div().text_color(self.look.secondary).child(none)))
            .child(div().flex().flex_wrap().gap(px(6.)).children(chips))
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

    /// Asks for a password first, because the file holds everything that anybody said.
    fn export(&self, window: &mut Window, cx: &mut Context<Self>) {
        let password = cx.new(|cx| InputState::new(window, cx).placeholder("Password").masked(true));
        let (steno, is_new) = (self.steno.clone(), Cell::new(true));
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            if is_new.replace(false) {
                password.update(cx, |password, cx| password.focus(window, cx));
            }
            let (steno, password) = (steno.clone(), password.clone());
            dialog
                .title("Choose a password for this file")
                .description(field(&password, "Password"))
                .ok_text("Export…")
                .cancel_text("Cancel")
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    let password = password.read(cx).value().to_string();
                    if password.is_empty() {
                        return false;
                    }
                    let home = std::env::home_dir().unwrap_or_default();
                    let (steno, path) = (steno.clone(), cx.prompt_for_new_path(&home, Some("Steno Export.steno")));
                    cx.spawn(async move |cx| {
                        if let Ok(Ok(Some(path))) = path.await {
                            cx.update(|cx| steno.send(Action::Export(path, password), cx));
                        }
                    })
                    .detach();
                    true
                })
        });
    }

    fn delete_everything(&self, window: &mut Window, cx: &mut Context<Self>) {
        let what = "Dictated texts, Calls and what Tab learned can't be brought back.";
        let action = || Action::DeleteEverything;
        self.confirm_deleting("Delete everything Steno saved?", what, "Delete All", action, window, cx);
    }

    fn confirm_deleting(
        &self,
        title: &'static str,
        what: &'static str,
        yes: &'static str,
        action: fn() -> Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let steno = self.steno.clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let steno = steno.clone();
            dialog
                .title(title)
                .description(what)
                .ok_text(yes)
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("Cancel")
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    steno.send(action(), cx);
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
