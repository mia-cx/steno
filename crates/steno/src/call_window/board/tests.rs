//! Uses a board with the mouse and the keyboard, while a model and an agent change it too.
use super::*;
use crate::{
    Running, demo, look,
    made_up::{Hands, Keys},
    state::Shown,
};
use core::prelude::v1::test;
use gpui_kit::component::input as menu;
use gpui_kit::test::TestWindowExt;
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::SystemTime};
use steno_board::{Agent, Board, BoxChange, Color, Thing};
use steno_notes::Sketch;
use steno_store::Store;

/// A window with only the board, and an Engine that gets to what the owner did when the test says so.
struct Table {
    hands: Hands,
    pane: Entity<BoardPane>,
    page: Entity<Page>,
    engine: Rc<RefCell<Engine>>,
}

#[derive(Default)]
struct Engine {
    board: Board,
    steps: u64,
    waiting: VecDeque<Wish>,
}

impl Engine {
    /// Does the first thing that waits.
    fn go_on(&mut self) -> bool {
        match self.waiting.pop_front() {
            Some(Wish::EditBoard(_, _, step)) => {
                self.board.edit(&step);
                self.steps += 1;
            }
            Some(Wish::HoldBoard(_, _, ids)) => self.board.hold(&ids),
            Some(Wish::Begin(_, _, id)) => self.board.begin(&id),
            Some(Wish::End(..)) => self.board.end(),
            Some(other) => panic!("{other:?}"),
            None => return false,
        }
        true
    }
}

const PUMP: &str = "Pump";
const TAP: &str = "Tap";

/// Two boxes with an arrow, and a third one in a group.
fn garden() -> Drawing {
    let mut drawing = Drawing::default();
    for (id, text, [x, y]) in [("tap", TAP, [0., 0.]), ("pump", PUMP, [0., 200.]), ("herbs", "Herbs", [400., 230.])] {
        drawing.draw(id, Kind::Box, Rect::new([x, y], [200., 60.]));
        drawing.write(id, text);
    }
    drawing.connect("pipe", ["tap", "pump"]);
    drawing.write("pipe", "when dry");
    drawing.draw("garden", Kind::Group, Rect::new([370., 180.], [260., 150.]));
    drawing.shift(&["herbs".into()], [0., 0.]);
    drawing.write("garden", "Garden");
    drawing
}

fn table(drawing: Drawing, cx: &mut TestAppContext) -> Table {
    cx.update(|cx| {
        gpui_kit::init(cx);
        look::apply(cx);
        crate::call_window::bind_keys(cx);
    });
    let engine = Rc::new(RefCell::new(Engine { board: Board::new(drawing), ..Engine::default() }));
    let (state, shown) = (cx.new(|_| demo::state()), cx.new(|_| Shown::default()));
    let waits = engine.clone();
    let steno = Steno::new(state, shown, move |action, _: &mut App| match action {
        Asked::Call(wish) => waits.borrow_mut().waiting.push_back(wish),
        other => panic!("{other:?}"),
    });
    cx.update(|cx| cx.set_global(Running { steno: steno.clone(), window: None, calls: HashMap::new() }));
    let page = cx.new(|_| demo::calls::page_with_board());
    let name = cx.read(|cx| page.read(cx).papers[0].name.clone());
    let table_page = page.clone();
    let mut pane = None;
    let window = cx.add_window(|_, cx| {
        let board = cx.new(|cx| BoardPane::new(steno, table_page, name, cx));
        pane = Some(board.clone());
        Around(board)
    });
    let this = Table { hands: Hands(window.into()), pane: pane.expect("just made"), page, engine };
    this.tell(cx);
    this.hands.step(cx, |window, cx| {
        let focus = this.pane.read(cx).focus.clone();
        window.focus(&focus, cx);
    });
    // One point on the screen is one on the board, and 100 to the right and down.
    this.pane.update(cx, |pane, _| pane.looks = Looks::Here(View { corner: [-100., -100.], scale: 1. }));
    this.hands.step(cx, |_, _| {});
    this
}

struct Around(Entity<BoardPane>);

impl Render for Around {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

impl Table {
    /// The window hears how the board is in the Engine.
    fn tell(&self, cx: &mut TestAppContext) {
        let engine = self.engine.borrow();
        let (board, steps) = (engine.board.clone(), engine.steps);
        drop(engine);
        self.page.update(cx, |page, cx| {
            let sheet = Sheet::Board(Box::new(Sketch::on("the garden", board)));
            let change = Change::Paper(Box::new(Paper { sheet, steps, ..page.papers[0].clone() }));
            page.apply(change.clone());
            cx.emit(change);
        });
        cx.run_until_parked();
    }

    /// The Engine does everything that waits, and both have the same board after that.
    fn settle(&self, cx: &mut TestAppContext) {
        while self.engine.borrow_mut().go_on() {
            self.tell(cx);
        }
        let engine = self.engine.borrow().board.drawing().clone();
        self.pane.read_with(cx, |pane, _| {
            assert!(pane.drawing.is_like(&engine), "{}\n{}", pane.drawing.file(), engine.file());
            assert!(pane.on_the_way.is_empty());
        });
    }

    fn see<T>(&self, cx: &TestAppContext, look: impl FnOnce(&BoardPane) -> T) -> T {
        self.pane.read_with(cx, |pane, _| look(pane))
    }

    fn rect(&self, id: &str, cx: &TestAppContext) -> Rect {
        self.see(cx, |pane| pane.shown.thing(id).unwrap_or_else(|| panic!("no {id}")).rect())
    }

    fn count(&self, cx: &TestAppContext) -> usize {
        self.see(cx, |pane| pane.shown.things().count())
    }

    fn selected(&self, cx: &TestAppContext) -> Vec<String> {
        self.see(cx, |pane| pane.selected.clone())
    }

    /// Where a place on the board is in the window.
    fn at(&self, spot: Spot, cx: &TestAppContext) -> Point<Pixels> {
        self.see(cx, |pane| {
            let [x, y] = pane.now().to_screen(spot);
            pane.bounds.origin + point(px(x as f32), px(y as f32))
        })
    }

    fn press(&self, spot: Spot, modifiers: Modifiers, click_count: usize, cx: &mut TestAppContext) {
        let position = self.at(spot, cx);
        let down = MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count, first_mouse: false };
        self.hands.step(cx, |window, cx| window.dispatch_event(PlatformInput::MouseDown(down), cx));
    }

    fn pull(&self, spot: Spot, modifiers: Modifiers, cx: &mut TestAppContext) {
        let (position, pressed_button) = (self.at(spot, cx), Some(MouseButton::Left));
        let event = MouseMoveEvent { position, pressed_button, modifiers };
        self.hands.step(cx, |window, cx| window.dispatch_event(PlatformInput::MouseMove(event), cx));
    }

    fn let_go(&self, spot: Spot, cx: &mut TestAppContext) {
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: self.at(spot, cx),
            modifiers: Modifiers::none(),
            click_count: 1,
        };
        self.hands.step(cx, |window, cx| window.dispatch_event(PlatformInput::MouseUp(up), cx));
    }

    /// Presses, moves in a few steps and lets go.
    fn drag_with(&self, [from, to]: [Spot; 2], modifiers: Modifiers, cx: &mut TestAppContext) {
        self.press(from, modifiers, 1, cx);
        for part in [0.3, 0.7, 1.] {
            self.pull([0, 1].map(|way| from[way] + (to[way] - from[way]) * part), modifiers, cx);
        }
        self.let_go(to, cx);
    }

    fn drag(&self, from: Spot, to: Spot, cx: &mut TestAppContext) {
        self.drag_with([from, to], Modifiers::none(), cx);
    }

    fn click(&self, spot: Spot, cx: &mut TestAppContext) {
        self.drag(spot, spot, cx);
    }

    fn keys(&self, keys: &[&str], cx: &mut TestAppContext) {
        keys.iter().for_each(|key| self.hands.press(key, cx));
    }

    fn write(&self, text: &str, cx: &mut TestAppContext) {
        self.hands.step(cx, |window, cx| window.input(text, cx));
    }
}

fn is_near(one: Spot, other: Spot) -> bool {
    (0..2).all(|way| (one[way] - other[way]).abs() < 1.)
}

/// No line of another thing is near enough to snap to.
fn plain() -> Modifiers {
    Modifiers { platform: true, ..Modifiers::none() }
}

#[gpui_kit::test]
fn every_tool_draws_and_the_next_thing_gets_the_last_look(cx: &mut TestAppContext) {
    let table = table(Drawing::default(), cx);
    let kinds = [
        ("r", Kind::Box),
        ("2", Kind::Box),
        ("d", Kind::Diamond),
        ("3", Kind::Diamond),
        ("o", Kind::Ellipse),
        ("4", Kind::Ellipse),
        ("a", Kind::Arrow),
        ("5", Kind::Arrow),
        ("l", Kind::Line),
        ("6", Kind::Line),
        ("p", Kind::Stroke),
        ("7", Kind::Stroke),
        ("f", Kind::Group),
    ];
    for (row, (key, kind)) in kinds.into_iter().enumerate() {
        let y = row as f64 * 40.;
        table.keys(&[key], cx);
        table.drag_with([[0., y], [60., y + 20.]], plain(), cx);
        let (last, rect, tool) = table.see(cx, |pane| {
            let last = pane.shown.things().next_back().unwrap();
            (last.kind(), last.bounds(), pane.tool)
        });
        assert_eq!(last, kind, "{key}");
        assert!(is_near([rect.x, rect.y], [0., y]) && is_near([rect.right, rect.bottom], [60., y + 20.]), "{rect:?}");
        assert_eq!(tool, if kind == Kind::Stroke { Tool::Pen } else { Tool::Select }, "a pen stays in the hand");
    }
    assert_eq!(table.count(cx), kinds.len());
    table.settle(cx);

    // What was chosen for one thing is there for the next.
    table.keys(&["v"], cx);
    table.click([0., 10.], cx);
    table.pane.update(cx, |pane, cx| {
        let color = Some(Color::Red);
        pane.set_look(steno_board::Look { color, ..Default::default() }, cx);
    });
    table.keys(&["o"], cx);
    table.drag_with([[200., 0.], [260., 50.]], plain(), cx);
    let color = table.see(cx, |pane| Color::of(pane.shown.things().next_back().unwrap()));
    assert_eq!(color, Some(Color::Red));
    table.keys(&["cmd-z", "cmd-z"], cx);
    assert!(table.see(cx, |pane| pane.shown.things().all(|thing| Color::of(thing) != Some(Color::Red))));
    table.settle(cx);
}

#[gpui_kit::test]
fn shift_keeps_the_shape_and_option_begins_in_the_middle(cx: &mut TestAppContext) {
    let table = table(Drawing::default(), cx);
    let last = |cx: &TestAppContext| table.see(cx, |pane| pane.shown.things().next_back().unwrap().bounds());
    let shift = Modifiers { shift: true, ..plain() };
    let option = Modifiers { alt: true, ..plain() };
    table.keys(&["r"], cx);
    table.drag_with([[0., 0.], [100., 40.]], shift, cx);
    assert!(is_near(last(cx).size(), [100., 100.]), "{:?}", last(cx));
    table.keys(&["r"], cx);
    table.drag_with([[300., 100.], [350., 120.]], option, cx);
    assert!(is_near([last(cx).x, last(cx).y], [250., 80.]) && is_near(last(cx).size(), [100., 40.]), "{:?}", last(cx));
    table.keys(&["l"], cx);
    table.drag_with([[0., 300.], [200., 310.]], shift, cx);
    assert!(last(cx).size()[1] < 0.5, "a line is straight");
    // A thing only goes one way with Shift, and its copy goes with Option.
    table.click([0., 25.], cx);
    let first = table.selected(cx)[0].clone();
    table.press([0., 25.], plain(), 1, cx);
    table.pull([90., 45.], shift, cx);
    table.let_go([90., 45.], cx);
    assert!(is_near([table.rect(&first, cx).x, table.rect(&first, cx).y], [90., 0.]));
    let count = table.count(cx);
    table.drag_with([[90., 25.], [90., 225.]], option, cx);
    assert_eq!(table.count(cx), count + 1);
    assert_ne!(table.selected(cx), std::slice::from_ref(&first));
    assert!(is_near([table.rect(&first, cx).x, table.rect(&first, cx).y], [90., 0.]), "the first one stays");
    // The key counts at once, also when the hand is still.
    table.press([90., 25.], plain(), 1, cx);
    table.pull([150., 65.], plain(), cx);
    table.hands.step(cx, |window, cx| {
        let event = ModifiersChangedEvent { modifiers: shift, capslock: Capslock::default() };
        window.dispatch_event(PlatformInput::ModifiersChanged(event), cx);
    });
    assert!(is_near([table.rect(&first, cx).x, table.rect(&first, cx).y], [150., 0.]));
    table.let_go([150., 65.], cx);
    table.settle(cx);
}

#[gpui_kit::test]
fn things_are_selected_moved_resized_turned_and_erased(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    // The middle of a box with a text is a part of it.
    table.click([20., 30.], cx);
    assert_eq!(table.selected(cx), ["tap"]);
    table.drag_with([[20., 30.], [60., 50.]], plain(), cx);
    let tap = table.rect("tap", cx);
    assert!(is_near([tap.x, tap.y], [40., 20.]));
    // A corner, and then the side of it.
    table.drag_with([[tap.right, tap.bottom], [tap.right + 50., tap.bottom + 30.]], plain(), cx);
    let larger = table.rect("tap", cx);
    assert!(is_near(larger.size(), [250., 90.]), "{larger:?}");
    table.drag_with([[larger.right, larger.middle()[1]], [larger.right - 50., larger.middle()[1] + 20.]], plain(), cx);
    assert!(is_near(table.rect("tap", cx).size(), [200., 90.]));
    let top = table.rect("tap", cx);
    table.drag_with([[top.middle()[0], top.y - TURN], [top.right + 200., top.middle()[1]]], plain(), cx);
    let angle = table.see(cx, |pane| pane.shown.thing("tap").unwrap().angle());
    assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 0.02, "{angle}");
    ["cmd-z"; 4].iter().for_each(|key| table.keys(&[key], cx));
    assert!(table.see(cx, |pane| pane.drawing.is_like(&garden())));

    // A box around things selects them, and a click on one of them only that.
    table.drag([-50., -50.], [260., 300.], cx);
    let mut all = table.selected(cx);
    all.sort();
    assert_eq!(all, ["pipe", "pump", "tap"]);
    table.click([20., 30.], cx);
    assert_eq!(table.selected(cx), ["tap"]);
    table.drag_with([[20., 230.], [20., 230.]], Modifiers { shift: true, ..Modifiers::none() }, cx);
    assert_eq!(table.selected(cx).len(), 2);
    table.click([300., 100.], cx);
    assert_eq!(table.selected(cx).len(), 0, "the empty board");

    // The eraser takes all that it touches as one thing.
    let count = table.count(cx);
    table.keys(&["e"], cx);
    table.drag([-20., 30.], [20., 240.], cx);
    assert!(table.count(cx) < count - 3);
    table.keys(&["cmd-z"], cx);
    assert_eq!(table.count(cx), count);
    table.settle(cx);
}

#[gpui_kit::test]
fn an_arrow_goes_from_one_thing_to_another_and_stays_there(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    table.keys(&["a"], cx);
    table.drag_with([[190., 230.], [410., 250.]], plain(), cx);
    let arrow = table.selected(cx)[0].clone();
    let ends = |cx: &TestAppContext| {
        table.see(cx, |pane| pane.shown.thing(&arrow).unwrap().ends().map(|end| end.map(str::to_owned)))
    };
    assert_eq!(ends(cx), [Some("pump".into()), Some("herbs".into())]);
    let start = |cx: &TestAppContext| table.see(cx, |pane| pane.shown.thing(&arrow).unwrap().points()[0]);
    let before = start(cx);
    table.keys(&["escape"], cx);
    table.click([20., 230.], cx);
    table.keys(&["shift-down", "shift-down"], cx);
    assert!(start(cx)[1] > before[1] + 10., "it goes along");
    table.settle(cx);
}

#[gpui_kit::test]
fn the_owner_writes_wherever_a_text_can_be(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    let words = |id: &str, cx: &TestAppContext| table.see(cx, |pane| pane.shown.words(id).to_owned());
    // A double click on a box, an arrow and the name of a group.
    for (id, spot) in [("tap", [100., 30.]), ("pipe", [100., 130.]), ("garden", [370., 250.])] {
        table.press(spot, Modifiers::none(), 2, cx);
        table.let_go(spot, cx);
        table.keys(&["cmd-a"], cx);
        table.write("v", cx);
        table.write("ery new", cx);
        table.keys(&["escape"], cx);
        assert_eq!(words(id, cx), "very new", "{id}: letters are no tools while they write");
        table.keys(&["cmd-z"], cx);
        assert_ne!(words(id, cx), "very new", "all letters are one thing to undo");
    }
    // On the empty board, and nothing is left of one without a text.
    let count = table.count(cx);
    for (text, more) in [("", 0), ("  ", 0), ("Rake", 1)] {
        table.keys(&["t"], cx);
        table.press([300., 60.], Modifiers::none(), 1, cx);
        table.let_go([300., 60.], cx);
        table.write(text, cx);
        table.keys(&["escape"], cx);
        assert_eq!(table.count(cx), count + more, "{text:?}");
    }
    table.keys(&["cmd-z"], cx);
    assert_eq!(table.count(cx), count);
    // A click with a tool makes one of a good size, and the owner writes in it.
    table.keys(&["r"], cx);
    table.click([300., 400.], cx);
    table.write("Shed", cx);
    table.keys(&["escape"], cx);
    assert!(table.see(cx, |pane| pane.shown.find("Shed").is_some()));
    table.keys(&["cmd-z"], cx);
    assert_eq!(table.count(cx), count, "the box and its text are one thing");
    // By the keyboard alone, a text begins in the middle.
    table.keys(&["t", "enter"], cx);
    table.write("Hose", cx);
    table.keys(&["escape"], cx);
    assert!(table.see(cx, |pane| pane.shown.find("Hose").is_some_and(|thing| thing.kind() == Kind::Text)));
    table.settle(cx);
}

#[gpui_kit::test]
fn the_keyboard_alone_can_do_everything(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    // As somebody reads, and no text or arrow is left out.
    let mut order = Vec::new();
    for _ in 0..5 {
        table.keys(&["tab"], cx);
        order.extend(table.selected(cx));
    }
    assert_eq!(order, ["tap", "pipe", "garden", "pump", "herbs"]);
    table.keys(&["shift-tab", "shift-tab", "shift-tab", "shift-tab"], cx);
    assert_eq!(table.selected(cx), ["tap"]);
    table.keys(&["right", "shift-right", "down", "shift-down", "left", "up"], cx);
    let rect = table.rect("tap", cx);
    assert!(is_near([rect.x, rect.y], [10., 10.]), "{rect:?}");
    ["cmd-z"; 6].iter().for_each(|key| table.keys(&[key], cx));
    assert!(table.see(cx, |pane| pane.drawing.is_like(&garden())));
    table.keys(&["shift-cmd-z"], cx);
    assert!(is_near([table.rect("tap", cx).x, 0.], [1., 0.]));
    table.keys(&["cmd-z", "enter", "cmd-a"], cx);
    table.write("Snow", cx);
    table.keys(&["escape", "cmd-d"], cx);
    assert_eq!(table.see(cx, |pane| pane.shown.things().filter(|it| pane.shown.words(it.id()) == "Snow").count()), 4);
    table.keys(&["cmd-z", "cmd-a", "cmd-g"], cx);
    table.keys(&["escape"], cx);
    table.click([20., 30.], cx);
    assert!(table.selected(cx).len() > 1, "they go together now");
    table.keys(&["shift-cmd-g"], cx);
    table.keys(&["escape"], cx);
    table.click([20., 30.], cx);
    assert_eq!(table.selected(cx), ["tap"]);
    let count = table.count(cx);
    table.keys(&["backspace"], cx);
    assert_eq!(table.count(cx), count - 4, "with its text, its arrow and what is on that");
    // Something new without the mouse.
    table.keys(&["d", "enter"], cx);
    table.write("Rain?", cx);
    table.keys(&["escape"], cx);
    assert_eq!(table.see(cx, |pane| pane.shown.find("Rain?").map(Thing::kind)), Some(Kind::Diamond));
    table.settle(cx);
}

#[gpui_kit::test]
fn the_board_moves_and_zooms_under_the_hand(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    let view = |cx: &TestAppContext| table.see(cx, BoardPane::now);
    let before = view(cx);
    table.hands.step(cx, |window, cx| window.scroll("board", ScrollDelta::Pixels(point(px(-40.), px(-60.))), cx));
    assert!(is_near(view(cx).corner, [before.corner[0] + 40., before.corner[1] + 60.]));
    let space = |window: &mut Window, cx: &mut App, is_down: bool| {
        let keystroke = Keystroke::parse("space").unwrap();
        let event = match is_down {
            true => PlatformInput::KeyDown(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }),
            false => PlatformInput::KeyUp(KeyUpEvent { keystroke }),
        };
        window.dispatch_event(event, cx);
    };
    // Space pulls the board, also from the middle of a thing.
    table.hands.step(cx, |window, cx| space(window, cx, true));
    let (start, there) = (view(cx), table.at([100., 30.], cx));
    table.press([100., 30.], Modifiers::none(), 1, cx);
    let to = there + point(px(50.), px(20.));
    let event = MouseMoveEvent { position: to, pressed_button: Some(MouseButton::Left), modifiers: Modifiers::none() };
    table.hands.step(cx, |window, cx| window.dispatch_event(PlatformInput::MouseMove(event), cx));
    table.let_go([100., 30.], cx);
    table.hands.step(cx, |window, cx| space(window, cx, false));
    assert!(is_near(view(cx).corner, [start.corner[0] - 50., start.corner[1] - 20.]));
    assert!(table.see(cx, |pane| pane.drawing.is_like(&garden())), "nothing on it moved");
    table.keys(&["cmd-="], cx);
    assert!((view(cx).scale - 1.25).abs() < 0.001);
    table.keys(&["cmd-0"], cx);
    assert!((view(cx).scale - 1.).abs() < 0.001);
    table.keys(&["shift-1"], cx);
    let seen = view(cx).shows(table.see(cx, BoardPane::room));
    assert!(table.see(cx, |pane| pane.shown.things().all(|thing| seen.contains(thing.bounds()))));
}

/// The owner, a model that draws by itself and an agent that somebody asked all work on one board, and the Engine is behind.
/// What the owner holds never moves by itself, and in the end the window and the Engine have the same board.
#[gpui_kit::test]
fn nothing_jumps_under_the_hand_whatever_others_do(cx: &mut TestAppContext) {
    let mut seed = 7_u64;
    let mut random = move |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let table = table(garden(), cx);
    let mut held: Option<(String, Spot, Spot)> = None;
    let mut moved = 0;
    for round in 0..600_u64 {
        let spot = [random(700) as f64 - 50., random(450) as f64 - 50.];
        let before = held.as_ref().map(|(id, ..)| (id.clone(), table.rect(id, cx)));
        let is_other = match random(10) {
            0..=2 => {
                match held.take() {
                    None => {
                        let all = table.see(cx, |pane| {
                            let boxes = pane.shown.things().filter(|thing| thing.kind() == Kind::Box);
                            boxes.map(|thing| (thing.id().to_owned(), thing.bounds())).collect::<Vec<_>>()
                        });
                        if let Some((_, rect)) = (!all.is_empty()).then(|| &all[random(all.len() as u64) as usize]) {
                            let from = [rect.x + 4., rect.y + 1.];
                            table.keys(&["escape"], cx);
                            table.press(from, plain(), 1, cx);
                            if let [id] = &*table.selected(cx)
                                && table.see(cx, |pane| {
                                    pane.pull.as_ref().is_some_and(|it| matches!(it.what, What::Things))
                                })
                            {
                                held = Some((id.clone(), from, from));
                            } else {
                                table.let_go(from, cx);
                            }
                        }
                    }
                    Some((_, _, at)) => table.let_go(at, cx),
                }
                false
            }
            3 | 4 => {
                if let Some((_, _, at)) = &mut held {
                    *at = spot;
                    table.pull(spot, plain(), cx);
                } else {
                    let key = ["cmd-z", "shift-cmd-z", "backspace", "cmd-d", "shift-right"][random(5) as usize];
                    table.keys(&[key], cx);
                }
                false
            }
            // The Engine gets to one thing that the owner did.
            5 | 6 => {
                table.engine.borrow_mut().go_on();
                table.tell(cx);
                true
            }
            who => {
                let id = |at: u64| ["tap", "pump", "herbs"][at as usize].to_owned();
                let one = BoxChange {
                    id: if random(2) == 0 { id(random(3)) } else { format!("new{round}") },
                    text: Some(format!("Text {round}")),
                    x: (random(2) == 0).then_some(spot[0]),
                    y: Some(spot[1]),
                    ..BoxChange::default()
                };
                let remove = if random(4) == 0 { vec![id(random(3))] } else { Vec::new() };
                let change = steno_board::Change { boxes: vec![one], remove, ..Default::default() };
                let agent = if who == 7 { Agent::Asked } else { Agent::ByItself };
                table.engine.borrow_mut().board.change(agent, change);
                table.tell(cx);
                true
            }
        };
        if let Some((id, rect)) = before.filter(|_| is_other) {
            let is_there = table.see(cx, |pane| pane.shown.thing(&id).is_some());
            assert!(is_there, "round {round}: {id} went away in the hand");
            assert!(is_near([rect.x, rect.y], [table.rect(&id, cx).x, table.rect(&id, cx).y]), "round {round}: {id}");
            // And whatever the others did shows at once.
            let ids = |drawing: &Drawing| drawing.things().map(|thing| thing.id().to_owned()).collect::<Vec<_>>();
            assert!(table.see(cx, |pane| ids(&pane.shown) == ids(&pane.drawing)), "round {round}");
            moved += 1;
        }
    }
    assert!(moved > 50, "the others did something while the owner held something: {moved}");
    if let Some((_, _, at)) = held {
        table.let_go(at, cx);
    }
    table.settle(cx);
    // All that the owner did can be taken back, and both still have the same board.
    for _ in 0..200 {
        table.keys(&["cmd-z"], cx);
    }
    table.settle(cx);
}

/// A small image, in a file of this name.
fn image_file(folder: &tempfile::TempDir, name: &str) -> std::path::PathBuf {
    let svg =
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><rect width=\"9\" height=\"9\"/></svg>";
    let path = folder.path().join(name);
    std::fs::write(&path, picture::png(svg, 1.).unwrap()).unwrap();
    path
}

#[gpui_kit::test]
fn images_come_by_drop_and_paste(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let table = table(Drawing::default(), cx);
    let images = |cx: &TestAppContext| {
        table.see(cx, |pane| {
            let images = pane.drawing.things().filter(|thing| thing.kind() == Kind::Picture);
            images.map(|thing| (pane.drawing.words(thing.id()).to_owned(), thing.rect().middle())).collect::<Vec<_>>()
        })
    };
    let paths = vec![image_file(&folder, "a pond.png"), image_file(&folder, "a tap.png")];
    let position = table.at([100., 100.], cx);
    for event in [
        FileDropEvent::Entered { position, paths: ExternalPaths(paths.into()) },
        FileDropEvent::Pending { position },
        FileDropEvent::Submit { position },
    ] {
        table.hands.step(cx, |window, cx| window.dispatch_event(PlatformInput::FileDrop(event), cx));
    }
    cx.executor().allow_parking();
    table.hands.step(cx, |_, _| {});
    let there = images(cx);
    assert_eq!(there.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["a pond", "a tap"]);
    assert!(is_near(there[0].1, [100., 100.]) && !is_near(there[1].1, [100., 100.]), "{there:?}");
    assert_eq!(table.selected(cx).len(), 2);
    table.keys(&["cmd-z"], cx);
    assert_eq!(images(cx), [], "all of them are one thing to undo");

    // From the clipboard, which is one of its own in a test. A text becomes a text.
    let bytes = std::fs::read(image_file(&folder, "b.png")).unwrap();
    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, bytes)));
    table.keys(&["cmd-v"], cx);
    assert_eq!(images(cx).len(), 1);
    cx.write_to_clipboard(ClipboardItem::new_string("ask Noor".into()));
    table.keys(&["cmd-v"], cx);
    assert!(table.see(cx, |pane| pane.drawing.find("ask Noor").is_some_and(|thing| thing.kind() == Kind::Text)));

    // What is no image leaves the board alone, and the owner hears it.
    let broken = folder.path().join("notes.png");
    std::fs::write(&broken, "no image").unwrap();
    table.pane.update(cx, |pane, cx| pane.add_files(vec![broken], [0., 0.], cx));
    table.hands.step(cx, |_, _| {});
    assert_eq!(images(cx).len(), 1);
    assert!(table.hands.elements(cx).iter().any(|it| it.label() == Some("OK")));
    table.settle(cx);
}

/// A window that lets go of the app isn't done: the owner may only look something up.
#[gpui_kit::test]
fn a_text_begins_with_the_keyboard_in_it_and_ends_when_the_owner_is_done(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let table = table(garden(), cx);
    table.hands.step(cx, |window, _| window.activate_window());
    let is_written_in = |cx: &mut TestAppContext| {
        table.settle(cx);
        table.engine.borrow().board.is_written_in()
    };
    table.press([100., 30.], Modifiers::none(), 2, cx);
    table.let_go([100., 30.], cx);
    assert!(is_written_in(cx), "before the first letter");
    table.write("Rain", cx);
    let photo = image_file(&folder, "a pond.png");
    table.pane.update(cx, |pane, cx| pane.add_files(vec![photo], [500., 500.], cx));
    cx.executor().allow_parking();
    table.hands.step(cx, |_, _| {});
    let is_there = |pane: &BoardPane| pane.drawing.things().any(|thing| thing.kind() == Kind::Picture);
    assert!(table.see(cx, is_there) && is_written_in(cx), "an image arrived");
    VisualTestContext::from_window(table.hands.0, cx).deactivate_window();
    table.hands.step(cx, |window, _| assert!(!window.is_window_active()));
    assert!(is_written_in(cx), "another app is in front");
    table.hands.step(cx, |window, _| window.activate_window());
    table.write(" barrel", cx);
    table.click([300., 400.], cx);
    assert!(!is_written_in(cx));
    assert!(table.see(cx, |pane| pane.drawing.words("tap").ends_with("Rain barrel")));
}

/// Also when it closes in the middle of something.
#[gpui_kit::test]
fn a_window_that_closes_keeps_a_stroke_and_puts_back_what_the_hand_holds(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    let before = table.engine.borrow().board.drawing().clone();
    table.press([100., 1.], plain(), 1, cx);
    table.pull([300., 90.], plain(), cx);
    assert!(!table.engine.borrow().waiting.is_empty(), "the Engine knows what the hand holds");
    table.pane.update(cx, |pane, cx| pane.finish_all(cx));
    assert!(matches!(table.engine.borrow().waiting.back(), Some(Wish::HoldBoard(_, _, ids)) if ids.is_empty()));
    table.settle(cx);
    assert!(table.engine.borrow().board.drawing().is_like(&before));

    table.let_go([300., 90.], cx);
    table.keys(&["p"], cx);
    table.press([300., 400.], Modifiers::none(), 1, cx);
    [[320., 420.], [360., 410.], [400., 440.]].into_iter().for_each(|spot| table.pull(spot, Modifiers::none(), cx));
    table.pane.update(cx, |pane, cx| pane.finish_all(cx));
    table.settle(cx);
    let engine = table.engine.borrow();
    let stroke = engine.board.drawing().things().find(|thing| thing.kind() == Kind::Stroke).expect("a stroke");
    assert!(is_near(stroke.rect().size(), [100., 40.]), "{:?}", stroke.rect());
}

/// Two copies of the same thing are as separate as two other things.
#[gpui_kit::test]
fn option_and_drag_makes_another_copy_each_time(cx: &mut TestAppContext) {
    let mut drawing = garden();
    drawing.bundle(&["tap".into(), "pump".into()], "together");
    let table = table(drawing, cx);
    let option = Modifiers { alt: true, ..plain() };
    table.drag_with([[4., 1.], [4., 401.]], option, cx);
    let one = table.selected(cx);
    table.click([700., 700.], cx);
    table.drag_with([[4., 1.], [604., 1.]], option, cx);
    let other = table.selected(cx);
    assert!(one.len() > 1 && one.len() == other.len());
    assert!(one.iter().all(|id| !other.contains(id)));
    // A click takes all of one copy, and nothing of the other one.
    table.click([700., 700.], cx);
    table.click([4., 401.], cx);
    let sorted = |mut ids: Vec<String>| {
        ids.sort();
        ids
    };
    assert_eq!(sorted(table.selected(cx)), sorted(one));
    table.settle(cx);
}

/// On the clipboard of the test. Nobody touches the one of the Mac.
#[gpui_kit::test]
fn things_are_copied_cut_and_pasted(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    let text = |cx: &mut TestAppContext| cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
    let middle = |ids: &[String], cx: &TestAppContext| table.rect(&ids[0], cx).middle();
    cx.write_to_clipboard(ClipboardItem::new_string("ask Noor".into()));
    table.keys(&["cmd-c", "cmd-x"], cx);
    assert_eq!(text(cx), "ask Noor", "nothing is selected, so nothing happens");

    // The pointer is over the board.
    let count = table.count(cx);
    table.click([100., 1.], cx);
    table.keys(&["cmd-c"], cx);
    table.pull([500., 60.], Modifiers::none(), cx);
    table.keys(&["cmd-v"], cx);
    let new = table.selected(cx);
    assert!(is_near(middle(&new, cx), [500., 60.]) && table.count(cx) == count + 2, "the box and its text");
    assert!(table.see(cx, |pane| pane.shown.words(&new[0]) == TAP));
    // It isn't, so the middle of what is in sight is the place.
    let outside = MouseMoveEvent { position: point(px(-9.), px(-9.)), ..MouseMoveEvent::default() };
    table.hands.step(cx, |window, cx| window.dispatch_event(PlatformInput::MouseMove(outside), cx));
    table.keys(&["cmd-v"], cx);
    let sight = table.see(cx, BoardPane::middle);
    assert!(is_near(middle(&table.selected(cx), cx), sight));

    // Cut is one thing to undo.
    let there = table.count(cx);
    table.keys(&["cmd-x"], cx);
    assert_eq!(table.count(cx), there - 2);
    table.keys(&["cmd-z"], cx);
    assert_eq!(table.count(cx), there);

    // While somebody writes, all three are about the text.
    table.press([100., 230.], Modifiers::none(), 2, cx);
    table.let_go([100., 230.], cx);
    cx.write_to_clipboard(ClipboardItem::new_string("Old ".into()));
    table.keys(&["cmd-a", "right", "cmd-v", "cmd-a", "cmd-c"], cx);
    assert_eq!(text(cx), format!("{PUMP}Old "));
    table.keys(&["cmd-x"], cx);
    assert_eq!((table.count(cx), text(cx)), (there - 1, format!("{PUMP}Old ")));
    table.keys(&["cmd-v", "escape"], cx);
    assert_eq!(table.see(cx, |pane| pane.shown.words("pump").trim().to_owned()), format!("{PUMP}Old"));

    // The Edit menu has actions of its own, and macOS gives these keys to it first.
    let does = |action: &dyn Action, cx: &mut TestAppContext| {
        let action = action.boxed_clone();
        table.hands.step(cx, |window, cx| window.dispatch_action(action, cx));
        table.hands.step(cx, |_, _| {});
    };
    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    table.click([100., 1.], cx);
    does(&menu::Copy, cx);
    assert!(text(cx).contains(TAP));
    let there = table.count(cx);
    for (action, count) in
        [(&menu::Paste as &dyn Action, there + 2), (&menu::Cut, there), (&menu::Undo, there + 2), (&menu::Redo, there)]
    {
        does(action, cx);
        assert_eq!(table.count(cx), count, "{action:?}");
    }
    does(&menu::SelectAll, cx);
    assert!(table.selected(cx).len() > 3);
    // While somebody writes it is about the text, also when that has nothing to copy or to undo.
    table.press([100., 230.], Modifiers::none(), 2, cx);
    table.let_go([100., 230.], cx);
    cx.write_to_clipboard(ClipboardItem::new_string("Old".into()));
    does(&menu::Copy, cx);
    does(&menu::Undo, cx);
    assert_eq!((text(cx), table.count(cx)), ("Old".into(), there));
    table.keys(&["escape"], cx);

    // What can't be on a board leaves it alone, and the owner hears it.
    let there = table.count(cx);
    let broken = r#"{"type":"excalidraw/clipboard","elements":[{"id":"a","type":"rectangle","x":1e300}]}"#;
    cx.write_to_clipboard(ClipboardItem::new_string(broken.into()));
    table.keys(&["cmd-v"], cx);
    assert_eq!(table.count(cx), there);
    assert!(table.hands.elements(cx).iter().any(|it| it.label() == Some("OK")));
    table.settle(cx);
}

/// The board that the window has is without its images, and they come along all the same.
#[gpui_kit::test]
fn an_image_that_is_only_in_the_store_is_copied_and_cut(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(folder.path(), &Keys::new(folder.path().join("keys"))).unwrap();
    let call = store.start_call("Garden plans", SystemTime::now()).unwrap();
    let mut drawing = garden();
    let bytes = std::fs::read(image_file(&folder, "a pond.png")).unwrap();
    drawing.draw_image("pond", "a pond", &bytes, [40., 20.], [600., 0.]).unwrap();
    let (id, image) = drawing.take_files().remove(0);
    store.save_image(call, &id, &image.to_string()).unwrap();
    let table = table(drawing, cx);
    assert_eq!(cx.read(|cx| table.page.read(cx).id), call);
    table.see(cx, |pane| pane.steno.images.read_from(Some(store)));
    cx.executor().allow_parking();
    for key in ["cmd-c", "cmd-x"] {
        table.click([610., 10.], cx);
        assert_eq!(table.selected(cx), ["pond"]);
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        table.keys(&[key], cx);
        table.hands.step(cx, |_, _| {});
        let text = cx.read_from_clipboard().and_then(|item| item.text()).unwrap();
        assert!(text.contains(image["dataURL"].as_str().unwrap()), "{key}: {text}");
    }
    assert!(table.see(cx, |pane| pane.shown.thing("pond").is_none()));
    table.settle(cx);
}

/// The images come from the store, and until then somebody else can do something.
#[gpui_kit::test]
fn a_cut_takes_away_nothing_that_is_not_on_the_clipboard(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    let text = |cx: &mut TestAppContext| cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
    let cuts = |ids: &[&str], cx: &mut TestAppContext| {
        cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
        table.pane.update(cx, |pane, cx| {
            pane.selected = ids.iter().map(|id| (*id).to_owned()).collect();
            pane.copy(true, cx);
        });
    };
    cuts(&["tap"], cx);
    let mut after = table.engine.borrow().board.drawing().clone();
    after.write("tap", "Tap in the kitchen");
    let step = Step::between(table.engine.borrow().board.drawing(), &after);
    table.engine.borrow_mut().board.edit(&step);
    table.tell(cx);
    assert_eq!((text(cx).as_str(), table.see(cx, |pane| pane.shown.thing("tap").is_some())), ("before", true));
    // Nothing happened since, so now it works.
    cuts(&["tap"], cx);
    cx.run_until_parked();
    assert!(text(cx).contains("Tap in the kitchen") && table.see(cx, |pane| pane.shown.thing("tap").is_none()));

    // The store doesn't have the image any more.
    let folder = tempfile::tempdir().unwrap();
    let bytes = std::fs::read(image_file(&folder, "a pond.png")).unwrap();
    let mut after = table.see(cx, |pane| pane.drawing.clone());
    after.draw_image("pond", "a pond", &bytes, [40., 20.], [600., 0.]).unwrap();
    after.take_files();
    table.pane.update(cx, |pane, cx| {
        let step = Step::between(&pane.drawing, &after);
        pane.act(step, cx);
    });
    for ids in [&["pond"][..], &["pond", "pump"]] {
        cuts(ids, cx);
        cx.run_until_parked();
        assert_eq!((text(cx).as_str(), table.see(cx, |pane| pane.shown.thing("pond").is_some())), ("before", true));
        assert!(table.see(cx, |pane| pane.has_no_image && !pane.has_no_copy), "the owner hears why");
    }
    // The rest can go.
    cuts(&["pump"], cx);
    cx.run_until_parked();
    assert!(table.see(cx, |pane| pane.shown.thing("pump").is_none()));
    table.settle(cx);
}

#[gpui_kit::test]
fn a_photo_that_is_there_many_times_is_loaded_once(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let bytes = std::fs::read(image_file(&folder, "a pond.png")).unwrap();
    let mut drawing = Drawing::default();
    for at in 0..9 {
        drawing.draw_image(&format!("{at}"), "a pond", &bytes, [40., 20.], [60. * f64::from(at), 0.]).unwrap();
    }
    drawing.take_files();
    assert_eq!(drawing.missing_files().len(), 1);
    let table = table(drawing, cx);
    table.pane.update(cx, |pane, _| {
        assert_eq!(pane.new_images().len(), 0, "the window has it already");
        pane.images = Images::default();
        assert_eq!(pane.new_images().len(), 1);
    });
}

#[test]
fn a_board_is_exported_in_three_forms() {
    let drawing = garden();
    let file = |form: Form| form.write(&drawing).unwrap();
    let again = Drawing::open(&String::from_utf8(file(Form::Excalidraw)).unwrap()).unwrap();
    assert!(again.is_like(&drawing));
    let svg = String::from_utf8(file(Form::Svg)).unwrap();
    assert!(svg.starts_with("<svg") && svg.contains("when dry"));
    assert!(file(Form::Png).starts_with(b"\x89PNG"));
}

/// Everything can be reached, and says what it is and what its arrows go to.
#[gpui_kit::test]
fn a_board_can_be_heard(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    let labels: Vec<_> = table.hands.elements(cx).iter().filter_map(|it| it.label().map(str::to_owned)).collect();
    for expected in [
        "Box: Tap, arrow to Pump",
        "Box: Pump, arrow from Tap",
        "Arrow from Tap to Pump: when dry",
        "Group: Garden",
        "Box: Herbs, in Garden",
    ] {
        assert!(labels.iter().any(|label| label == expected), "{expected}: {labels:#?}");
    }
}

/// The time of a frame on a board of 2,000 things that all show, with everything that Steno does for it. What the graphics chip
/// does after that isn't in it. Run it with `--ignored --nocapture`.
#[gpui_kit::test]
#[ignore = "a measurement"]
fn two_thousand_things_stay_smooth(cx: &mut TestAppContext) {
    use std::time::{Duration, Instant};
    let mut drawing = Drawing::default();
    for at in 0..1_000 {
        let place = Rect::new([(at % 40) as f64 * 250., (at / 40) as f64 * 120.], [200., 60.]);
        let kind = [Kind::Box, Kind::Ellipse, Kind::Diamond, Kind::Box][at % 4];
        drawing.draw(&format!("t{at}"), kind, place);
        drawing.write(&format!("t{at}"), &format!("Thing {at} on the board"));
        if at % 2 == 1 {
            drawing.connect(&format!("a{at}"), [&format!("t{}", at - 1), &format!("t{at}")]);
        }
        if at % 2 == 0 {
            let start = [place.x, place.y + 80.];
            let mut pen = Pen::new(Weight::Medium, start, None);
            (1..20).for_each(|step| pen.pull([start[0] + step as f64 * 9., start[1] + (step as f64).sin() * 9.], None));
            pen.lift(&mut drawing, &format!("s{at}"));
        }
    }
    assert_eq!(drawing.things().filter(|thing| thing.holder().is_none()).count(), 2_000);
    let table = table(drawing, cx);
    // Where the time of the largest drag goes.
    let (before, view) = table.see(cx, |pane| (pane.drawing.clone(), pane.now().shows(pane.room())));
    let ids: Vec<String> = before.things().filter(|it| it.holder().is_none()).map(|it| it.id().to_owned()).collect();
    let mut after = before.clone();
    let time = |name: &str, act: &mut dyn FnMut()| {
        let began = Instant::now();
        act();
        println!("  {name}: {:.1?}", began.elapsed());
    };
    time("together", &mut || drop(before.together(&ids)));
    time("snap_shift", &mut || drop(before.snap_shift(&ids, [5., 5.], view, 6.)));
    time("shift", &mut || after.shift(&ids, [5., 5.]));
    let mut step = Step::default();
    time("Step::between", &mut || step = Step::between(&before, &after));
    let mut again = before.clone();
    time("Step::apply", &mut || step.apply(&mut again));
    time("bounds", &mut || _ = before.bounds(&ids));
    time("grips", &mut || drop(before.grips(&ids, 24.)));
    let to = |x: f64, y: f64| point(px(x as f32), px(y as f32));
    let scroll = |at: f64, modifiers: Modifiers| {
        let delta = ScrollDelta::Pixels(to(0., if at < 30. { -9. } else { 9. }));
        PlatformInput::Scroll(ScrollEvent { position: to(400., 300.), delta, modifiers, ..ScrollEvent::default() })
    };
    let pull = |at: f64| {
        let (position, pressed_button) = (to(400. + at * 3., 300. + 20. * (at / 5.).sin()), Some(MouseButton::Left));
        PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button, modifiers: Modifiers::none() })
    };
    let press = |cx: &mut TestAppContext| {
        let down = MouseDownEvent { position: to(400., 300.), click_count: 1, ..MouseDownEvent::default() };
        table.hands.step(cx, |window, cx| window.dispatch_event(PlatformInput::MouseDown(down), cx));
    };
    let mut slowest = Duration::ZERO;
    let mut measure = |name: &str, event: &dyn Fn(f64) -> PlatformInput, count: u32, cx: &mut TestAppContext| {
        let mut times = Vec::new();
        for at in 1..=count {
            table.hands.step(cx, |window, cx| {
                let began = Instant::now();
                window.dispatch_event(event(f64::from(at)), cx);
                window.render_frame(cx);
                times.push(began.elapsed());
            });
        }
        times.sort_unstable();
        println!(
            "{name}: half take less than {:.1?}, and the longest {:.1?}",
            times[times.len() / 2],
            times[times.len() - 1]
        );
        slowest = slowest.max(times[times.len() / 2]);
    };
    for name in ["everything in sight", "at its real size"] {
        table.pane.update(cx, |pane, _| {
            let middle = pane.room().map(|side| side / 2.);
            let all = View::all(pane.whole(), pane.room());
            pane.looks = Looks::Here(if name == "at its real size" { all.zoomed(1. / all.scale, middle) } else { all });
        });
        println!("{name}");
        measure("  moving the board", &|at| scroll(at, Modifiers::none()), 60, cx);
        measure("  zooming", &|at| scroll(at, plain()), 60, cx);
        // One thing, and then all of them.
        for keys in [&["escape", "tab"][..], &["cmd-a"]] {
            table.keys(keys, cx);
            let before = table.see(cx, |pane| (pane.selected.clone(), pane.now()));
            let from = before.1.to_board([400., 300.]);
            table.pane.update(cx, |pane, _| {
                pane.looks = Looks::Here(before.1);
                pane.pull = Some(Pull {
                    what: What::Things,
                    before: pane.drawing.clone(),
                    selected: before.0.clone(),
                    from,
                    to: from,
                    copies: "copy".into(),
                    start: to(400., 300.),
                    last: to(400., 300.),
                    has_moved: false,
                    keys: Modifiers::none(),
                    after: pane.drawing.clone(),
                    is_behind: false,
                    lines: Vec::new(),
                });
            });
            measure(&format!("  dragging {}", before.0.len()), &pull, 60, cx);
            table.keys(&["escape"], cx);
        }
        table.keys(&["p"], cx);
        press(cx);
        measure("  drawing a stroke", &pull, 60, cx);
        table.let_go(table.see(cx, |pane| pane.now().to_board([580., 300.])), cx);
        table.keys(&["cmd-z", "v"], cx);
    }
    assert!(slowest < Duration::from_millis(if cfg!(debug_assertions) { 100 } else { 8 }), "{slowest:?}");
}

#[gpui_kit::test]
fn the_owner_takes_back_what_an_agent_drew(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    let change = steno_board::Change {
        boxes: vec![BoxChange { id: "x".into(), text: Some("Fish".into()), ..BoxChange::default() }],
        remove: vec!["herbs".into()],
        ..steno_board::Change::default()
    };
    let step = table.engine.borrow_mut().board.change(Agent::Asked, change).step;
    let name = table.see(cx, |pane| pane.name.clone());
    table.page.update(cx, |_, cx| cx.emit(Change::Drawn(name, step.into())));
    table.tell(cx);
    assert!(table.see(cx, |pane| pane.drawing.find("Fish").is_some() && pane.drawing.thing("herbs").is_none()));
    table.keys(&["cmd-z"], cx);
    table.settle(cx);
    assert!(table.see(cx, |pane| pane.drawing.find("Fish").is_none() && pane.drawing.thing("herbs").is_some()));
}

#[gpui_kit::test]
fn the_bars_work_with_the_keyboard_and_give_it_back_after_a_click(cx: &mut TestAppContext) {
    let table = table(garden(), cx);
    let has_focus = |table: &Table, cx: &mut TestAppContext| {
        table.hands.step(cx, |window, cx| table.pane.read(cx).focus.is_focused(window))
    };
    // After the last thing, the keyboard goes on to the bars, and what is selected stays.
    ["tab"; 5].iter().for_each(|key| table.keys(&[key], cx));
    assert_eq!(table.selected(cx), ["herbs"]);
    table.hands.tab_to("Red", cx);
    table.keys(&["enter"], cx);
    let color = |cx: &TestAppContext| table.see(cx, |pane| Color::of(pane.drawing.thing("herbs").unwrap()));
    assert_eq!((table.selected(cx), color(cx)), (vec!["herbs".to_owned()], Some(Color::Red)));
    table.keys(&["tab", "space"], cx);
    assert_eq!(color(cx), Some(Color::Orange), "the next button");
    table.hands.tab_to("Diamond (D or 3)", cx);
    table.keys(&["enter"], cx);
    assert!(has_focus(&table, cx) && table.see(cx, |pane| pane.tool == Tool::Diamond));
    table.keys(&["escape", "tab"], cx);
    let blue = table.hands.elements(cx).iter().find(|it| it.label() == Some("Blue")).unwrap().bounds().center();
    table.hands.step(cx, |window, cx| window.drag(blue, blue, cx));
    assert!(has_focus(&table, cx), "a click gives the keyboard back");
    table.settle(cx);
}
