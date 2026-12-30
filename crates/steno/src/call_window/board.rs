//! A whiteboard that the owner asked for. A model draws on it, and the owner can change everything.
//!
//! What the owner does shows at once, and goes to the Engine as a [`Step`]. Whatever comes from there gets the steps on top
//! that it doesn't have yet.
use super::{
    Look,
    drawing::{Arrow, Curve, Drawing, LINE, Rect, SMALL, Side, Spot, TEXT, Thing, View, name},
    pane,
};
use crate::{
    calls::{
        Change, Page, Paper, Wish, Work,
        step::{self, Step, Typing, owner},
    },
    look::{BODY, push},
    state::{Action, Steno},
};
use gpui_kit::{
    base::dock::PanelEvent,
    component::{
        Sizable,
        button::Button,
        input::{InputEvent, Position, Textarea, TextareaState},
        menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    time::{SystemTime, UNIX_EPOCH},
};
use steno_notes::Whiteboard;

actions!(board, [Undo, Redo, Edit, Remove, Left, Right, Up, Down, FarLeft, FarRight, FarUp, FarDown, Finish]);

/// How far an arrow key moves a box, and with Shift.
const NUDGE: i64 = 10;
const FAR: i64 = 100;
/// A hand that trembles this much still clicks.
const TREMBLE: f32 = 3.;
/// Around a box, where the starts of new arrows are.
const RIM: f32 = 9.;

pub struct BoardPane {
    steno: Steno,
    page: Entity<Page>,
    name: String,
    /// The board as it shows, as a file, and where everything on it is.
    board: Whiteboard,
    file: Value,
    drawing: Drawing,
    /// What the Engine doesn't have yet, and how many steps it got in all.
    on_the_way: VecDeque<Step>,
    sent: u64,
    done: Vec<Step>,
    undone: Vec<Step>,
    looks: Looks,
    /// Where the board is in the window.
    bounds: Bounds<Pixels>,
    pull: Option<Pull>,
    editor: Option<Editor>,
    handles: HashMap<String, FocusHandle>,
    /// The thing with the keyboard, and where it was.
    last_focused: Option<(String, FocusHandle, Spot)>,
    focus: FocusHandle,
    _changes: [Subscription; 2],
}

/// What the owner looks at.
enum Looks {
    /// They did nothing yet. See [`View::first`].
    First,
    /// Everything, also what comes later.
    All,
    Here(View),
}

/// Something that the owner holds with the mouse.
enum Pull {
    /// A box, or a group with what was in it when they took it.
    Move { ids: Vec<String>, from: Spot, by: [i64; 2] },
    /// A new arrow, from this side of a box to the pointer.
    Arrow { from: String, side: Side, to: Spot },
}

/// The text of one thing, while the owner changes it.
struct Editor {
    typing: Typing,
    /// It was added for this, so without a text it goes again.
    is_new: bool,
    field: Entity<TextareaState>,
    _typed: Subscription,
}

impl BoardPane {
    pub fn new(steno: Steno, page: Entity<Page>, name: String, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(&page, |this, _, change: &Change, cx| {
            if matches!(change, Change::Opened(_)) || matches!(change, Change::Paper(paper) if paper.name == this.name)
            {
                this.take_in(cx);
            }
        });
        // Its Engine would wait for the end of a text for ever.
        let gone = cx.on_release(|this, cx| {
            if this.editor.take().is_some_and(|editor| editor.typing.done().is_some()) {
                let wish = Wish::EditBoard(this.page.read(cx).id, this.name.clone(), Box::default());
                this.steno.send(Action::Call(wish), cx);
            }
        });
        let mut this = Self {
            steno,
            page,
            name,
            board: Whiteboard::default(),
            file: Value::Null,
            drawing: Drawing::default(),
            on_the_way: VecDeque::new(),
            sent: 0,
            done: Vec::new(),
            undone: Vec::new(),
            looks: Looks::First,
            bounds: Bounds::default(),
            pull: None,
            editor: None,
            handles: HashMap::new(),
            last_focused: None,
            // The dock has the same one around the title, so as a stop it would skip what is beside that.
            focus: cx.focus_handle(),
            _changes: [changes, gone],
        };
        this.sent = this.paper(cx).map_or(0, |paper| paper.steps);
        this.take_in(cx);
        this
    }

    fn paper<'a>(&self, cx: &'a App) -> Option<&'a Paper> {
        self.page.read(cx).papers.iter().find(|paper| paper.name == self.name)
    }

    fn heading(&self) -> SharedString {
        self.name.trim_end_matches(".canvas").to_owned().into()
    }

    /// Takes the board as the Engine has it now.
    fn take_in(&mut self, cx: &mut Context<Self>) {
        let now = self.paper(cx).and_then(|paper| Some((paper.steps, paper.sheet.board()?.clone())));
        let Some((steps, board)) = now else {
            return;
        };
        let missing = self.sent.saturating_sub(steps) as usize;
        self.on_the_way.drain(..self.on_the_way.len().saturating_sub(missing));
        self.board = board;
        for step in &self.on_the_way {
            let _ = step.apply_to(&mut self.board);
        }
        self.file = step::file(&self.board);
        self.redraw(cx);
    }

    fn redraw(&mut self, cx: &mut Context<Self>) {
        self.drawing = match &self.pull {
            // By the same rules as when it is let go, so the arrows already turn on the way.
            Some(Pull::Move { ids, by, .. }) => {
                let mut board = self.board.clone();
                let _ = Step::between(&self.file, &owner::moves(&self.file, ids, *by)).apply_to(&mut board);
                Drawing::of(&step::file(&board))
            }
            _ => Drawing::of(&self.file),
        };
        let all =
            |id: &String| self.drawing.find(id).is_some() || self.drawing.arrows.iter().any(|arrow| arrow.id == *id);
        self.handles.retain(|id, _| all(id));
        cx.notify();
    }

    fn send(&mut self, step: Step, cx: &mut Context<Self>) {
        let _ = step.apply_to(&mut self.board);
        self.file = step::file(&self.board);
        self.sent += 1;
        self.on_the_way.push_back(step.clone());
        self.redraw(cx);
        let wish = Wish::EditBoard(self.page.read(cx).id, self.name.clone(), step.into());
        self.steno.clone().send(Action::Call(wish), cx);
    }

    /// Changes the board to this. It can be undone as one thing.
    fn change(&mut self, after: &Value, cx: &mut Context<Self>) {
        let step = Step::between(&self.file, after);
        if !step.is_empty() {
            self.done.push(step.clone());
            self.undone.clear();
            self.send(step, cx);
        }
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(step) = self.done.pop().map(Step::undone) {
            self.undone.push(step.clone());
            self.send(step, cx);
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(step) = self.undone.pop().map(Step::undone) {
            self.done.push(step.clone());
            self.send(step, cx);
        }
    }

    fn add(&mut self, middle: Spot, window: &mut Window, cx: &mut Context<Self>) {
        let size = [Whiteboard::WIDTH, Whiteboard::height("")];
        let at = [0, 1].map(|way| middle[way].round() as i64 - size[way] / 2);
        let id = new_id();
        self.stay();
        self.change(&owner::adds_box(&self.file, &id, at), cx);
        self.edit(&id, true, window, cx);
    }

    fn connect(&mut self, from: &str, to: &str, sides: Option<[Side; 2]>, cx: &mut Context<Self>) {
        let [Some(start), Some(end)] = [from, to].map(|id| self.drawing.find(id)) else { return };
        let towards = |one: &Thing, other: &Thing| Side::towards(&one.rect, other.rect.middle());
        let sides = sides.unwrap_or([towards(start, end), towards(end, start)]).map(Side::name);
        self.change(&owner::connects(&self.file, &new_id(), [from, to], sides), cx);
    }

    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        self.change(&owner::deletes(&self.file, id), cx);
    }

    /// Follows the keyboard. When what it was on is gone, it goes to the nearest box.
    fn follow_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.focused(window) {
            if self.last_focused.as_ref().is_none_or(|(last, ..)| *last != id) {
                self.look_at(&id);
            }
            let place = self.rect_of(&id).map(|rect| rect.middle()).unwrap_or_default();
            self.last_focused = Some((id.clone(), self.handles[&id].clone(), place));
        } else if let Some((_, _, place)) = self.last_focused.take().filter(|(_, handle, _)| handle.is_focused(window))
        {
            let far = |thing: &&Thing| {
                let [x, y] = thing.rect.middle();
                (x - place[0]).hypot(y - place[1])
            };
            let nearest = self.drawing.boxes.iter().min_by(|one, other| far(one).total_cmp(&far(other)));
            let next = nearest.map(|thing| thing.id.clone()).map(|id| self.handle(&id, cx));
            let next = next.unwrap_or_else(|| self.focus.clone());
            window.defer(cx, move |window, cx| window.focus(&next, cx));
        }
    }

    fn rect_of(&self, id: &str) -> Option<Rect> {
        let arrow = self.drawing.arrows.iter().find(|arrow| arrow.id == id).map(|arrow| arrow.label);
        arrow.or_else(|| self.drawing.find(id).map(|thing| thing.rect))
    }

    fn text_of(&self, id: &str) -> Option<String> {
        let arrow = self.drawing.arrows.iter().find(|arrow| arrow.id == id).map(|arrow| arrow.text.clone());
        arrow.or_else(|| self.drawing.find(id).map(|thing| thing.text.clone()))
    }

    fn edit(&mut self, id: &str, is_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(cx);
        let Some(text) = self.text_of(id) else { return };
        let last = text.lines().last().unwrap_or_default().encode_utf16().count();
        let end = Position::new(text.lines().count().saturating_sub(1) as u32, last as u32);
        let field = cx.new(|cx| TextareaState::new(window, cx).default_value(text.clone()));
        field.update(cx, |field, cx| {
            field.focus(window, cx);
            field.set_cursor_position(end, window, cx);
        });
        let typed = cx.subscribe(&field, |this, field, event, cx| match event {
            InputEvent::Change => {
                let Some(editor) = &mut this.editor else { return };
                // Every letter is kept at once, so closing the window loses nothing.
                let step = editor.typing.types(&this.file, &field.read(cx).value());
                this.send(step, cx);
            }
            InputEvent::Blur => this.finish(cx),
            _ => {}
        });
        self.stay();
        self.editor = Some(Editor { typing: Typing::new(id, &text), is_new, field, _typed: typed });
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        let Some(Editor { typing, is_new, field, .. }) = self.editor.take() else { return };
        let id = typing.id.clone();
        let all = typing.done();
        if all.is_some() {
            self.send(Step::default(), cx);
        }
        let all = all.filter(|all| !all.is_empty());
        if is_new && field.read(cx).value().trim().is_empty() {
            // It was a mistake, so nothing of it is left to undo.
            self.done.retain(|step| !step.adds(&id));
            self.send(Step::between(&self.file, &owner::deletes(&self.file, &id)), cx);
        } else if let Some(all) = all {
            // All letters together are one thing to undo.
            self.done.push(all);
            self.undone.clear();
        }
        cx.notify();
    }

    /// Which box, group or arrow has the keyboard.
    fn focused(&self, window: &Window) -> Option<String> {
        self.handles.iter().find(|(_, handle)| handle.is_focused(window)).map(|(id, _)| id.clone())
    }

    fn nudge(&mut self, by: [i64; 2], window: &Window, cx: &mut Context<Self>) {
        let Some(id) = self.focused(window).filter(|id| self.drawing.find(id).is_some()) else { return };
        self.stay();
        self.change(&owner::moves(&self.file, &self.drawing.with_inside(&id), by), cx);
        self.look_at(&id);
    }

    fn room(&self) -> Spot {
        [self.bounds.size.width.into(), self.bounds.size.height.into()]
    }

    fn now(&self) -> View {
        match self.looks {
            Looks::First => View::first(self.drawing.whole(), self.room()),
            Looks::All => View::all(self.drawing.whole(), self.room()),
            Looks::Here(view) => view,
        }
    }

    /// What shows now stays where it is, while the owner works on it.
    fn stay(&mut self) {
        self.looks = Looks::Here(self.now());
    }

    fn look_at(&mut self, id: &str) {
        let rect = self.rect_of(id);
        if let Some(rect) = rect.filter(|_| !matches!(self.looks, Looks::All)) {
            let now = self.now();
            let view = now.showing(rect, self.room());
            // What is in sight already moves nothing.
            if view != now {
                self.looks = Looks::Here(view);
            }
        }
    }

    fn spot(&self, at: Point<Pixels>) -> Spot {
        let at = at - self.bounds.origin;
        [at.x.into(), at.y.into()]
    }

    fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let by = event.delta.pixel_delta(px(20.));
        let by: Spot = [by.x.into(), by.y.into()];
        let now = self.now();
        self.looks = Looks::Here(if event.modifiers.platform {
            now.zoomed((by[1] / 200.).exp(), self.spot(event.position))
        } else {
            now.moved(by)
        });
        cx.notify();
    }

    fn drag(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (at, scale) = (self.spot(at), self.now().scale);
        match &mut self.pull {
            Some(Pull::Move { from, by, .. }) => {
                let far = [0, 1].map(|way| at[way] - from[way]);
                // It only comes along once it is surely no click.
                if *by != [0, 0] || far[0].hypot(far[1]) > TREMBLE {
                    *by = far.map(|far| (far / scale).round() as i64);
                }
            }
            Some(Pull::Arrow { to, .. }) => *to = at,
            None => return,
        }
        self.stay();
        self.redraw(cx);
    }

    fn drop_it(&mut self, cx: &mut Context<Self>) {
        match self.pull.take() {
            Some(Pull::Move { ids, by, .. }) => {
                self.redraw(cx);
                self.change(&owner::moves(&self.file, &ids, by), cx);
            }
            Some(Pull::Arrow { from, side, to }) => {
                let spot = self.now().to_board(to);
                let start = self.drawing.find(&from).map(|thing| thing.rect.middle()).unwrap_or_default();
                let target = self.drawing.boxes.iter().rfind(|thing| thing.rect.holds(spot));
                if let Some((id, rect)) = target.map(|thing| (thing.id.clone(), thing.rect)) {
                    self.connect(&from, &id, Some([side, Side::towards(&rect, start)]), cx);
                }
                self.redraw(cx);
            }
            None => {}
        }
    }

    fn controls(&self, cx: &mut Context<Self>) -> Option<Div> {
        let is_drawing = matches!(self.paper(cx)?.work, Work::Waits | Work::Runs);
        let button = |id: &'static str, label| Button::new(id).xsmall().text_size(px(BODY)).label(label);
        let add = button("add box", "Add Box").on_click(cx.listener(|this, _, window, cx| {
            let room = this.room();
            let middle = this.now().to_board(room.map(|side| side / 2.));
            this.add(middle, window, cx);
        }));
        let all = button("show all", "Show All").on_click(cx.listener(|this, _, _, cx| {
            this.looks = Looks::All;
            cx.notify();
        }));
        let controls = div().flex().items_center().gap(px(6.)).pr(px(4.));
        Some(controls.when(is_drawing, |all| all.child(Look::of(cx).caption("Drawing…"))).child(add).child(all))
    }

    /// The field in place of a text.
    fn field(&self, id: &str, name: &'static str, size: f32, line: f32) -> Option<AnyElement> {
        /// The kit keeps this free on both sides, and then the text would jump.
        const KIT: f32 = 4.;
        let editor = self.editor.as_ref().filter(|editor| editor.typing.id == id)?;
        let field = Textarea::new(&editor.field).xsmall().appearance(false).size_full().p_0();
        let field = field.text_size(px(size)).line_height(px(line)).aria_label(name);
        Some(div().flex_1().h_full().mx(px(-KIT)).child(field).into_any_element())
    }

    fn handle(&mut self, id: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.handles.entry(id.into()).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone()
    }

    /// Does what every box, group and arrow does with the mouse.
    fn live<E: StatefulInteractiveElement + Styled>(
        &mut self,
        all: E,
        id: &str,
        moves: bool,
        cx: &mut Context<Self>,
    ) -> E {
        let handle = self.handle(id, cx);
        let (accent, id) = (Look::of(cx).accent, id.to_owned());
        all.role(Role::Button).focus(|style| style.border_color(accent)).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if this.editor.as_ref().is_some_and(|editor| editor.typing.id == id) {
                    return;
                }
                window.focus(&handle, cx);
                if event.click_count == 2 {
                    this.pull = None;
                    this.edit(&id, false, window, cx);
                } else if moves {
                    let (ids, from) = (this.drawing.with_inside(&id), this.spot(event.position));
                    this.pull = Some(Pull::Move { ids, from, by: [0, 0] });
                }
            }),
        )
    }

    fn thing(&mut self, thing: &Thing, view: View, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, scale) = (Look::of(cx), view.scale);
        let id = thing.id.clone();
        let label = if thing.text.trim().is_empty() { "Empty box".into() } else { thing.text.clone() };
        let field = self.field(&id, "Text of the box", TEXT * scale, LINE * scale);
        let is_field = field.is_some();
        let text = field.unwrap_or_else(|| div().w_full().child(thing.text.clone()).into_any_element());
        let inside = div()
            .id(SharedString::from(format!("box {id}")))
            .test_support()
            .track_focus(&self.handle(&id, cx))
            .aria_label(label)
            .flex()
            .size_full()
            .px(px(10. * scale))
            // As much as a box has above its first line, so one line stands in the middle.
            .pt(px((Whiteboard::height("") as f32 - LINE) / 2. * scale))
            .overflow_hidden()
            .rounded(px(8. * scale))
            .border_1()
            .border_color(look.secondary.opacity(0.55))
            .bg(look.window)
            .text_size(px(TEXT * scale))
            .line_height(px(LINE * scale))
            .child(text);
        let has_focus = self.handles.get(&id).is_some_and(|handle| handle.is_focused(window)) || is_field;
        let inside = self.live(inside, &id, true, cx).when(has_focus, |all| all.border_color(look.accent));
        let group = SharedString::from(format!("around {id}"));
        let starts = Side::ALL.map(|side| {
            let from = id.clone();
            let on_press = cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let to = this.spot(event.position);
                this.pull = Some(Pull::Arrow { from: from.clone(), side, to });
            });
            let across = |all: Div| if matches!(side, Side::Top | Side::Bottom) { all.w_full() } else { all.h_full() };
            let place = match side {
                Side::Top => across(div()).top_0().left_0(),
                Side::Bottom => across(div()).bottom_0().left_0(),
                Side::Left => across(div()).left_0().top_0(),
                Side::Right => across(div()).right_0().top_0(),
            };
            let dot = div()
                .id(SharedString::from(format!("{} of {id}", side.name())))
                .test_support()
                .size(px(RIM + 1.))
                .rounded_full()
                .bg(look.accent)
                .cursor(CursorStyle::Crosshair)
                .on_mouse_down(MouseButton::Left, on_press)
                .when(!has_focus, |dot| dot.invisible().group_hover(group.clone(), Styled::visible));
            place.absolute().flex().items_center().justify_center().child(dot)
        });
        let at = view.to_screen(thing.rect.at);
        div()
            .group(group.clone())
            .absolute()
            .left(px(at[0] - RIM))
            .top(px(at[1] - RIM))
            .w(px(thing.rect.size[0] * scale + 2. * RIM))
            .h(px(thing.rect.size[1] * scale + 2. * RIM))
            .p(px(RIM))
            .children(starts)
            .child(inside.context_menu(self.menu(&id, true, cx)))
    }

    /// The name on a group, above everything that comes close to it.
    fn group_name(&mut self, group: &Thing, view: View, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, scale) = (Look::of(cx), view.scale);
        let field = self.field(&group.id, "Name of the group", SMALL * scale, 18. * scale - 2.);
        let is_field = field.is_some();
        let has_focus = self.handles.get(&group.id).is_some_and(|handle| handle.is_focused(window)) || is_field;
        let text = field.unwrap_or_else(|| div().truncate().child(group.text.clone()).into_any_element());
        let label = if group.text.is_empty() { "Group without a name".into() } else { group.text.clone() };
        let all = div()
            .id(SharedString::from(format!("group {}", group.id)))
            .test_support()
            .track_focus(&self.handle(&group.id, cx))
            .aria_label(label)
            .size_full()
            .px(px(4. * scale))
            .rounded(px(4. * scale))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .bg(look.sidebar)
            .text_size(px(SMALL * scale))
            .line_height(px(18. * scale - 2.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(text);
        let all = self.live(all, &group.id, true, cx).when(has_focus, |all| all.border_color(look.accent));
        let mut rect = name(group);
        if is_field {
            rect.size[0] = rect.size[0].max(160.);
        }
        placed(rect, view).child(all.context_menu(self.menu(&group.id, false, cx)))
    }

    fn words(&mut self, arrow: &Arrow, view: View, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, scale) = (Look::of(cx), view.scale);
        let field = self.field(&arrow.id, "Text on the arrow", SMALL * scale, 18. * scale - 2.);
        let is_field = field.is_some();
        let has_focus = self.handles.get(&arrow.id).is_some_and(|handle| handle.is_focused(window)) || is_field;
        let is_empty = arrow.text.is_empty() && !is_field;
        let [from, to] = arrow.ends.each_ref().map(|id| self.drawing.find(id).map_or("", |thing| &thing.text));
        let label = format!("Arrow from {from} to {to}");
        let label = if arrow.text.is_empty() { label } else { format!("{label}: {}", arrow.text) };
        let group = SharedString::from(format!("around {}", arrow.id));
        let dot = div().size(px(8.)).rounded_full().bg(look.accent);
        let dot = dot.when(!has_focus, |dot| dot.invisible().group_hover(group.clone(), Styled::visible));
        let text = field.unwrap_or_else(|| match is_empty {
            true => dot.into_any_element(),
            false => div().truncate().child(arrow.text.clone()).into_any_element(),
        });
        let all = div()
            .id(SharedString::from(format!("arrow {}", arrow.id)))
            .test_support()
            .track_focus(&self.handle(&arrow.id, cx))
            .aria_label(label)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4. * scale))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .when(!is_empty, |all| all.bg(look.window))
            .text_size(px(SMALL * scale))
            .line_height(px(18. * scale - 2.))
            .text_color(if is_field { look.label } else { look.secondary })
            .child(text);
        let all =
            self.live(all, &arrow.id, false, cx).when(has_focus && !is_empty, |all| all.border_color(look.accent));
        let mut rect = arrow.label;
        if is_field && rect.size[0] < 160. {
            rect = Rect { at: [rect.middle()[0] - 80., rect.at[1]], size: [160., rect.size[1]] };
        }
        placed(rect, view).group(group).child(all.context_menu(self.menu(&arrow.id, false, cx)))
    }

    fn menu(
        &self,
        id: &str,
        is_box: bool,
        cx: &mut Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let (this, id) = (cx.entity(), id.to_owned());
        move |menu, window, cx| {
            let act = |act: fn(&mut Self, &str, &mut Window, &mut Context<Self>)| {
                let (this, id) = (this.clone(), id.clone());
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| act(this, &id, window, cx));
                }
            };
            let board = this.read(cx);
            let others: Vec<_> = board.drawing.boxes.iter().filter(|thing| is_box && thing.id != id).cloned().collect();
            let menu = menu.item(
                PopupMenuItem::new("Edit").on_click(act(|this, id, window, cx| this.edit(id, false, window, cx))),
            );
            let menu = if others.is_empty() {
                menu
            } else {
                let (this, id) = (this.clone(), id.clone());
                menu.submenu("Arrow to", window, cx, move |menu, _, _| {
                    others.iter().fold(menu, |menu, other| {
                        let (this, id, to) = (this.clone(), id.clone(), other.id.clone());
                        let name = if other.text.is_empty() { "Empty box".into() } else { other.text.clone() };
                        menu.item(PopupMenuItem::new(name).on_click(move |_, _, cx| {
                            this.update(cx, |this, cx| this.connect(&id, &to, None, cx));
                        }))
                    })
                })
            };
            menu.item(PopupMenuItem::new("Delete").on_click(act(|this, id, _, cx| this.remove(id, cx))))
        }
    }

    /// The lines of all arrows, and of the one that the owner is drawing.
    fn lines(&self, view: View, look: Look) -> impl IntoElement {
        let mut curves: Vec<_> = self.drawing.arrows.iter().map(|arrow| (arrow.curve, look.secondary)).collect();
        if let Some(Pull::Arrow { from, side, to }) = &self.pull
            && let Some(start) = self.drawing.find(from).map(|thing| thing.rect.side(*side))
        {
            curves.push((Curve::between(start, (view.to_board(*to), [0., 0.])), look.accent));
        }
        let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            let at = |spot: Spot| {
                let [x, y] = view.to_screen(spot);
                bounds.origin + point(px(x), px(y))
            };
            for (curve, color) in curves {
                let [start, bend, turn, end] = curve.0.map(at);
                let mut line = PathBuilder::stroke(px(1.5));
                line.move_to(start);
                line.cubic_bezier_to(end, bend, turn);
                let [tip, left, right] = curve.head(9.).map(at);
                let mut head = PathBuilder::fill();
                head.move_to(tip);
                head.line_to(left);
                head.line_to(right);
                head.close();
                for path in [line.build(), head.build()].into_iter().flatten() {
                    window.paint_path(path, color);
                }
            }
        };
        canvas(|_, _, _| {}, paint).absolute().size_full()
    }

    /// Keeps where the board is in the window, and holds on to what the mouse drags when it leaves the pane.
    fn listener(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (view, known) = (cx.entity(), self.bounds);
        let on_size = view.clone();
        let measure = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            if bounds != known {
                cx.defer(move |cx| {
                    on_size.update(cx, |this, cx| {
                        this.bounds = bounds;
                        cx.notify();
                    });
                });
            }
        };
        canvas(measure, move |_, (), window, _| {
            let on_move = view.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && on_move.read(cx).pull.is_some() {
                    on_move.update(cx, |this, cx| this.drag(event.position, cx));
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && view.read(cx).pull.is_some() {
                    view.update(cx, |this, cx| this.drop_it(cx));
                }
            });
        })
        .absolute()
        .size_full()
    }
}

/// Its own ids look like nobody else's.
fn new_id() -> String {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    format!("owner-{:x}", time.as_nanos())
}

fn placed(rect: Rect, view: View) -> Div {
    let at = view.to_screen(rect.at);
    let [width, height] = rect.size.map(|side| px(side * view.scale));
    div().absolute().left(px(at[0])).top(px(at[1])).w(width).h(height)
}

impl EventEmitter<PanelEvent> for BoardPane {}

impl Focusable for BoardPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pane!(BoardPane, "Whiteboard", |this| this.heading(), |this, cx| this.controls(cx));

impl Render for BoardPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        self.follow_focus(window, cx);
        let nudge =
            |by: [i64; 2]| move |this: &mut Self, window: &Window, cx: &mut Context<Self>| this.nudge(by, window, cx);
        macro_rules! moves {
            ($all:expr, $($action:ident $by:expr),*) => {
                $all$(.on_action(cx.listener(move |this, _: &$action, window, cx| nudge($by)(this, window, cx))))*
            };
        }
        let all = div()
            .id("board")
            .test_support()
            .key_context("Board")
            .role(Role::Region)
            .aria_label(self.heading())
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.undo(cx)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.redo(cx)))
            .on_action(cx.listener(|this, _: &Edit, window, cx| {
                if let Some(id) = this.focused(window) {
                    this.edit(&id, false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Remove, window, cx| {
                if let Some(id) = this.focused(window) {
                    this.remove(&id, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Finish, window, cx| {
                if let Some(id) = this.editor.as_ref().map(|editor| editor.typing.id.clone()) {
                    this.finish(cx);
                    window.focus(this.handles.get(&id).unwrap_or(&this.focus), cx);
                }
            }))
            .on_scroll(cx.listener(|this, event, _, cx| this.scroll(event, cx)))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                this.looks = Looks::Here(this.now().zoomed(1. + event.delta, this.spot(event.position)));
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if event.click_count == 2 {
                        let spot = this.now().to_board(this.spot(event.position));
                        this.add(spot, window, cx);
                    }
                }),
            );
        let all = moves!(
            all,
            Left [-NUDGE, 0], Right [NUDGE, 0], Up [0, -NUDGE], Down [0, NUDGE],
            FarLeft [-FAR, 0], FarRight [FAR, 0], FarUp [0, -FAR], FarDown [0, FAR]
        );
        let all = all.child(self.listener(cx));
        if self.bounds.size.width <= px(0.) {
            return all;
        }
        let failed = self.paper(cx).is_some_and(|paper| paper.work == Work::Failed).then(|| {
            let again = Wish::DraftAgain(self.page.read(cx).id, self.name.clone());
            let steno = self.steno.clone();
            let again =
                push("again", "Try Again").on_click(move |_, _, cx| steno.send(Action::Call(again.clone()), cx));
            let row = look.row("It couldn't be drawn", "", [again.into_any_element()]);
            div().absolute().top_0().left_0().w_full().px(px(20.)).py(px(10.)).bg(look.window).child(row)
        });
        let (view, drawing) = (self.now(), self.drawing.clone());
        let mut boxes = drawing.boxes.clone();
        // The keyboard goes through them as somebody reads.
        boxes.sort_by(|one, other| {
            (one.rect.at[1], one.rect.at[0]).partial_cmp(&(other.rect.at[1], other.rect.at[0])).expect("numbers")
        });
        let groups = drawing.groups.iter().map(|group| {
            let area = placed(group.rect, view).rounded(px(12. * view.scale)).bg(look.sidebar);
            area.border_1().border_color(look.divider)
        });
        let boxes: Vec<_> = boxes.iter().map(|thing| self.thing(thing, view, window, cx).into_any_element()).collect();
        let words: Vec<_> =
            drawing.arrows.iter().map(|arrow| self.words(arrow, view, window, cx).into_any_element()).collect();
        let names: Vec<_> =
            drawing.groups.iter().map(|group| self.group_name(group, view, window, cx).into_any_element()).collect();
        all.children(groups)
            .child(self.lines(view, look))
            .children(boxes)
            .children(words)
            .children(names)
            .children(failed)
    }
}

pub fn bind_keys(cx: &mut App) {
    let here = Some("Board");
    cx.bind_keys([
        KeyBinding::new("cmd-z", Undo, here),
        KeyBinding::new("shift-cmd-z", Redo, here),
        KeyBinding::new("enter", Edit, here),
        KeyBinding::new("backspace", Remove, here),
        KeyBinding::new("delete", Remove, here),
        KeyBinding::new("escape", Finish, here),
        KeyBinding::new("left", Left, here),
        KeyBinding::new("right", Right, here),
        KeyBinding::new("up", Up, here),
        KeyBinding::new("down", Down, here),
        KeyBinding::new("shift-left", FarLeft, here),
        KeyBinding::new("shift-right", FarRight, here),
        KeyBinding::new("shift-up", FarUp, here),
        KeyBinding::new("shift-down", FarDown, here),
    ]);
}
