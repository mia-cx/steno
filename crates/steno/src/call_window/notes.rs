//! The Notes of a Call. The owner can change every line, and each one leads to where it was said.
use super::{Jump, Look, clock, link, pane};
use crate::{
    calls::{Change, Page, Wish},
    look::{field, push, symbol},
    models::Package,
    state::{Action, Steno},
};
use gpui_kit::{
    base::dock::PanelEvent,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        input::{InputEvent, InputState},
        scroll::ScrollableElement,
    },
    prelude::FluentBuilder,
    *,
};
use std::collections::BTreeMap;
use steno_core::call::{Phase, Room};
use steno_notes::{Kind, Line, LineId};

pub struct NotesPane {
    steno: Steno,
    page: Entity<Page>,
    editing: Option<Editing>,
    focus: FocusHandle,
    /// The keyboard goes back to a line after it was edited.
    lines: BTreeMap<LineId, FocusHandle>,
    _changes: [Subscription; 2],
}

struct Editing {
    what: What,
    text: Entity<InputState>,
    _done: Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Line(LineId),
    New(Kind),
}

impl NotesPane {
    pub fn new(steno: Steno, page: Entity<Page>, cx: &mut Context<Self>) -> Self {
        let state = cx.observe(&steno.state, |_, _, cx| cx.notify());
        let changes = cx.subscribe(&page, |_, _, change: &Change, cx| {
            if matches!(change, Change::Opened(_) | Change::Notes(_) | Change::Status(_)) {
                cx.notify();
            }
        });
        Self {
            steno,
            page,
            editing: None,
            focus: cx.focus_handle(),
            lines: BTreeMap::new(),
            _changes: [state, changes],
        }
    }

    fn edit(&mut self, what: What, window: &mut Window, cx: &mut Context<Self>) {
        self.save(cx);
        let line = |id| self.page.read(cx).notes.lines().iter().find(|line| line.id == id).map(Line::to_string);
        let now = match what {
            What::Line(id) => line(id).unwrap_or_default(),
            What::New(_) => String::new(),
        };
        let text = cx.new(|cx| InputState::new(window, cx).default_value(now));
        text.update(cx, |text, cx| text.focus(window, cx));
        let done = cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.finish(true, window, cx),
            InputEvent::Blur => this.save(cx),
            _ => {}
        });
        self.editing = Some(Editing { what, text, _done: done });
        cx.notify();
    }

    /// Ends the change with the keyboard, which goes back to where it was.
    fn finish(&mut self, is_kept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let line = match self.editing.as_ref().map(|editing| editing.what) {
            Some(What::Line(id)) => self.lines.get(&id),
            _ => None,
        };
        window.focus(&line.unwrap_or(&self.focus).clone(), cx);
        if !is_kept {
            self.editing = None;
        }
        self.save(cx);
    }

    /// Keeps what was typed. A line without any text is removed.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(Editing { what, text, .. }) = self.editing.take() else { return };
        let (page, text) = (self.page.read(cx), text.read(cx).value().trim().to_owned());
        let wish = match what {
            What::New(kind) => (!text.is_empty()).then_some(Wish::AddNote(page.id, kind, text)),
            What::Line(id) if text.is_empty() => Some(Wish::RemoveNote(page.id, id)),
            What::Line(id) => {
                let line = page.notes.lines().iter().find(|line| line.id == id && line.to_string() != text);
                // Who and when are in the text now, so the owner can change those too.
                line.map(|line| Line { text, who: String::new(), when: String::new(), ..line.clone() })
                    .map(|line| Wish::EditNote(page.id, Box::new(line)))
            }
        };
        if let Some(wish) = wish {
            self.steno.clone().send(Action::Call(wish), cx);
        }
        cx.notify();
    }

    fn remove(&mut self, id: LineId, cx: &mut Context<Self>) {
        self.editing = None;
        let call = self.page.read(cx).id;
        self.steno.clone().send(Action::Call(Wish::RemoveNote(call, id)), cx);
        cx.notify();
    }

    fn section(&mut self, kind: Kind, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = Look::of(cx);
        let (title, add) = match kind {
            Kind::ToDo => ("To Do", "Add a to-do"),
            Kind::Decision => ("Decisions", "Add a decision"),
            Kind::Question => ("Open Questions", "Add an open question"),
        };
        let lines = self.page.read(cx).notes.lines().iter().filter(|line| line.kind == kind).cloned();
        let lines: Vec<_> = lines.collect::<Vec<_>>().into_iter().map(|line| self.line(line, cx)).collect();
        let new = self.editing.as_ref().filter(|editing| editing.what == What::New(kind));
        let new = new.map(|editing| div().py(px(3.)).child(field(&editing.text, add)));
        let plus = Button::new(title)
            .ghost()
            .xsmall()
            .child(symbol("plus", 11., look.secondary))
            .accessibility_label(add)
            .on_click(cx.listener(move |this, _, window, cx| this.edit(What::New(kind), window, cx)));
        let heading = div()
            .id(add)
            .role(Role::Heading)
            .aria_label(title)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(look.secondary)
            .child(title);
        let heading = div().flex().items_center().justify_between().h(px(24.)).child(heading).child(plus);
        div().flex().flex_col().child(heading).children(lines).children(new)
    }

    fn line(&mut self, line: Line, cx: &mut Context<Self>) -> AnyElement {
        let look = Look::of(cx);
        let id = line.id;
        if let Some(editing) = self.editing.as_ref().filter(|editing| editing.what == What::Line(id)) {
            let remove = Button::new("remove")
                .ghost()
                .small()
                .h(px(24.))
                .child(symbol("trash", 13., look.secondary))
                .accessibility_label("Remove this line");
            // The field would otherwise save and go away before the click.
            let remove = remove.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            let remove = remove.on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx)));
            let field = field(&editing.text, "Note").flex_1();
            return div().flex().gap(px(6.)).py(px(3.)).child(field).child(remove).into_any_element();
        }
        let text = line.to_string();
        let said = line.turns.last().map(|turn| {
            let turn = *turn;
            link(("said", u64::from(id.0)), clock(line.at), look)
                .accessibility_label(format!("Go to {} in the transcript", clock(line.at)))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Jump(turn))))
        });
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .child(
                div()
                    .id(("note", u64::from(id.0)))
                    .test_support()
                    .role(Role::Button)
                    .aria_label(format!("Edit: {text}"))
                    .track_focus(self.lines.entry(id).or_insert_with(|| cx.focus_handle().tab_stop(true)))
                    .flex_1()
                    .min_w_0()
                    .mx(px(-6.))
                    .px(px(4.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .border_2()
                    .border_color(transparent_black())
                    .focus_visible(|style| style.border_color(look.accent_ink))
                    .hover(|style| style.bg(look.button))
                    .cursor_text()
                    .child(text)
                    .on_click(cx.listener(move |this, _, window, cx| this.edit(What::Line(id), window, cx))),
            )
            // On the first line of the text.
            .child(div().flex_none().pt(px(5.)).children(said))
            .into_any_element()
    }
}

impl EventEmitter<PanelEvent> for NotesPane {}
impl EventEmitter<Jump> for NotesPane {}

impl Focusable for NotesPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pane!(NotesPane, "Notes", |_this| "Notes", |_this, _cx| None::<Div>);

impl Render for NotesPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let page = self.page.read(cx);
        // Without this the pane would look broken on a small Mac.
        let comes_later = page.notes.lines().is_empty()
            && page.status.as_ref().is_some_and(|now| now.phase == Phase::Recording && now.room < Room::Everything);
        let (state, package) = (self.steno.state.read(cx), Package::Notes);
        let needs_model = (!state.downloaded.contains(&package)).then(|| {
            let control = match state.downloading.get(&package) {
                Some(done) => look.caption(format!("Downloading, {:.0}%", done * 100.)).into_any_element(),
                None => {
                    let steno = self.steno.clone();
                    let get = push("get notes", "Download").primary();
                    get.on_click(move |_, _, cx| steno.send(Action::Download(package), cx)).into_any_element()
                }
            };
            look.row("Notes need a model", package.about(), [control])
        });
        let comes_later = comes_later && needs_model.is_none();
        let page = self.page.read(cx);
        let summary = Some(page.notes.summary.clone()).filter(|summary| !summary.is_empty());
        let sections =
            [Kind::ToDo, Kind::Decision, Kind::Question].map(|kind| self.section(kind, cx).into_any_element());
        let all = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .px(px(16.))
            .pt(px(10.))
            .pb(px(20.))
            .when(comes_later, |all| all.child(look.caption("This Mac makes the Notes after the call.")))
            .children(needs_model)
            .children(summary)
            .children(sections);
        div()
            .id("notes")
            .role(Role::Region)
            .aria_label("Notes")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.editing.is_some() {
                    this.finish(false, window, cx);
                }
            }))
            .size_full()
            .overflow_y_scrollbar()
            .child(all)
    }
}
