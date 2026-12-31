//! A drawing board that the owner asked for. A model draws on it, and the owner can change everything.
//!
//! What the owner does shows at once, and goes to the Engine as a [`Step`]. Whatever comes from there gets the steps on top
//! that it doesn't have yet, and then what the hand is doing at this moment. So nothing jumps under it.
mod bar;
mod images;
mod letters;
mod paint;
mod speak;
#[cfg(test)]
mod tests;
mod view;

use super::{Look, pane};
use crate::{
    calls::{Change, Page, Paper, Sheet, Wish, Work},
    look::{BODY, push},
    picture,
    state::{Action as Asked, Steno},
};
use bar::Tool;
use gpui_kit::{
    base::dock::PanelEvent,
    component::{
        Sizable,
        button::Button,
        input::{Copy, Cut, InputEvent, Paste, Position, Redo, SelectAll, Textarea, TextareaState, Undo},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use images::Images;
use paint::{Paint, Stroke};
use std::{
    collections::VecDeque,
    time::{SystemTime, UNIX_EPOCH},
};
use steno_board::{Drag, Drawing, Eraser, Grip, HEIGHT, Keys, Kind, Layer, Pen, Rect, Step, Typing, WIDTH, Weight};
use view::View;

type Spot = steno_board::Point;

/// Takes another tool.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = board, no_json)]
struct Take(Tool);

/// Moves what is selected.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = board, no_json)]
struct Nudge(i8, i8, bool);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = board, no_json)]
struct Order(Layer);

actions!(board, [Edit, Remove, Escape, Copies, Bundle, Unbundle, ShowAll, Larger, Smaller, RealSize, Next, Before]);

/// How far an arrow key moves something, and with Shift.
const NUDGE: f64 = 1.;
const FAR: f64 = 10.;
/// A hand that trembles this much still clicks.
const TREMBLE: f64 = 3.;
/// On the screen: how near to a line and to a grip still counts, how far above the grip to turn is, and how far the eraser goes.
const NEAR: f64 = 6.;
const GRIP: f64 = 9.;
const TURN: f64 = 24.;
const ERASER: f64 = 8.;
/// Between something and the line that says that it is selected.
const OUTSIDE: f64 = 4.;
/// So near to a side of something else, a move lines up with it.
const SNAP: f64 = 6.;

pub struct BoardPane {
    steno: Steno,
    page: Entity<Page>,
    name: String,
    /// The board with everything that the owner did, and the same with what the hand is doing now.
    drawing: Drawing,
    shown: Drawing,
    /// What the Engine doesn't have yet, and how many steps it got in all.
    on_the_way: VecDeque<Step>,
    sent: u64,
    done: Vec<Step>,
    undone: Vec<Step>,
    looks: Looks,
    /// Where the board is in the window.
    bounds: Bounds<Pixels>,
    tool: Tool,
    /// What was chosen last. The next thing gets it too.
    look: steno_board::Look,
    selected: Vec<String>,
    pull: Option<Pull>,
    /// The owner holds the space bar, and then the hand moves the board.
    has_space: bool,
    cursor: CursorStyle,
    images: Images,
    /// The last image couldn't be read, or the last export didn't get to its place.
    has_no_image: bool,
    has_no_file: bool,
    /// What was selected is too much for the clipboard, or what is on it for a board.
    has_no_copy: bool,
    has_no_paste: bool,
    editor: Option<Editor>,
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

/// What the owner does with the mouse, from the press until they let go.
struct Pull {
    what: What,
    /// The board and the selection at the press.
    before: Drawing,
    selected: Vec<String>,
    from: Spot,
    to: Spot,
    /// The name for copies that this pull makes.
    copies: String,
    /// The press in the window, and whether it surely is no click.
    start: Point<Pixels>,
    last: Point<Pixels>,
    has_moved: bool,
    keys: Modifiers,
    /// The same board with what the hand did so far, and the lines to show for that.
    after: Drawing,
    /// Somebody else changed the board since the press. Only then it takes a step to put this on top, because working that out
    /// for thousands of things takes longer than moving them.
    is_behind: bool,
    lines: Vec<[Spot; 2]>,
}

enum What {
    /// Moves the board under the window.
    Board,
    Things,
    Grip(Grip),
    Select,
    /// A new shape or frame, with this id.
    Shape(Kind, String),
    Line(Kind, String),
    Pen(Pen, String),
    Eraser(Eraser),
}

/// The text of one thing, while the owner changes it.
struct Editor {
    typing: Typing,
    /// The board before this thing was there, and what added it. That is one thing to undo with its text.
    made: Option<(Drawing, Step)>,
    field: Entity<TextareaState>,
    _typed: Subscription,
}

impl BoardPane {
    pub fn new(steno: Steno, page: Entity<Page>, name: String, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(&page, |this, _, change: &Change, cx| {
            // What an agent did can be taken back like the owner's own.
            if let Change::Drawn(name, step) = change
                && *name == this.name
            {
                this.done.push((**step).clone());
                this.undone.clear();
            }
            if matches!(change, Change::Opened(_)) || matches!(change, Change::Paper(paper) if paper.name == this.name)
            {
                this.take_in(cx);
            }
        });
        // Its Engine would wait for the end of a text or a pull for ever.
        let gone = cx.on_release(|this, cx| this.finish_all(cx));
        let mut this = Self {
            steno,
            page,
            name,
            drawing: Drawing::default(),
            shown: Drawing::default(),
            on_the_way: VecDeque::new(),
            sent: 0,
            done: Vec::new(),
            undone: Vec::new(),
            looks: Looks::First,
            bounds: Bounds::default(),
            tool: Tool::default(),
            look: steno_board::Look::default(),
            selected: Vec::new(),
            pull: None,
            has_space: false,
            cursor: CursorStyle::Arrow,
            images: Images::default(),
            has_no_image: false,
            has_no_file: false,
            has_no_copy: false,
            has_no_paste: false,
            editor: None,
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
        self.name.trim_end_matches(".canvas").trim_end_matches(".excalidraw").to_owned().into()
    }

    fn wish(&self, wish: impl FnOnce(steno_store::CallId, String) -> Wish, cx: &mut App) {
        self.steno.send(Asked::Call(wish(self.page.read(cx).id, self.name.clone())), cx);
    }

    /// Takes the board as the Engine has it now.
    fn take_in(&mut self, cx: &mut Context<Self>) {
        let Some(paper) = self.paper(cx) else { return };
        let Sheet::Board(board) = &paper.sheet else { return };
        let (steps, mut drawing) = (paper.steps, board.board().drawing().clone());
        let missing = self.sent.saturating_sub(steps) as usize;
        self.on_the_way.drain(..self.on_the_way.len().saturating_sub(missing));
        self.on_the_way.iter().for_each(|step| step.apply(&mut drawing));
        self.drawing = drawing;
        self.pull.iter_mut().for_each(|pull| pull.is_behind = true);
        self.redraw(cx);
    }

    /// Puts what the hand is doing on the board as it is now.
    fn redraw(&mut self, cx: &mut Context<Self>) {
        self.shown = self.drawing.clone();
        match &self.pull {
            Some(pull) if pull.is_behind => Step::between(&pull.before, &pull.after).apply(&mut self.shown),
            Some(pull) => self.shown = pull.after.clone(),
            None => {}
        }
        self.selected.retain(|id| self.shown.thing(id).is_some());
        self.load_images(cx);
        cx.notify();
    }

    fn send(&mut self, step: Step, cx: &mut Context<Self>) {
        self.tell(step, cx);
        self.redraw(cx);
    }

    fn tell(&mut self, step: Step, cx: &mut App) {
        step.apply(&mut self.drawing);
        self.sent += 1;
        self.on_the_way.push_back(step.clone());
        self.wish(|call, name| Wish::EditBoard(call, name, step.into()), cx);
    }

    /// The window closes. The text is done, a stroke stays as far as it got, and what the hand holds goes back to where it was.
    pub fn finish_all(&mut self, cx: &mut App) {
        self.end_writing(cx);
        let Some(Pull { what, before, .. }) = self.pull.take() else { return };
        match what {
            What::Pen(pen, id) => {
                let step = self.lift(pen, &id, &before);
                self.tell(step, cx);
            }
            What::Things | What::Grip(_) => self.wish(|call, name| Wish::HoldBoard(call, name, Vec::new()), cx),
            _ => {}
        }
    }

    fn lift(&self, pen: Pen, id: &str, before: &Drawing) -> Step {
        let mut after = before.clone();
        pen.lift(&mut after, id);
        after.look(&[id.to_owned()], steno_board::Look { color: self.look.color, ..Default::default() });
        Step::between(before, &after)
    }

    /// Does this as one thing to undo.
    fn act(&mut self, step: Step, cx: &mut Context<Self>) {
        if !step.is_empty() {
            self.stay();
            self.done.push(step.clone());
            self.undone.clear();
            self.send(step, cx);
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Drawing), cx: &mut Context<Self>) {
        let mut after = self.drawing.clone();
        change(&mut after);
        self.act(Step::between(&self.drawing, &after), cx);
    }

    fn change_selected(&mut self, change: impl FnOnce(&mut Drawing, &[String]), cx: &mut Context<Self>) {
        let ids = self.selected.clone();
        if !ids.is_empty() {
            self.change(|drawing| change(drawing, &ids), cx);
        }
    }

    /// Changes how the selection looks, and what comes next.
    fn set_look(&mut self, look: steno_board::Look, cx: &mut Context<Self>) {
        self.look = steno_board::Look {
            color: look.color.or(self.look.color),
            fill: look.fill.or(self.look.fill),
            line: look.line.or(self.look.line),
            weight: look.weight.or(self.look.weight),
        };
        self.change_selected(|drawing, ids| drawing.look(ids, look), cx);
        cx.notify();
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

    fn take(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(cx);
        window.focus(&self.focus, cx);
        if tool == Tool::Image {
            return self.choose_images(cx);
        }
        self.tool = tool;
        if tool != Tool::Select && tool != Tool::Hand {
            self.selected.clear();
        }
        cx.notify();
    }

    /// Puts something new on the board, the way that the last one looked.
    fn made(&self, drawing: &mut Drawing, id: &str, kind: Kind) {
        let is_plain = matches!(kind, Kind::Group);
        let fills = kind.is_shape();
        let look = steno_board::Look { fill: self.look.fill.filter(|_| fills), ..self.look };
        if !is_plain {
            drawing.look(&[id.to_owned()], look);
        }
    }

    fn room(&self) -> Spot {
        [f32::from(self.bounds.size.width).into(), f32::from(self.bounds.size.height).into()]
    }

    /// The room above the tools.
    fn free_room(&self) -> Spot {
        const TOOLS: f64 = 50.;
        let [width, height] = self.room();
        [width, (height - TOOLS).max(1.)]
    }

    fn middle(&self) -> Spot {
        self.now().to_board(self.room().map(|side| side / 2.))
    }

    fn whole(&self) -> Option<Rect> {
        self.drawing.things().map(|thing| thing.bounds()).reduce(Rect::with)
    }

    fn now(&self) -> View {
        match self.looks {
            Looks::First => View::first(self.whole(), self.free_room()),
            Looks::All => View::all(self.whole(), self.free_room()),
            Looks::Here(view) => view,
        }
    }

    /// What shows now stays where it is, while the owner works on it.
    fn stay(&mut self) {
        self.looks = Looks::Here(self.now());
    }

    fn look_at_selection(&mut self) {
        if let Some(bounds) = self.shown.bounds(&self.selected) {
            self.looks = Looks::Here(self.now().showing(bounds, self.free_room()));
        }
    }

    fn zoom(&mut self, times: f64, cx: &mut Context<Self>) {
        self.looks = Looks::Here(self.now().zoomed(times, self.room().map(|side| side / 2.)));
        cx.notify();
    }

    fn on_screen(&self, at: Point<Pixels>) -> Spot {
        let at = at - self.bounds.origin;
        [f32::from(at.x).into(), f32::from(at.y).into()]
    }

    fn spot(&self, at: Point<Pixels>) -> Spot {
        self.now().to_board(self.on_screen(at))
    }

    fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let by = event.delta.pixel_delta(px(20.));
        let by: Spot = [f32::from(by.x).into(), f32::from(by.y).into()];
        let now = self.now();
        self.looks = Looks::Here(if event.modifiers.platform {
            now.zoomed((by[1] / 200.).exp(), self.on_screen(event.position))
        } else {
            now.moved(by)
        });
        cx.notify();
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(cx);
        window.focus(&self.focus, cx);
        // Otherwise the board takes the keyboard back from the text that this press opens.
        window.prevent_default();
        self.stay();
        let (at, scale) = (self.spot(event.position), self.now().scale);
        let is_twice = event.click_count == 2;
        let mut selected = self.selected.clone();
        let what = match self.tool {
            _ if self.has_space || event.button == MouseButton::Middle => What::Board,
            Tool::Hand => What::Board,
            Tool::Select => {
                if is_twice {
                    return self.write_at(at, window, cx);
                }
                match self.drawing.grip_at(at, GRIP / scale, &self.selected, TURN / scale) {
                    Some(grip) => What::Grip(grip),
                    None => {
                        let press = self.drawing.press(at, NEAR / scale, &self.selected, event.modifiers.shift);
                        selected = press.selected;
                        match press.drag {
                            Drag::Move => What::Things,
                            Drag::Select => What::Select,
                            Drag::Nothing => {
                                self.selected = selected;
                                return cx.notify();
                            }
                        }
                    }
                }
            }
            Tool::Text => return self.write_at(at, window, cx),
            Tool::Pen => What::Pen(Pen::new(self.look.weight.unwrap_or(Weight::Medium), at, None), new_id()),
            Tool::Eraser => What::Eraser(Eraser::new(&self.drawing, at, ERASER / scale)),
            Tool::Image => return,
            tool => match tool.kind().expect("the others draw nothing") {
                kind @ (Kind::Arrow | Kind::Line) => What::Line(kind, new_id()),
                kind => What::Shape(kind, new_id()),
            },
        };
        if matches!(what, What::Things | What::Grip(_)) {
            let held = selected.clone();
            self.wish(|call, name| Wish::HoldBoard(call, name, held), cx);
        }
        self.selected = selected.clone();
        self.pull = Some(Pull {
            what,
            before: self.drawing.clone(),
            selected,
            from: at,
            to: at,
            copies: new_id(),
            start: event.position,
            last: event.position,
            has_moved: false,
            keys: event.modifiers,
            after: self.drawing.clone(),
            is_behind: false,
            lines: Vec::new(),
        });
        self.redraw(cx);
    }

    /// The hand is at another place, or the owner holds other keys.
    fn drag(&mut self, at: Point<Pixels>, keys: Modifiers, cx: &mut Context<Self>) {
        let (to, now, room) = (self.spot(at), self.now(), self.room());
        let Some(mut pull) = self.pull.take() else { return };
        let far = at - pull.start;
        let far = f64::from(f32::from(far.x)).hypot(f64::from(f32::from(far.y)));
        let last = std::mem::replace(&mut pull.last, at);
        pull.has_moved |= far > TREMBLE;
        (pull.to, pull.keys) = (to, keys);
        if matches!(pull.what, What::Board) {
            let by = at - last;
            self.looks = Looks::Here(now.moved([f32::from(by.x).into(), f32::from(by.y).into()]));
        } else if pull.has_moved {
            self.follow(&mut pull, now.shows(room), SNAP / now.scale);
        }
        self.pull = Some(pull);
        self.redraw(cx);
    }

    /// What the pull does to the board as it was at the press.
    fn follow(&mut self, pull: &mut Pull, in_view: Rect, near: f64) {
        let near = if pull.keys.platform { 0. } else { near };
        let keys = Keys { keeps_shape: pull.keys.shift, from_middle: pull.keys.alt };
        let (before, from, to) = (&pull.before, pull.from, pull.to);
        let mut by = [to[0] - from[0], to[1] - from[1]];
        let mut after = before.clone();
        pull.lines.clear();
        match &mut pull.what {
            What::Board => {}
            What::Things => {
                if pull.keys.shift {
                    by[usize::from(by[0].abs() > by[1].abs())] = 0.;
                }
                let snap = before.snap_shift(&pull.selected, by, in_view, near);
                pull.lines = snap.lines;
                if pull.keys.alt {
                    self.selected = after.duplicate(&pull.selected, snap.by, &pull.copies);
                } else {
                    self.selected = pull.selected.clone();
                    after.shift(&pull.selected, snap.by);
                }
            }
            What::Grip(grip) => {
                let snap = before.snap_pull(&pull.selected, *grip, by, keys, in_view, near);
                pull.lines = snap.lines;
                after.pull(&pull.selected, *grip, [from, [from[0] + snap.by[0], from[1] + snap.by[1]]], keys);
            }
            What::Select => self.selected = before.select([from, to], &pull.selected, pull.keys.shift),
            What::Shape(kind, id) => {
                let snap = before.snap_point(to, in_view, near);
                pull.lines = snap.lines;
                after.draw(id, *kind, shape(from, snap.by, keys));
                self.made(&mut after, id, *kind);
            }
            What::Line(kind, id) => {
                let to = if keys.keeps_shape { eighths(from, to) } else { to };
                after.draw_line(id, *kind, [from, to]);
                self.made(&mut after, id, *kind);
            }
            What::Pen(pen, _) => pen.pull(to, None),
            What::Eraser(eraser) => eraser.pull(before, to),
        }
        pull.after = after;
    }

    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.take() else { return };
        let Pull { what, before, after, has_moved, from, keys, .. } = pull;
        let mut step = Step::between(&before, &after);
        let is_held = matches!(what, What::Things | What::Grip(_));
        let mut written = None;
        match what {
            // A click on one of several selects only that.
            What::Things if !has_moved && !keys.shift => {
                self.selected = self.drawing.press(from, NEAR / self.now().scale, &[], false).selected;
            }
            What::Shape(kind, id) => {
                if !has_moved {
                    let size = if kind == Kind::Group { [2. * WIDTH, 4. * HEIGHT] } else { [WIDTH, HEIGHT] };
                    let mut after = before.clone();
                    after.draw(&id, kind, Rect::new([0, 1].map(|way| from[way] - size[way] / 2.), size));
                    self.made(&mut after, &id, kind);
                    step = Step::between(&before, &after);
                    written = Some(id.clone());
                }
                (self.selected, self.tool) = (vec![id], Tool::Select);
            }
            What::Line(_, id) if has_moved => (self.selected, self.tool) = (vec![id], Tool::Select),
            What::Pen(pen, id) => step = self.lift(pen, &id, &before),
            What::Eraser(eraser) => {
                let mut after = before.clone();
                after.delete(eraser.touched());
                step = Step::between(&before, &after);
            }
            _ => {}
        }
        match written {
            // It goes with its text as one thing to undo.
            Some(id) => self.write_new(id, before, step, window, cx),
            None => self.act(step, cx),
        }
        if is_held {
            self.wish(|call, name| Wish::HoldBoard(call, name, Vec::new()), cx);
        }
        self.redraw(cx);
    }

    /// Writes in what is here, or a new text on the empty board.
    fn write_at(&mut self, at: Spot, window: &mut Window, cx: &mut Context<Self>) {
        let near = NEAR / self.now().scale;
        let is_text = |id: &str| self.drawing.thing(id).is_some_and(|thing| can_have_text(thing.kind()));
        let under = self.drawing.hit(at, near).or_else(|| self.drawing.shape_at(at));
        if let Some(id) = under.map(|thing| thing.id().to_owned()).filter(|id| is_text(id)) {
            self.selected = vec![id.clone()];
            self.tool = Tool::Select;
            return self.edit(&id, window, cx);
        }
        let (id, before) = (new_id(), self.drawing.clone());
        let mut after = before.clone();
        after.draw_text(&id, "", [at[0], at[1] - steno_board::FONT_SIZE / 2.]);
        self.made(&mut after, &id, Kind::Text);
        let step = Step::between(&before, &after);
        self.write_new(id, before, step, window, cx);
    }

    /// Puts something new on the board and writes in it. Nobody else touches it from the first moment.
    fn write_new(&mut self, id: String, before: Drawing, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(cx);
        let writes_in = id.clone();
        self.wish(|call, name| Wish::Begin(call, name, writes_in), cx);
        self.send(step.clone(), cx);
        (self.selected, self.tool) = (vec![id.clone()], Tool::Select);
        self.open_field(&id, Some((before, step)), window, cx);
    }

    fn edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(cx);
        // From here on, nobody changes the text under the field.
        self.wish(|call, name| Wish::Begin(call, name, id.to_owned()), cx);
        self.open_field(id, None, window, cx);
    }

    fn open_field(&mut self, id: &str, made: Option<(Drawing, Step)>, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.drawing.words(id).to_owned();
        let last = text.lines().last().unwrap_or_default().encode_utf16().count();
        let end = Position::new(text.lines().count().saturating_sub(1) as u32, last as u32);
        let field = cx.new(|cx| TextareaState::new(window, cx).default_value(text.clone()));
        field.update(cx, |field, cx| {
            field.focus(window, cx);
            field.set_cursor_position(end, window, cx);
        });
        let typed = cx.subscribe_in(&field, window, |this, field, event, window, cx| match event {
            InputEvent::Change => {
                let Some(editor) = &mut this.editor else { return };
                // Every letter is kept at once, so closing the window loses nothing.
                let step = editor.typing.types(&this.drawing, &field.read(cx).value());
                this.send(step, cx);
            }
            // Whoever looks something up in another app isn't done yet.
            InputEvent::Blur if window.is_window_active() => this.finish(cx),
            _ => {}
        });
        self.stay();
        self.editor = Some(Editor { typing: Typing::new(id), made, field, _typed: typed });
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            self.end_writing(cx);
            self.redraw(cx);
        }
    }

    /// The owner is done with the text, and all of it is one thing to undo.
    fn end_writing(&mut self, cx: &mut App) {
        let Some(Editor { typing, made, field, .. }) = self.editor.take() else { return };
        let id = typing.id.clone();
        let is_blank = field.read(cx).value().trim().is_empty();
        let all = typing.done();
        let is_text = self.drawing.thing(&id).is_some_and(|thing| thing.kind() == Kind::Text);
        let all = match made {
            // Nothing was written, so it is as if it was never there.
            Some(_) if is_blank && is_text => {
                let mut after = self.drawing.clone();
                after.delete(&[id]);
                self.tell(Step::between(&self.drawing, &after), cx);
                None
            }
            Some((before, made)) => {
                let mut after = before.clone();
                made.apply(&mut after);
                all.into_iter().for_each(|all| all.apply(&mut after));
                Some(Step::between(&before, &after))
            }
            None => all,
        };
        self.wish(Wish::End, cx);
        if let Some(all) = all.filter(|all| !all.is_empty()) {
            self.done.push(all);
            self.undone.clear();
        }
    }

    /// Enter: writes in what is selected, or puts what the tool draws in the middle.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A button in the bars gets it.
        if !self.focus.is_focused(window) {
            return cx.propagate();
        }
        if let Some(kind) = self.tool.kind().filter(|kind| can_have_text(*kind) && *kind != Kind::Arrow) {
            let (id, before) = (new_id(), self.drawing.clone());
            let middle = self.middle();
            let mut after = before.clone();
            match kind {
                Kind::Text => after.draw_text(&id, "", middle),
                _ => {
                    let corner = [middle[0] - WIDTH / 2., middle[1] - HEIGHT / 2.];
                    after.draw(&id, kind, Rect::new(corner, [WIDTH, HEIGHT]));
                }
            }
            self.made(&mut after, &id, kind);
            let step = Step::between(&before, &after);
            return self.write_new(id, before, step, window, cx);
        }
        if let [id] = &*self.selected
            && self.drawing.thing(id).is_some_and(|thing| can_have_text(thing.kind()))
        {
            self.edit(&id.clone(), window, cx);
        }
    }

    /// While the owner writes, the Edit menu is about the text. The field lets an action go when it has nothing to do for it.
    fn is_free(&self, cx: &mut Context<Self>) -> bool {
        if self.editor.is_some() {
            cx.propagate();
        }
        self.editor.is_none()
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            self.finish(cx);
            window.focus(&self.focus, cx);
        } else if self.pull.take().is_some() {
            self.wish(|call, name| Wish::HoldBoard(call, name, Vec::new()), cx);
            self.redraw(cx);
        } else {
            self.selected.clear();
            self.tool = Tool::Select;
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn nudge(&mut self, Nudge(across, down, is_far): &Nudge, cx: &mut Context<Self>) {
        let by = [*across, *down].map(|way| f64::from(way) * if *is_far { FAR } else { NUDGE });
        self.change_selected(|drawing, ids| drawing.shift(ids, by), cx);
        self.look_at_selection();
    }

    fn duplicate(&mut self, cx: &mut Context<Self>) {
        let (id, mut new) = (new_id(), Vec::new());
        self.change_selected(|drawing, ids| new = drawing.duplicate(ids, [10., 10.], &id), cx);
        if !new.is_empty() {
            self.selected = new;
        }
    }

    /// Goes through everything as somebody reads. After the last one, the keyboard goes on to what is beside the board.
    fn step(&mut self, is_back: bool, window: &mut Window, cx: &mut Context<Self>) {
        // From one button to the next.
        if !self.focus.is_focused(window) {
            return if is_back { window.focus_prev(cx) } else { window.focus_next(cx) };
        }
        let mut all: Vec<_> = self.drawing.things().filter(|thing| thing.holder().is_none()).collect();
        let place = |thing: &steno_board::Thing| [thing.bounds().y, thing.bounds().x];
        all.sort_by(|one, other| place(one).partial_cmp(&place(other)).expect("numbers"));
        let now = self.selected.last().and_then(|id| all.iter().position(|thing| thing.id() == id));
        let next = match (now, is_back) {
            (None, false) => Some(0),
            (None, true) => all.len().checked_sub(1),
            (Some(at), false) => Some(at + 1),
            (Some(at), true) => at.checked_sub(1),
        };
        match next.and_then(|at| all.get(at)).map(|thing| thing.id().to_owned()) {
            Some(id) => {
                self.selected = vec![id];
                self.look_at_selection();
                cx.notify();
            }
            None if is_back => window.focus_prev(cx),
            None => window.focus_next(cx),
        }
    }

    fn is_dark(&self, cx: &App) -> bool {
        use gpui_kit::component::theme::ActiveTheme;
        cx.theme().mode.is_dark()
    }

    fn controls(&self, cx: &mut Context<Self>) -> Option<Div> {
        let is_drawing = matches!(self.paper(cx)?.work, Work::Waits | Work::Runs);
        let export = Button::new("export").xsmall().text_size(px(BODY)).label("Export").dropdown_caret(true);
        let this = cx.entity();
        let export = export.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            Form::ALL.into_iter().fold(menu, |menu, (form, name, _)| {
                let this = this.clone();
                let export = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| this.export(form, cx));
                };
                menu.item(PopupMenuItem::new(name).on_click(export))
            })
        });
        let all = Button::new("show all").xsmall().text_size(px(BODY)).label("Show All");
        let all = all.on_click(cx.listener(|this, _, _, cx| {
            this.looks = Looks::All;
            cx.notify();
        }));
        let controls = div().flex().items_center().gap(px(6.)).pr(px(4.));
        Some(controls.when(is_drawing, |all| all.child(Look::of(cx).caption("Drawing…"))).child(export).child(all))
    }

    /// Asks where the board should go, and puts it there.
    fn export(&mut self, form: Form, cx: &mut Context<Self>) {
        let (.., end) = Form::ALL.into_iter().find(|(other, ..)| *other == form).expect("all are there");
        let home = std::env::home_dir().unwrap_or_default();
        let path = cx.prompt_for_new_path(&home, Some(&format!("{}.{end}", self.heading())));
        let (drawing, images, call) = (self.drawing.clone(), self.steno.images.clone(), self.page.read(cx).id);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = path.await else { return };
            let write = async move {
                form.write(&images.put_into(call, &drawing, None))
                    .is_some_and(|content| super::paper::put(&path, &content).is_ok())
            };
            let is_there = cx.background_spawn(write).await;
            let _ = this.update(cx, |this, cx| {
                this.has_no_file = !is_there;
                cx.notify();
            });
        })
        .detach();
    }

    /// The field in the place of a text, with its letters at the same places.
    fn field(&self, look: Look, cx: &App) -> Option<impl IntoElement + use<>> {
        /// The kit keeps this free on both sides, and then the text would jump.
        const KIT: f32 = 4.;
        let editor = self.editor.as_ref()?;
        let thing = self.shown.thing(&editor.typing.id)?;
        let label = self.shown.label(thing.id());
        let view = self.now();
        let (kind, rect) = (thing.kind(), thing.rect());
        let text = label.unwrap_or(thing);
        let size = Some(text.number_of("fontSize")).filter(|size| *size > 0.).unwrap_or(steno_board::FONT_SIZE);
        let size = if kind == Kind::Group { 14. } else { size };
        let line = size * Some(text.number_of("lineHeight")).filter(|line| *line > 0.).unwrap_or(1.15);
        let middle = rect.middle();
        let place = match (kind, label) {
            (Kind::Group, _) => Rect::new([rect.x, rect.y - 6. - size], [rect.size()[0].max(160.), line]),
            (Kind::Text, _) => rect.with(Rect::new([rect.x, rect.y], [rect.size()[0] + 2. * size, line])),
            (Kind::Arrow, Some(label)) => {
                let [width, height] = label.rect().size();
                let wide = width + 2. * size;
                Rect::new([label.rect().middle()[0] - wide / 2., label.rect().y], [wide, height])
            }
            (Kind::Arrow, None) => {
                let middle = thing.outline().points.get(thing.outline().points.len() / 2).copied().unwrap_or(middle);
                Rect::new([middle[0] - 60., middle[1] - line / 2.], [120., line])
            }
            (_, label) => {
                let height = label.map_or(line, |label| label.rect().size()[1]);
                Rect::new([rect.x + 5., middle[1] - height / 2.], [rect.size()[0] - 10., height])
            }
        };
        let is_middle = kind.is_shape() || kind == Kind::Arrow;
        let color = paint::color(text.text_of("strokeColor"), self.is_dark(cx), look.window);
        let ([left, top], scale) = (view.to_screen([place.x, place.y]).map(|at| px(at as f32)), view.scale);
        let [width, height] = place.size().map(|side| px((side * scale) as f32));
        let name = if kind == Kind::Group { "Name of the group" } else { "Text" };
        let field = Textarea::new(&editor.field).xsmall().appearance(false).size_full().p_0();
        let field = field.text_size(px((size * scale) as f32)).line_height(px((line * scale) as f32));
        let field = field.font_family(paint::family(text)).aria_label(name);
        let field = field.when(is_middle, |field| field.text_align(TextAlign::Center));
        let all = div().absolute().left(left - px(KIT)).top(top).w(width + px(2. * KIT)).h(height);
        let all = all.text_color(color.unwrap_or(look.label)).when(kind == Kind::Arrow, |all| all.bg(look.window));
        Some(all.occlude().child(field))
    }

    /// Paints the board and what the hand does on it.
    fn canvas(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = self.now();
        let (this, shown, known) = (cx.entity(), self.shown.clone(), self.bounds);
        let is_dark = self.is_dark(cx);
        let in_view = view.shows(self.room());
        let written = self.editor.as_ref().map(|editor| {
            let id = &editor.typing.id;
            self.shown.label(id).map_or(id.as_str(), |label| label.id()).to_owned()
        });
        let edited = self.editor.as_ref().map(|editor| editor.typing.id.clone());
        let mut images = self.images.clone();
        let selected = self.selected.clone();
        let (mut ink, mut faded, mut lines, mut band) = (None, Vec::new(), Vec::new(), None);
        if let Some(pull) = &self.pull {
            lines = pull.lines.clone();
            match &pull.what {
                What::Pen(pen, _) => {
                    let color = self.look.color.unwrap_or_default().shades()[0];
                    ink = Some((pen.ink(), paint::color(color, is_dark, look.window).unwrap_or(look.label)));
                }
                What::Eraser(eraser) => faded = eraser.touched().to_vec(),
                What::Select if pull.has_moved => band = Some([pull.from, pull.to]),
                _ => {}
            }
        }
        let is_moving = self.is_moving();
        let has_grips = self.editor.is_none() && self.tool == Tool::Select && !is_moving;
        let grips = if has_grips { self.shown.grips(&selected, TURN / view.scale) } else { Vec::new() };
        let on_size = this.clone();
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
        let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let paint = Paint { view, origin: bounds.origin, is_dark, ground: look.window };
                let is_faded = |id: &str| faded.iter().any(|other| other == id);
                paint.drawing(&shown, in_view, written.as_deref(), is_faded, &mut images, window);
                if let Some((ink, color)) = &ink {
                    paint.fill(&paint::ink(ink), *color, window);
                }
                let thin = Stroke { width: 1. / view.scale, dashes: None };
                let room = OUTSIDE / view.scale;
                let is_one = selected.len() == 1;
                // While many things move, the frame around them is enough.
                let own = selected.iter().filter(|id| (is_one || !is_moving) && edited.as_ref() != Some(id));
                for id in own {
                    let around = shown.thing(id).and_then(|thing| paint::around(thing, room));
                    let color = look.accent.opacity(if is_one { 1. } else { 0.4 });
                    around.into_iter().for_each(|around| paint.stroke(&around, thin, color, window));
                }
                if let Some(all) = shown.bounds(&selected).filter(|_| !is_one) {
                    paint.stroke(&paint::rounded(all.wider(room), 0.), thin, look.accent, window);
                }
                for [from, to] in &lines {
                    paint.stroke(&paint::straight(&[*from, *to]), thin, look.accent, window);
                }
                if let Some([from, to]) = band {
                    let rect = Rect::new(from, [0., 0.]).with(Rect::new(to, [0., 0.]));
                    let pieces = paint::rounded(rect, 0.);
                    paint.fill(&pieces, look.accent.opacity(0.08), window);
                    paint.stroke(&pieces, thin, look.accent, window);
                }
                let angle = if let [id] = &*selected { shown.thing(id).map_or(0., |thing| thing.angle()) } else { 0. };
                for (grip, at) in &grips {
                    // The middle of a side is free to pull, but a mark there would be in the way of the text.
                    let (side, round) = match grip {
                        Grip::Size(sides) if sides.contains(&0) => continue,
                        Grip::Size(_) => (8., 2.),
                        Grip::Between(_) => (6., 3.),
                        Grip::Turn | Grip::Point(_) => (9., 4.5),
                    };
                    // On the line around it, which is a little outside.
                    let [across, down] = match grip {
                        Grip::Size(sides) => sides.map(|side| f64::from(side) * OUTSIDE),
                        _ => [0., 0.],
                    };
                    let (sin, cos) = angle.sin_cos();
                    let out = [across * cos - down * sin, across * sin + down * cos];
                    let [x, y] = view.to_screen(*at);
                    let [x, y] = [x + out[0], y + out[1]].map(|at| px(at as f32));
                    let place = Bounds::centered_at(bounds.origin + point(x, y), size(px(side), px(side)));
                    window.paint_quad(quad(place, px(round), look.window, px(1.), look.accent, BorderStyle::default()));
                }
            });
            // What the mouse holds stays in the hand when it leaves the pane.
            let on_move = this.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble {
                    on_move.update(cx, |this, cx| match this.pull {
                        Some(_) => this.drag(event.position, event.modifiers, cx),
                        None => this.hover(event.position, cx),
                    });
                }
            });
            let on_up = this.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && on_up.read(cx).pull.is_some() {
                    on_up.update(cx, |this, cx| this.let_go(window, cx));
                }
            });
        };
        canvas(measure, paint).absolute().size_full()
    }

    /// Something changes under the hand, so its grips would only follow it around.
    fn is_moving(&self) -> bool {
        self.pull.as_ref().is_some_and(|pull| pull.has_moved && !matches!(pull.what, What::Board))
    }

    /// The pointer says what a press would do.
    fn hover(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let scale = self.now().scale;
        let grip = (self.tool == Tool::Select && !self.selected.is_empty())
            .then(|| self.drawing.grip_at(self.spot(at), GRIP / scale, &self.selected, TURN / scale))
            .flatten();
        let cursor = match (self.tool, grip) {
            _ if self.has_space => CursorStyle::OpenHand,
            (Tool::Hand, _) => CursorStyle::OpenHand,
            (Tool::Select, Some(Grip::Size([0, _]))) => CursorStyle::ResizeUpDown,
            (Tool::Select, Some(Grip::Size([_, 0]))) => CursorStyle::ResizeLeftRight,
            (Tool::Select, Some(Grip::Size([x, y]))) if x == y => CursorStyle::ResizeUpLeftDownRight,
            (Tool::Select, Some(Grip::Size(_))) => CursorStyle::ResizeUpRightDownLeft,
            (Tool::Select, Some(_)) => CursorStyle::PointingHand,
            (Tool::Select, None) => CursorStyle::Arrow,
            (Tool::Text, _) => CursorStyle::IBeam,
            _ => CursorStyle::Crosshair,
        };
        if self.cursor != cursor {
            self.cursor = cursor;
            cx.notify();
        }
    }
}

/// What a board can be exported as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Excalidraw,
    Svg,
    Png,
}

impl Form {
    const ALL: [(Self, &'static str, &'static str); 3] =
        [(Self::Excalidraw, "Excalidraw", "excalidraw"), (Self::Svg, "SVG", "svg"), (Self::Png, "PNG", "png")];

    fn write(self, drawing: &Drawing) -> Option<Vec<u8>> {
        match self {
            Self::Excalidraw => Some(drawing.file().into()),
            Self::Svg => Some(drawing.picture(&[]).into()),
            // As sharp as the screens that it is looked at on.
            Self::Png => picture::png(&drawing.picture(&[]), 2.),
        }
    }
}

/// Its own ids look like nobody else's.
fn new_id() -> String {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    format!("owner-{:x}", time.as_nanos())
}

fn can_have_text(kind: Kind) -> bool {
    kind.is_shape() || matches!(kind, Kind::Arrow | Kind::Text | Kind::Group)
}

/// The place of a new shape: with Shift as high as wide, and with Option around where it began.
fn shape(from: Spot, to: Spot, keys: Keys) -> Rect {
    let mut far = [to[0] - from[0], to[1] - from[1]];
    if keys.keeps_shape {
        let side = far[0].abs().max(far[1].abs());
        far = far.map(|far| side.copysign(far));
    }
    let start = if keys.from_middle { [from[0] - far[0], from[1] - far[1]] } else { from };
    Rect::new(start, [0., 0.]).with(Rect::new([from[0] + far[0], from[1] + far[1]], [0., 0.]))
}

/// The end of a line that only goes in steps of 15 degrees.
fn eighths(from: Spot, to: Spot) -> Spot {
    const STEP: f64 = std::f64::consts::PI / 12.;
    let [x, y] = [to[0] - from[0], to[1] - from[1]];
    let (angle, far) = ((y.atan2(x) / STEP).round() * STEP, x.hypot(y));
    [from[0] + angle.cos() * far, from[1] + angle.sin() * far]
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
        let is_writing = self.editor.is_some();
        let all = div()
            .id("board")
            .test_support()
            // Letters are tools, but not while the owner writes.
            .key_context(if is_writing { "BoardText" } else { "Board" })
            .role(Role::Region)
            .aria_label(self.heading())
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .cursor(self.cursor);
        macro_rules! on {
            ($all:expr, $($action:pat => $type:ty => |$this:ident, $window:ident, $cx:ident| $act:expr;)*) => {
                $all$(.on_action(cx.listener(|$this: &mut Self, $action: &$type, $window, $cx| $act)))*
            };
        }
        let all = on!(all,
            Take(tool) => Take => |this, window, cx| this.take(*tool, window, cx);
            nudge => Nudge => |this, _window, cx| this.nudge(nudge, cx);
            Order(layer) => Order => |this, _window, cx| {
                this.change_selected(|drawing, ids| drawing.layer(ids, *layer), cx);
            };
            _ => Undo => |this, _window, cx| if this.is_free(cx) { this.undo(cx) };
            _ => Redo => |this, _window, cx| if this.is_free(cx) { this.redo(cx) };
            _ => Edit => |this, window, cx| this.enter(window, cx);
            _ => Remove => |this, _window, cx| this.change_selected(Drawing::delete, cx);
            _ => Escape => |this, window, cx| this.escape(window, cx);
            _ => Copies => |this, _window, cx| this.duplicate(cx);
            _ => Bundle => |this, _window, cx| {
                let id = new_id();
                this.change_selected(|drawing, ids| drawing.bundle(ids, &id), cx);
            };
            _ => Unbundle => |this, _window, cx| this.change_selected(Drawing::unbundle, cx);
            _ => SelectAll => |this, _window, cx| if this.is_free(cx) {
                let all = this.drawing.things().filter(|thing| thing.holder().is_none() && !thing.is_locked());
                this.selected = all.map(|thing| thing.id().to_owned()).collect();
                cx.notify();
            };
            _ => ShowAll => |this, _window, cx| {
                this.looks = Looks::All;
                cx.notify();
            };
            _ => Larger => |this, _window, cx| this.zoom(1.25, cx);
            _ => Smaller => |this, _window, cx| this.zoom(0.8, cx);
            _ => RealSize => |this, _window, cx| this.zoom(1. / this.now().scale, cx);
            _ => Copy => |this, _window, cx| if this.is_free(cx) { this.copy(false, cx) };
            _ => Cut => |this, _window, cx| if this.is_free(cx) { this.copy(true, cx) };
            _ => Paste => |this, window, cx| if this.is_free(cx) { this.paste(window, cx) };
            _ => Next => |this, window, cx| this.step(false, window, cx);
            _ => Before => |this, window, cx| this.step(true, window, cx);
        );
        let all = all
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let is_here = this.focus.is_focused(window);
                if event.keystroke.key == "space" && is_here && !this.has_space {
                    (this.has_space, this.cursor) = (true, CursorStyle::OpenHand);
                    cx.notify();
                }
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                if event.keystroke.key == "space" && this.has_space {
                    (this.has_space, this.cursor) = (false, CursorStyle::Arrow);
                    cx.notify();
                }
            }))
            .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, cx| {
                if let Some(at) = this.pull.as_ref().map(|pull| pull.last) {
                    this.drag(at, event.modifiers, cx);
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let at = this.spot(window.mouse_position());
                this.add_files(paths.paths().to_vec(), at, cx);
            }))
            .on_scroll(cx.listener(|this, event, _, cx| this.scroll(event, cx)))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                let at = this.on_screen(event.position);
                this.looks = Looks::Here(this.now().zoomed(1. + f64::from(event.delta), at));
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event, window, cx| this.press(event, window, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(|this, event, window, cx| this.press(event, window, cx)));
        let all = all.child(self.canvas(look, cx));
        if self.bounds.size.width <= px(0.) {
            return all;
        }
        let failed = self.paper(cx).and_then(|paper| if let Work::Failed(why) = paper.work { Some(why) } else { None });
        let failed = failed.map(|why| {
            let again = push("again", "Try Again").on_click(cx.listener(|this, _, _, cx| {
                this.wish(Wish::DraftAgain, cx);
            }));
            let row = look.row("It couldn't be drawn", why.why(), [again.into_any_element()]);
            div().absolute().top_0().left_0().w_full().px(px(20.)).py(px(10.)).bg(look.window).child(row)
        });
        let trouble = [
            (self.has_no_image, "The image couldn't be read"),
            (self.has_no_file, "The board couldn't be exported"),
            (self.has_no_copy, "That is too much to copy"),
            (self.has_no_paste, "That can't be on a board"),
        ];
        let trouble = trouble.into_iter().filter(|(is_there, _)| *is_there).map(|(_, text)| {
            let close = push("close", "OK").on_click(cx.listener(|this, _, _, cx| {
                (this.has_no_image, this.has_no_file) = (false, false);
                (this.has_no_copy, this.has_no_paste) = (false, false);
                cx.notify();
            }));
            let row = look.row(text, "", [close.into_any_element()]);
            div().absolute().top_0().left_0().w_full().px(px(20.)).py(px(10.)).bg(look.window).child(row)
        });
        let trouble: Vec<_> = trouble.collect();
        let (field, bars) = (self.field(look, cx), self.bars(look, cx));
        let spoken = self.spoken(window, cx);
        all.children(spoken).children(field).child(bars).children(failed).children(trouble)
    }
}

pub fn bind_keys(cx: &mut App) {
    let here = Some("Board");
    for (tool, _, _, keys) in Tool::ALL {
        cx.bind_keys(keys.iter().map(|key| KeyBinding::new(key, Take(tool), here)));
    }
    let ways = [
        ("left", "shift-left", -1, 0),
        ("right", "shift-right", 1, 0),
        ("up", "shift-up", 0, -1),
        ("down", "shift-down", 0, 1),
    ];
    for (key, far, across, down) in ways {
        cx.bind_keys([
            KeyBinding::new(key, Nudge(across, down, false), here),
            KeyBinding::new(far, Nudge(across, down, true), here),
        ]);
    }
    cx.bind_keys([
        KeyBinding::new("cmd-z", Undo, here),
        KeyBinding::new("shift-cmd-z", Redo, here),
        KeyBinding::new("enter", Edit, here),
        KeyBinding::new("backspace", Remove, here),
        KeyBinding::new("delete", Remove, here),
        KeyBinding::new("escape", Escape, here),
        KeyBinding::new("escape", Escape, Some("BoardText")),
        KeyBinding::new("cmd-enter", Escape, Some("BoardText")),
        KeyBinding::new("cmd-c", Copy, here),
        KeyBinding::new("cmd-x", Cut, here),
        KeyBinding::new("cmd-v", Paste, here),
        KeyBinding::new("cmd-a", SelectAll, here),
        KeyBinding::new("cmd-d", Copies, here),
        KeyBinding::new("cmd-g", Bundle, here),
        KeyBinding::new("shift-cmd-g", Unbundle, here),
        KeyBinding::new("cmd-]", Order(Layer::Forward), here),
        KeyBinding::new("cmd-[", Order(Layer::Backward), here),
        KeyBinding::new("shift-cmd-]", Order(Layer::Front), here),
        KeyBinding::new("shift-cmd-[", Order(Layer::Back), here),
        KeyBinding::new("shift-1", ShowAll, here),
        KeyBinding::new("cmd-0", RealSize, here),
        KeyBinding::new("cmd-=", Larger, here),
        KeyBinding::new("cmd--", Smaller, here),
        KeyBinding::new("tab", Next, here),
        KeyBinding::new("shift-tab", Before, here),
    ]);
}
