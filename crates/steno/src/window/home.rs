//! What was said, newest first: dictated texts and Calls in one list per day.
use super::Main;
use crate::{
    call_window::running,
    calls::Wish,
    look::{BODY, app_icon, push, symbol},
    menu::start,
    state::{Action, AppRule, Entry, Kind, Trouble},
};
use gpui_kit::{
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        clipboard::Clipboard,
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use jiff::{ToSpan, ZonedDateTime, civil::Date};

/// The width of the column with the three dots.
const MENU: f32 = 24.;
/// How many entries show at first, and with every Show More.
pub(super) const MOST: usize = 200;

impl Main {
    pub(super) fn home(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = self.state(cx);
        let trouble = state.trouble.map(|trouble| self.trouble(trouble));
        if state.history.is_empty() {
            let hold = format!("Hold {} in any app and talk.", state.talk_key.name());
            let nothing = self.nothing("waveform", "Nothing Said Yet", hold);
            return self.sections(trouble.into_iter().chain(self.call(cx)).chain([nothing]).collect());
        }
        let today = ZonedDateTime::now().date();
        if self.is_searching(cx) {
            let results = self.results(today, cx);
            let call = self.call(cx);
            let above = trouble.into_iter().chain(call).chain([self.home_search(cx)]);
            return self.sections(above.chain(results).collect());
        }
        let mut days: Vec<(Date, Vec<AnyElement>)> = vec![];
        for entry in state.history.iter().take(self.most) {
            let app = match &entry.kind {
                Kind::Dictated { app, .. } => state.app(app),
                Kind::Call { .. } => None,
            };
            let day = entry.at.date();
            if days.last().is_none_or(|(last, _)| *last != day) {
                days.push((day, vec![]));
            }
            days.last_mut().expect("pushed above").1.push(self.entry(entry, app, cx));
        }
        let sections = days.into_iter().map(|(day, rows)| self.look.section(day_name(day, today), rows));
        let more = (state.history.len() > self.most).then(|| self.show_more(cx));
        let search = self.home_search(cx);
        self.sections(trouble.into_iter().chain(self.call(cx)).chain([search]).chain(sections).chain(more).collect())
    }

    /// The Call that runs, or the way to start one. The likely choice takes one click.
    fn call(&self, cx: &App) -> Option<Div> {
        let state = self.state(cx);
        if let Some(call) = &state.call {
            let open = push("open call", "Open").on_click(self.sends(Action::Call(Wish::Open(call.id))));
            let end = push("end call", "End Call").on_click(self.sends(Action::Call(Wish::Stop)));
            let time = running(call.started_at.elapsed().unwrap_or_default());
            let time = if call.muted_by.is_some() {
                format!("Recording, {time}, muted")
            } else {
                format!("Recording, {time}")
            };
            return Some(self.look.row(call.title.clone(), time, [open, end].map(IntoElement::into_any_element)));
        }
        if !state.can_start_call() {
            return None;
        }
        let likely = state.call_apps.first().filter(|app| app.is_in_call);
        let (steno, apps) = (self.steno.clone(), state.call_apps.clone());
        let menu =
            move |menu: component::menu::PopupMenu, _: &mut Window, _: &mut Context<component::menu::PopupMenu>| {
                let item = |label: String, action: Action| {
                    let steno = steno.clone();
                    PopupMenuItem::new(label).on_click(move |_, _, cx| steno.send(action.clone(), cx))
                };
                let menu = apps.iter().fold(menu, |menu, app| menu.item(item(app.name.clone(), start(Some(app)))));
                let menu = if apps.is_empty() { menu } else { menu.separator() };
                menu.item(item("Only the Microphone".into(), start(None)))
            };
        let buttons = div().flex().items_center().gap(px(8.));
        Some(match likely {
            Some(app) => buttons
                .child(
                    push("start", format!("Start Call with {}", app.name))
                        .primary()
                        .on_click(self.sends(start(Some(app)))),
                )
                .child(push("other", "Other Call").dropdown_caret(true).dropdown_menu(menu)),
            None => buttons.child(push("start", "Start Call").dropdown_caret(true).dropdown_menu(menu)),
        })
    }

    fn trouble(&self, trouble: Trouble) -> Div {
        let (title, detail) = match trouble {
            Trouble::KeyLocked => {
                ("Steno can't open its data", "The Keychain is locked. Nothing is kept until it opens.")
            }
            Trouble::KeyMissing => (
                "Steno can't open its data",
                "Its key isn't in the Keychain. The data stays as it is, and nothing new is kept.",
            ),
            Trouble::DiskFull => ("The disk is full", "Nothing new is kept."),
            Trouble::OpenTwice => ("Steno is open twice", "Quit the other one. Until then, the sound here isn't kept."),
            Trouble::CantOpen => ("Steno can't open its data", "Nothing new is kept."),
        };
        let again = push("try again", "Try Again").on_click(self.sends(Action::TryAgain));
        self.look.row(title, detail, [again.into_any_element()])
    }

    fn entry(&self, entry: &Entry, app: Option<&AppRule>, cx: &Context<Self>) -> AnyElement {
        let look = self.look;
        let id = entry.id;
        let open = self.open.contains(&id);
        let text = entry.cleaned.as_ref().unwrap_or(&entry.raw);
        let time = entry.at.strftime("%H:%M").to_string();
        let (icon, title, about) = match &entry.kind {
            Kind::Dictated { .. } => {
                let (icon, about) = self.app_of(entry, cx);
                (icon, None, about)
            }
            Kind::Call { id, title, minutes, speakers } => (
                symbol("phone.fill", 22., look.secondary),
                Some((*id, title.clone())),
                format!("{minutes} min, {}", speakers.join(", ")),
            ),
        };
        let raw = open.then(|| self.raw(entry, &time));
        let more = entry.cleaned.is_some().then(|| {
            let label = if open { "Hide Raw" } else { "Show Raw" };
            Button::new(("raw", id))
                .link()
                .xsmall()
                .px_0()
                .label(label)
                .accessibility_label(format!("{label}, {time}"))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(id, cx)))
        });
        let row = div()
            .flex()
            .items_start()
            .gap(px(12.))
            .child(div().flex_none().size(px(28.)).flex().items_center().justify_center().child(icon))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .children(title.map(|(call, title)| {
                        let open =
                            Button::new(("open", id)).text().px_0().h(px(18.)).justify_start().label(title.clone());
                        let open = open.accessibility_label(format!("Open {title}, {time}")).text_size(px(BODY));
                        let open = open.font_weight(FontWeight::BOLD).text_color(look.label);
                        div().flex().child(open.on_click(self.sends(Action::Call(Wish::Open(call)))))
                    }))
                    .child(div().when(!open, |text| text.line_clamp(3).text_ellipsis()).child(text.clone()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .h(px(18.))
                            .child(look.caption(format!("{time}, {about}")).truncate())
                            .children(more),
                    ),
            )
            .children(self.controls(entry, app, &time));
        div().flex().flex_col().gap(px(8.)).child(row).children(raw).into_any_element()
    }

    /// Shows the whole text and the raw one, or hides them again.
    pub(super) fn toggle(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.open.remove(&id) {
            self.open.insert(id);
        }
        cx.notify();
    }

    /// The icon of the app that a text was for, and what to say about that.
    pub(super) fn app_of(&self, entry: &Entry, cx: &App) -> (Div, String) {
        let Kind::Dictated { app, inserted } = &entry.kind else { unreachable!("a dictated text") };
        let app = self.state(cx).app(app);
        let icon = app.map_or_else(|| symbol("app.dashed", 28., self.look.secondary), |app| app_icon(&app.path, 28.));
        let name = app.map_or("Unknown app", |app| &app.name);
        (icon, if *inserted { name.into() } else { "Not inserted".into() })
    }

    /// The raw text, in the same columns as the text above it.
    pub(super) fn raw(&self, entry: &Entry, time: &str) -> Div {
        let text = div().flex_1().min_w_0().child(self.look.caption("Raw"));
        let text = text.child(div().text_color(self.look.secondary).child(entry.raw.clone()));
        let row = div().flex().items_start().gap(px(12.)).pl(px(40.)).pr(px(MENU + 12.)).child(text);
        row.child(copy(format!("copy raw {}", entry.id), "raw text", &entry.raw, time))
    }

    /// Copy and the menu, behind an entry.
    pub(super) fn controls(&self, entry: &Entry, app: Option<&AppRule>, time: &str) -> [AnyElement; 2] {
        let text = entry.cleaned.as_ref().unwrap_or(&entry.raw);
        let menu = div().flex_none().w(px(MENU)).flex().justify_end().child(self.entry_menu(entry, app, time));
        [copy(format!("copy {}", entry.id), "text", text, time).into_any_element(), menu.into_any_element()]
    }

    fn entry_menu(&self, entry: &Entry, app: Option<&AppRule>, time: &str) -> impl IntoElement + use<> {
        let (steno, id) = (self.steno.clone(), entry.id);
        let app = app.map(|app| (app.id.clone(), app.name.clone()));
        Button::new(("more", id))
            .ghost()
            .small()
            .icon(component::IconName::Ellipsis)
            .accessibility_label(format!("More, {time}"))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let item = |label: String, action: Action| {
                    let steno = steno.clone();
                    PopupMenuItem::new(label).on_click(move |_, _, cx| steno.send(action.clone(), cx))
                };
                let menu = menu.item(item("Delete".into(), Action::DeleteEntry(id)));
                match &app {
                    Some((id, name)) => {
                        menu.item(item(format!("Delete All from {name}"), Action::DeleteApp(id.clone())))
                    }
                    None => menu,
                }
            })
    }

    /// What a page shows when it has nothing.
    pub(super) fn nothing(&self, icon: &'static str, title: &'static str, detail: impl Into<SharedString>) -> Div {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .pt(px(150.))
            .child(symbol(icon, 32., self.look.secondary))
            .child(self.look.headline(title))
            .child(self.look.caption(detail))
    }
}

fn copy(id: String, what: &str, text: &str, time: &str) -> Clipboard {
    let copy = Clipboard::new(SharedString::from(id)).small().accessibility_label(format!("Copy {what}, {time}"));
    copy.value(text.to_string()).label("Copy")
}

pub fn day_name(day: Date, today: Date) -> String {
    match day {
        _ if day == today => "Today".into(),
        _ if day == today.saturating_sub(1.day()) => "Yesterday".into(),
        _ if day.year() == today.year() => day.strftime("%A %-d %B").to_string(),
        _ => day.strftime("%-d %B %Y").to_string(),
    }
}
