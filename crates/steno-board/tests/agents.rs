//! What agents can do to a board, and what they can't because the owner has another opinion.

mod common;

use common::{add_box, arrows, check, ids, rect, texts};
use serde_json::{Value, json};
use steno_board::{Board, Change, Color, Drawing, Grip, Kind, Look, Outcome, Rect, Step, Typing};

fn change(board: &mut Board, change: Value) -> Outcome {
    let outcome = board.change(serde_json::from_value::<Change>(change).unwrap());
    check(board.drawing(), &board.read());
    outcome
}

/// What the owner does.
fn edit(board: &mut Board, edit: impl FnOnce(&mut Drawing)) -> Step {
    let mut new = board.drawing().clone();
    edit(&mut new);
    let step = Step::between(board.drawing(), &new);
    board.edit(&step);
    check(board.drawing(), &board.read());
    step
}

/// A shop with two arrows, all made by an agent: `b1`, `b2` and `b3`.
fn shop() -> Board {
    let mut board = Board::default();
    let boxes = json!([{ "id": "a", "text": "Shop" }, { "id": "b", "text": "Mail server" }, { "id": "c", "text": "Stock list" }]);
    let arrows = json!([{ "from": "a", "to": "b", "text": "order" }, { "from": "a", "to": "c" }]);
    let outcome = change(&mut board, json!({ "boxes": boxes, "arrows": arrows }));
    assert_eq!(outcome.names, [["a", "b1"], ["b", "b2"], ["c", "b3"]]);
    assert_eq!(outcome.refused, [""; 0]);
    board
}

/// No two boxes are in each other's way.
fn is_tidy(drawing: &Drawing) {
    let boxes: Vec<_> = drawing.things().filter(|thing| thing.kind().is_shape()).collect();
    for (at, a) in boxes.iter().enumerate() {
        assert!(boxes[at + 1..].iter().all(|b| !a.bounds().overlaps(b.bounds())), "{}", drawing.file());
        for group in drawing.things().filter(|thing| thing.kind() == Kind::Group) {
            let is_in = a.group() == Some(group.id());
            let is_fine = if is_in { group.rect().contains(a.rect()) } else { !group.rect().overlaps(a.rect()) };
            assert!(is_fine, "{} and {}", a.id(), group.id());
        }
    }
}

#[test]
fn an_agent_reads_and_draws_without_knowing_any_place() {
    let board = shop();
    assert_eq!(board.read(), "b1| Shop\nb2| Mail server\nb3| Stock list\nb1>b2| order\nb1>b3| \n");
    is_tidy(board.drawing());
    // It reads from top to bottom, the same way every time.
    let [shop, mail, stock] = ["b1", "b2", "b3"].map(|id| rect(board.drawing(), id));
    assert!(shop.bottom < mail.y && mail.y == stock.y);
    assert_eq!(board, self::shop());
}

#[test]
fn only_what_is_given_changes() {
    let mut board = shop();
    let before = board.drawing().clone();
    let boxes = json!([{ "id": "b2", "color": "red" }, { "id": "b3", "kind": "diamond" }, { "id": "x", "text": "Lamp", "kind": "ellipse", "color": "blue", "x": 900, "y": 20 }]);
    let outcome = change(&mut board, json!({ "boxes": boxes, "arrows": [{ "from": "b1", "to": "b2" }] }));
    assert!(outcome.refused.is_empty() && outcome.names.len() == 1);
    let new = &outcome.names[0][1];
    let read = format!(
        "b1| Shop\nb2| Mail server, red\nb3| Stock list, diamond\n{new}| Lamp, ellipse, blue\nb1>b2| order\nb1>b3| \n"
    );
    assert_eq!(board.read(), read);
    let lamp = rect(board.drawing(), new);
    assert_eq!([lamp.x, lamp.y], [900., 20.]);
    for id in ["b1", "b2", "b3"] {
        assert_eq!(
            [rect(&before, id).x, rect(&before, id).y],
            [rect(board.drawing(), id).x, rect(board.drawing(), id).y]
        );
    }
    // All of it is one step for the owner.
    board.edit(&outcome.step.undone());
    assert!(board.drawing().is_like(&before));
}

#[test]
fn a_group_is_a_name_that_comes_and_goes_with_its_boxes() {
    let mut board = shop();
    change(
        &mut board,
        json!({ "boxes": [{ "id": "b2", "group": "Office" }, { "id": "b3", "group": "office" }, { "id": "x", "text": "Desk", "group": "Office" }] }),
    );
    is_tidy(board.drawing());
    let read = board.read();
    assert!(
        read.contains("b2| Mail server (in Office)")
            && read.contains("b3| Stock list (in Office)")
            && read.contains("Desk (in Office)")
    );
    assert_eq!(board.drawing().things().filter(|thing| thing.kind() == Kind::Group).count(), 1);
    // An empty name takes it out, and none at all says nothing about it.
    change(&mut board, json!({ "boxes": [{ "id": "b2", "group": "" }, { "id": "b3", "text": "Stock" }] }));
    assert!(board.read().contains("b2| Mail server\n") && board.read().contains("b3| Stock (in Office)"));
    is_tidy(board.drawing());
    change(&mut board, json!({ "boxes": [{ "id": "b3", "group": "" }], "remove": ["Desk"] }));
    assert!(board.drawing().things().all(|thing| thing.kind() != Kind::Group));
    assert_eq!(arrows(board.drawing()), ["Shop > Mail server: order", "Shop > Stock"]);
}

/// Models name a box again as if it was new, and use texts as names.
#[test]
fn a_box_that_is_named_again_is_the_same_box() {
    let mut board = shop();
    let boxes = json!([{ "id": "new", "text": "mail server" }, { "id": "p", "text": "Printer", "group": "East" }, { "id": "q", "text": "Printer", "group": "West" }, { "id": "r", "text": "printer" }]);
    let lines =
        json!([{ "from": "new", "to": "Stock list" }, { "from": "p", "to": "Shop" }, { "from": "q", "to": "Shop" }]);
    let outcome = change(&mut board, json!({ "boxes": boxes, "arrows": lines }));
    assert_eq!((outcome.names.len(), outcome.refused.len()), (2, 0));
    assert_eq!(texts(board.drawing()).iter().filter(|text| *text == "Printer").count(), 2);
    assert_eq!(arrows(board.drawing())[2..], ["Mail server > Stock list", "Printer > Shop", "Printer > Shop"]);
}

#[test]
fn what_cannot_be_done_is_said_and_the_rest_is_done() {
    let mut board = shop();
    let boxes = json!([{ "id": "zzz", "color": "red" }, { "id": "x", "text": "Till" }]);
    let lines = json!([{ "from": "x", "to": "zzz" }, { "from": "x", "to": "x" }, { "from": "x", "to": "b1" }]);
    let outcome = change(&mut board, json!({ "boxes": boxes, "arrows": lines, "remove": ["yyy", "b1>b3", "b3>b1"] }));
    let expected = [
        "yyy isn't there",
        "b3>b1 isn't there",
        "zzz isn't there, and a new box needs a text",
        "x>zzz needs two boxes that are there",
        "x>x goes nowhere",
    ];
    assert_eq!(outcome.refused, expected);
    assert_eq!(arrows(board.drawing()), ["Shop > Mail server: order", "Till > Shop"]);
    assert!(change(&mut board, json!({})).step.is_empty());
}

#[test]
fn no_agent_undoes_what_the_owner_did() {
    let mut board = shop();
    edit(&mut board, |drawing| {
        drawing.write("b2", "Our mail server");
        drawing.shift(&ids(["b1"]), [-200., 0.]);
        drawing.delete(&ids(["b3"]));
        add_box(drawing, "mine", "Bank", [0., 600.]);
        drawing.connect("e", ["b1", "mine"]);
    });
    let before = board.drawing().clone();
    let boxes = json!([
        { "id": "b2", "text": "Mail", "color": "red" }, { "id": "b1", "group": "Town", "text": "Store" },
        { "id": "x", "text": "stock list" }, { "id": "y", "text": "Mail server" }, { "id": "mine", "color": "red" },
    ]);
    let outcome = change(&mut board, json!({ "boxes": boxes, "remove": ["b1", "b2", "mine", "b1>mine"] }));
    let expected = [
        "b1>mine stays, because the owner has something in it",
        "b2 keeps its text, because the owner chose it",
        "b1 keeps its place, because the owner chose it",
        "x stays away, because the owner deleted \"stock list\"",
        "y stays away, because the owner deleted \"Mail server\"",
        "mine keeps its color, because the owner chose it",
    ];
    assert_eq!(outcome.refused, expected);
    // What they left alone can change: the color of one box and the text of the other.
    assert_eq!(texts(board.drawing()), ["Store", "Our mail server", "Bank"]);
    assert_eq!(Color::of(board.drawing().thing("b2").unwrap()), Some(Color::Red));
    assert_eq!(rect(board.drawing(), "b1"), rect(&before, "b1"));
    assert_eq!(arrows(board.drawing()), ["Store > Our mail server: order", "Store > Bank"]);

    // When they take it back, agents can change it again.
    let undone =
        edit(&mut board, |drawing| drawing.look(&ids(["b2"]), Look { color: Some(Color::Green), ..Look::default() }));
    assert_eq!(change(&mut board, json!({ "boxes": [{ "id": "b2", "color": "blue" }] })).refused.len(), 1);
    board.edit(&undone.undone());
    assert!(change(&mut board, json!({ "boxes": [{ "id": "b2", "color": "blue" }] })).refused.is_empty());
}

#[test]
fn an_arrow_or_a_group_that_the_owner_deleted_stays_away_until_they_want_it_back() {
    let mut board = shop();
    change(&mut board, json!({ "boxes": [{ "id": "b3", "group": "Office" }] }));
    let group = board.drawing().things().find(|thing| thing.kind() == Kind::Group).unwrap().id().to_owned();
    let arrow = board.drawing().arrow(["b1", "b2"]).unwrap().id().to_owned();
    let deleted = edit(&mut board, |drawing| drawing.delete(&[group, arrow]));
    let again = json!({ "boxes": [{ "id": "b3", "group": "Office" }], "arrows": [{ "from": "b1", "to": "b2" }, { "from": "b2", "to": "b1" }] });
    let outcome = change(&mut board, again.clone());
    assert_eq!(outcome.refused, ["b1>b2 stays away, because the owner deleted it"]);
    assert_eq!(
        (texts(board.drawing()).len(), arrows(board.drawing())),
        (3, ids(["Shop > Stock list", "Mail server > Shop"]))
    );
    board.edit(&deleted.undone());
    assert!(board.read().contains("(in Office)") && board.read().contains("b1>b2| order"));
    assert!(change(&mut board, again).refused.is_empty());
}

#[test]
fn nobody_sees_or_changes_a_text_that_the_owner_is_still_writing() {
    let mut board = shop();
    let mut typing = Typing::new("b2", "Mail server");
    let step = typing.types(board.drawing(), "Our m");
    board.edit(&step);
    assert!(board.read().contains("b2| Mail server\n"));
    assert_eq!(board.removed(), [""; 0]);
    let outcome = change(&mut board, json!({ "boxes": [{ "id": "b2", "text": "Post" }] }));
    assert_eq!((outcome.refused.len(), board.drawing().words("b2")), (1, "Our m"));
    let step = typing.types(board.drawing(), "Our mail");
    board.edit(&step);
    board.edit(&Step::default());
    assert!(board.read().contains("b2| Our mail\n"));
    assert_eq!(board.removed(), ["Mail server"]);
}

#[test]
fn an_emptied_board_and_a_file_of_the_owner() {
    let mut board = shop();
    assert!(!board.is_emptied());
    edit(&mut board, |drawing| drawing.delete(&ids(["b1", "b2", "b3"])));
    let stored: Board = serde_json::from_str(&serde_json::to_string(&board).unwrap()).unwrap();
    assert!(stored == board && board.is_emptied() && !Board::default().is_emptied());

    // Everything in a file is theirs, with the short names of long ids.
    let mut board = Board::new(Drawing::open(include_str!("files/excalidraw.excalidraw")).unwrap());
    let mut drawing = board.drawing().clone();
    for id in ["Xk3fjQ2mPq", "Xk3fjR9aaa", "short"] {
        add_box(&mut drawing, id, id, [2_000., 0.]);
    }
    board.edit(&Step::between(board.drawing(), &drawing));
    assert_eq!(["Xk3fjQ2mPq", "Xk3fjR9aaa", "short"].map(|id| board.name(id)), ["Xk3fjQ", "Xk3fjR", "shor"]);
    let outcome = change(
        &mut board,
        json!({ "boxes": [{ "id": "Xk3fjQ", "text": "Mine" }, { "id": "x", "text": "New" }], "arrows": [{ "from": "Xk3fjR", "to": "x" }] }),
    );
    assert_eq!(outcome.refused, ["Xk3fjQ keeps its text, because the owner chose it"]);
    assert_eq!(arrows(board.drawing()).last().unwrap(), "Xk3fjR9aaa > New");
}

/// The owner moves a box by hand while an agent draws. New boxes find a place beside it.
#[test]
fn new_boxes_go_around_what_is_there() {
    let mut board = shop();
    edit(&mut board, |drawing| {
        drawing.draw("big", Kind::Ellipse, Rect::new([-400., 260.], [1_400., 300.]));
        drawing.shift(&ids(["b1"]), [0., -200.]);
        drawing.pull(&ids(["b1"]), Grip::Turn, [[130., -20.], [200., 30.]], Default::default());
    });
    let new: Vec<_> = (0..12)
        .map(|at| json!({ "id": format!("n{at}"), "text": format!("Part {at}"), "group": if at % 2 == 0 { "" } else { "East" } }))
        .collect();
    let lines: Vec<_> = (0..12).map(|at| json!({ "from": "b2", "to": format!("n{at}") })).collect();
    let outcome = change(&mut board, json!({ "boxes": new, "arrows": lines }));
    assert_eq!((outcome.names.len(), outcome.refused.len()), (12, 0));
    is_tidy(board.drawing());
}
