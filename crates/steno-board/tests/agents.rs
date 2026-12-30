//! What agents can do to a board, and what they can't because the owner has another opinion.

mod common;

use common::{add_box, arrows, check, ids, rect, texts};
use serde_json::{Value, json};
use steno_board::{Agent, Board, Change, Color, Drawing, Grip, Kind, Look, Outcome, Rect, Refused, Step, Typing};

fn change(board: &mut Board, change: Value) -> Outcome {
    by(board, Agent::ByItself, change)
}

fn by(board: &mut Board, agent: Agent, change: Value) -> Outcome {
    let outcome = board.change(agent, serde_json::from_value::<Change>(change).unwrap());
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

/// Each building has a printer, and people talk about them one after the other.
#[test]
fn the_same_text_in_another_group_is_another_box() {
    let mut board = Board::default();
    let first = json!([{ "id": "a", "text": "Printer", "group": "East" }, { "id": "b", "text": "Desk" }]);
    change(&mut board, json!({ "boxes": first }));
    let next =
        json!([{ "id": "x", "text": "printer", "group": "West" }, { "id": "y", "text": "Desk", "group": "West" }]);
    let outcome = change(&mut board, json!({ "boxes": next, "arrows": [{ "from": "y", "to": "x" }] }));
    // The desk had no group yet, so it is the same one.
    assert_eq!((outcome.names.len(), texts(board.drawing()).len()), (1, 5));
    for (name, text) in [("a", "Printer (in East)"), ("x", "printer (in West)"), ("y", "Desk (in West)")] {
        assert!(board.read().contains(text), "{name}: {}", board.read());
    }
    // Without a group, it means one of those that are there.
    assert!(change(&mut board, json!({ "boxes": [{ "id": "z", "text": "Printer" }] })).names.is_empty());
    is_tidy(board.drawing());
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

/// A board with a text, a place, a deleted box, a box and an arrow of the owner's.
fn shop_of_the_owner() -> Board {
    let mut board = shop();
    edit(&mut board, |drawing| {
        drawing.write("b2", "Our mail server");
        drawing.shift(&ids(["b1"]), [-200., 0.]);
        drawing.delete(&ids(["b3"]));
        add_box(drawing, "mine", "Bank", [0., 600.]);
        drawing.connect("e", ["b1", "mine"]);
    });
    board
}

/// "Rename my mail server, and bring the stock list back."
#[test]
fn an_agent_that_was_asked_can_change_what_is_the_owners() {
    let mut board = shop_of_the_owner();
    let before = board.clone();
    let boxes = json!([
        { "id": "b2", "text": "Post", "color": "red" }, { "id": "b1", "x": 0, "y": -300 }, { "id": "x", "text": "Stock list" },
    ]);
    let lines = json!([{ "from": "b1", "to": "x" }]);
    let outcome = by(&mut board, Agent::Asked, json!({ "boxes": boxes, "arrows": lines, "remove": ["mine"] }));
    assert_eq!(outcome.refused, [""; 0]);
    let expected = [
        "mine had something of the owner's in it, and is gone",
        "the text of b2 was the owner's choice",
        "the place of b1 was the owner's choice",
    ];
    assert_eq!(outcome.of_owner, expected);
    assert_eq!(texts(board.drawing()), ["Shop", "Post", "Stock list"]);

    // It counts as if they did it themselves, so one that draws by itself leaves it.
    let new = &outcome.names[0][1];
    let again = json!({ "boxes": [{ "id": "b2", "text": "Mail" }, { "id": "y", "text": "Bank" }, { "id": new, "color": "red" }] });
    assert_eq!(change(&mut board, again).refused.len(), 3);
    // But one that is asked again only names what really was the owner's.
    let next = json!({ "boxes": [{ "id": "b2", "text": "Letters" }, { "id": new, "text": "Shelf" }] });
    assert_eq!(by(&mut board, Agent::Asked, next).of_owner, [""; 0]);

    // They take back all of it, and everything is theirs again.
    let mut board = before.clone();
    let outcome =
        by(&mut board, Agent::Asked, json!({ "boxes": [{ "id": "b2", "text": "Post" }], "remove": ["mine", "b1"] }));
    board.edit(&outcome.step.undone());
    assert!(board.drawing().is_like(before.drawing()));
    let same = json!({ "boxes": [{ "id": "b2", "text": "Mail" }, { "id": "x", "text": "stock list" }], "remove": ["b1", "mine", "b1>mine"] });
    assert_eq!(change(&mut board, same.clone()).refused, change(&mut before.clone(), same.clone()).refused);
    assert_eq!(by(&mut board, Agent::Asked, same).of_owner.len(), 3);
}

#[test]
fn nobody_touches_what_the_owner_is_busy_with() {
    let mut board = shop_of_the_owner();
    board.hold(&ids(["b1"]));
    board.begin("b2");
    let step = Typing::new("b2").types(board.drawing(), "Our po");
    board.edit(&step);
    let boxes = json!([
        { "id": "b1", "text": "Store", "x": 0, "y": 0 }, { "id": "b2", "text": "Post", "group": "Town" }, { "id": "mine", "text": "Till" },
    ]);
    let all = json!({ "boxes": boxes, "remove": ["b1>b2", "Shop"] });
    let outcome = by(&mut board, Agent::Asked, all.clone());
    let busy = "because the owner is busy with it right now";
    let expected =
        ["Shop stays,", "b1 keeps its text,", "b1 keeps its place,", "b2 keeps its text,", "b2 keeps its place,"];
    assert_eq!(outcome.refused, expected.map(|what| format!("{what} {busy}")));
    assert_eq!(texts(board.drawing()), ["Shop", "Our po", "Till"]);
    // Their next letter still belongs to the same text.
    assert_eq!(board.words("b2"), "Our mail server");
    board.hold(&[]);
    board.end();
    assert_eq!(by(&mut board, Agent::Asked, all).refused, ["b1>b2 isn't there"]);
}

#[test]
fn a_kind_or_color_that_does_not_exist_is_said() {
    let mut board = shop();
    change(&mut board, json!({ "boxes": [{ "id": "b1", "group": "Town" }] }));
    let group = board.drawing().things().find(|thing| thing.kind() == Kind::Group).unwrap().id().to_owned();
    let boxes = json!([{ "id": "b1", "kind": "cloud", "color": "teal" }, { "id": "b2", "kind": "text" }, { "id": group, "x": 5, "y": 5 }]);
    let expected = [
        "there is no \"cloud\", only box, ellipse, diamond and text".to_owned(),
        "there is no \"teal\", only black, grey, red, orange, yellow, green, blue and violet".to_owned(),
        "b2 can't turn from a shape into a text, or back".to_owned(),
        format!("{group} is a group, and that is where its boxes are"),
    ];
    assert_eq!(change(&mut board, json!({ "boxes": boxes })).refused, expected);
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
    let expected =
        ["the group Office stays away, because the owner deleted it", "b1>b2 stays away, because the owner deleted it"];
    assert_eq!(outcome.refused, expected);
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
    let mut typing = Typing::new("b2");
    board.begin("b2");
    let step = typing.types(board.drawing(), "Our m");
    board.edit(&step);
    assert!(board.read().contains("b2| Mail server\n"));
    assert_eq!(board.removed(), [""; 0]);
    let outcome = change(&mut board, json!({ "boxes": [{ "id": "b2", "text": "Post" }] }));
    assert_eq!((outcome.refused.len(), board.drawing().words("b2")), (1, "Our m"));
    let step = typing.types(board.drawing(), "Our mail");
    board.edit(&step);
    board.end();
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
    assert_eq!(["Xk3fjQ2mPq", "Xk3fjR9aaa", "short"].map(|id| board.name(id)), ["Xk3fjQ", "Xk3fjR", "short"]);
    let outcome = change(
        &mut board,
        json!({ "boxes": [{ "id": "Xk3fjQ", "text": "Mine" }, { "id": "x", "text": "New" }], "arrows": [{ "from": "Xk3fjR", "to": "x" }] }),
    );
    assert_eq!(outcome.refused, ["Xk3fjQ keeps its text, because the owner chose it"]);
    assert_eq!(arrows(board.drawing()).last().unwrap(), "Xk3fjR9aaa > New");
}

/// Two boxes that are grouped move as one, so both have to be free.
#[test]
fn a_box_that_is_grouped_with_one_of_the_owner_keeps_its_place() {
    let mut file: Value = serde_json::from_str(&shop().drawing().file()).unwrap();
    for thing in file["elements"].as_array_mut().unwrap() {
        if ["b1", "b2"].contains(&thing["id"].as_str().unwrap()) {
            thing["groupIds"] = json!(["pair"]);
        }
    }
    let drawing = Drawing::open(&file.to_string()).unwrap();
    let mut board = Board::with_owners(drawing.clone(), &[]);
    let moves = json!({ "boxes": [{ "id": "b1", "x": 900, "y": 900 }] });
    board.begin("b2");
    let step = Typing::new("b2").types(&drawing, "Mail s");
    board.edit(&step);
    let refused = by(&mut board, Agent::Asked, moves.clone()).refused;
    assert_eq!(refused, ["b2 keeps its place, because the owner is busy with it right now"]);
    assert_eq!(rect(board.drawing(), "b1"), rect(&drawing, "b1"));

    let mut board = Board::with_owners(drawing.clone(), &ids(["b2"]));
    assert_eq!(change(&mut board, moves.clone()).refused, ["b2 keeps its place, because the owner chose it"]);
    assert_eq!(by(&mut board, Agent::Asked, moves.clone()).of_owner, ["the place of b2 was the owner's choice"]);
    let by = [900. - rect(&drawing, "b1").x, 900. - rect(&drawing, "b1").y];
    assert_eq!(rect(board.drawing(), "b2").x, rect(&drawing, "b2").x + by[0]);
}

#[test]
fn throwing_something_away_is_not_drawing() {
    let mut board = shop();
    edit(&mut board, |drawing| drawing.delete(&ids(["b1", "b2", "b3"])));
    let boxes =
        json!([{ "id": "x", "text": "Till", "group": "Store" }, { "id": "y", "text": "Desk", "group": "Store" }]);
    by(&mut board, Agent::Asked, json!({ "boxes": boxes, "arrows": [{ "from": "x", "to": "y", "text": "bill" }] }));
    let id = |board: &Board, text: &str| board.drawing().find(text).unwrap().id().to_owned();
    let mut again = board.clone();
    for text in ["Desk", "Store"] {
        let gone = id(&board, text);
        edit(&mut board, |drawing| drawing.delete(&[gone]));
        assert!(board.is_emptied(), "{text}");
    }
    let till = id(&again, "Till");
    edit(&mut again, |drawing| drawing.write(&till, "Our till"));
    assert!(!again.is_emptied());
}

#[test]
fn capitals_make_no_other_text() {
    let mut board = shop();
    change(&mut board, json!({ "boxes": [{ "id": "b3", "group": "Office" }] }));
    let group = board.drawing().find("Office").unwrap().id().to_owned();
    edit(&mut board, |drawing| drawing.delete(&[group]));
    edit(&mut board, |drawing| {
        drawing.draw("mine", Kind::Group, Rect::new([2_000., 0.], [400., 300.]));
        drawing.write("mine", "OFFICE");
        drawing.write("b2", "mail server");
    });
    assert_eq!(board.removed(), [""; 0]);
    let outcome = change(&mut board, json!({ "boxes": [{ "id": "b3", "group": "Office" }] }));
    assert_eq!(outcome.refused, [""; 0]);
    assert!(board.read().contains("Stock list (in OFFICE)"));
}

/// The owner undoes one of two changes of an agent, and the box is still needed for the other.
#[test]
fn undo_leaves_the_text_of_a_box_that_stays() {
    let mut board = Board::default();
    let boxes = json!([{ "id": "a", "text": "Shop" }, { "id": "b", "text": "Mail" }]);
    let made = change(&mut board, json!({ "boxes": boxes, "arrows": [{ "from": "a", "to": "b", "text": "order" }] }));
    change(&mut board, json!({ "boxes": [{ "id": "b1", "color": "red" }] }));
    board.edit(&made.step.undone());
    check(board.drawing(), &board.read());
    assert_eq!(board.read(), "b1| Shop, red\n");
}

/// Undo would take the new box for the old one.
#[test]
fn an_id_is_never_used_again() {
    let mut drawing = Drawing::default();
    add_box(&mut drawing, "b1", "Shop", [0., 0.]);
    add_box(&mut drawing, "b2", "Mail", [0., 200.]);
    let mut board = Board::new(drawing);
    let deleted = edit(&mut board, |drawing| drawing.delete(&ids(["b1"])));
    let names = change(&mut board, json!({ "boxes": [{ "id": "x", "text": "Till" }] })).names;
    assert_eq!(names, [["x", "b3"]]);
    board.edit(&deleted.undone());
    assert_eq!(texts(board.drawing()), ["Shop", "Mail", "Till"]);
}

#[test]
fn an_arrow_to_a_group_gets_the_same_answer_by_any_name() {
    let mut board = shop();
    change(&mut board, json!({ "boxes": [{ "id": "b3", "group": "Office" }] }));
    let group = board.drawing().things().find(|thing| thing.kind() == Kind::Group).unwrap().id().to_owned();
    let lines = json!([{ "from": "b1", "to": group }]);
    let directly = change(&mut board, json!({ "arrows": lines })).refused;
    let renamed =
        change(&mut board, json!({ "boxes": [{ "id": group, "text": "Upstairs" }], "arrows": lines })).refused;
    assert_eq!((directly.len(), directly), (1, renamed));
    assert!(board.read().contains("(in Upstairs)"));
}

#[test]
fn on_a_board_that_the_owner_cleared_only_an_agent_that_was_asked_draws() {
    let mut board = shop();
    let all = ids(["b1", "b2", "b3"]);
    let cleared = edit(&mut board, |drawing| drawing.delete(&all));
    let till = json!({ "boxes": [{ "id": "x", "text": "Till" }] });
    let refused = |board: &mut Board| {
        let outcome = change(board, json!({ "boxes": [{ "id": "y", "text": "Desk" }] }));
        assert!(outcome.step.is_empty() || outcome.refused.is_empty());
        outcome.refused
    };
    assert_eq!(refused(&mut board), ["the owner cleared the board, so nothing gets on it until they draw something"]);
    assert!(by(&mut board, Agent::Asked, till).refused.is_empty());
    assert_eq!((texts(board.drawing()), refused(&mut board).len()), (ids(["Till"]), 1));
    // Nor does it end when they are done with a text, or throw that away too.
    board.edit(&Step::default());
    assert_eq!(refused(&mut board).len(), 1);
    let mut again = board.clone();
    edit(&mut again, |drawing| add_box(drawing, "mine", "Bank", [0., 0.]));
    assert!(refused(&mut again).is_empty());
    board.edit(&cleared.undone());
    assert!(refused(&mut board).is_empty());
}

#[test]
fn a_named_group_counts_more_than_a_place() {
    let mut board = shop();
    let boxes = json!([
        { "id": "b2", "group": "Office", "x": 2000, "y": 2000 },
        { "id": "x", "text": "Desk", "group": "Office", "x": -900, "y": 20 },
        { "id": "b3", "group": "", "x": 900, "y": 20 },
    ]);
    let outcome = change(&mut board, json!({ "boxes": boxes }));
    let why = "has no place of its own, because it goes where its group is";
    assert_eq!(outcome.refused, ["b2", "x"].map(|name| format!("{name} {why}")));
    assert!(board.read().contains("Mail server (in Office)") && board.read().contains("Desk (in Office)"));
    is_tidy(board.drawing());
    assert_eq!([rect(board.drawing(), "b3").x, rect(board.drawing(), "b3").y], [900., 20.]);
}

/// Nothing is left out in silence.
#[test]
fn whatever_is_not_done_is_said() {
    let mut board = shop();
    change(&mut board, json!({ "boxes": [{ "id": "n", "text": "Note", "kind": "text" }] }));
    for (one, answer) in [
        (json!({ "id": "b1", "kind": "text" }), "b1 can't turn from a shape into a text, or back"),
        (json!({ "id": "Note", "kind": "box" }), "Note can't turn from a shape into a text, or back"),
        (json!({ "id": "b1", "text": " " }), "b1 keeps its text, because a box needs one"),
        (json!({ "id": "b1", "text": "Mail server" }), "b1 keeps its text, because b2 has the new one already"),
        (json!({ "id": "b1", "x": 5 }), "b1 needs both x and y for a place"),
    ] {
        let outcome = change(&mut board, json!({ "boxes": [one] }));
        assert_eq!((outcome.refused, outcome.step.is_empty()), (vec![answer.to_owned()], true));
    }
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

/// Somebody else sees another text for what is private. What a change of theirs says and does is about that text, so they never
/// hear whether something with the real one is there.
#[test]
fn a_copy_for_somebody_else_gives_no_real_text_away() {
    let mut board = shop();
    edit(&mut board, |drawing| drawing.write("b1", "Pieter Jansen"));
    edit(&mut board, |drawing| drawing.draw_image("photo", "Pieter", b"\x89PNG", [40., 40.], [2_000., 0.]).unwrap());
    let mut typing = Typing::new("b2");
    board.begin("b2");
    let step = typing.types(board.drawing(), "Mail 4111");
    board.edit(&step);
    let copy = board.with_words(|_, text| text.replace("Pieter Jansen", "[person 1]").replace("Pieter", "[person 2]"));
    assert_eq!(copy.read().replace("[person 1]", "Pieter Jansen").replace("[person 2]", "Pieter"), board.read());
    for all in [copy.read(), copy.drawing().file(), copy.drawing().picture(&[])] {
        assert!(!all.contains("Pieter") && !all.contains("4111") && !all.contains("base64"), "{all}");
    }
    let tried = |text: &str| {
        let mut copy = copy.clone();
        let boxes = json!([{ "id": "x", "text": text }, { "id": text, "color": "red" }]);
        let outcome = by(&mut copy, Agent::Asked, json!({ "boxes": boxes, "remove": [format!("{text}>b3")] }));
        (outcome.names, outcome.refused.join("|").replace(text, "it"), copy.drawing().things().count())
    };
    assert_eq!(tried("Pieter Jansen"), tried("Somebody Else"));
}

#[test]
fn a_step_from_a_copy_waits_for_what_the_owner_is_busy_with() {
    let mut board = shop();
    let mut copy = board.clone();
    let change = json!({ "boxes": [{ "id": "b1", "text": "Store" }, { "id": "n", "text": "Van" }], "remove": ["b3"] });
    let step = by(&mut copy, Agent::Asked, change).step;
    let revision = board.revision();
    for held in ["b1", "b3"] {
        board.hold(&ids([held]));
        let before = board.drawing().clone();
        assert_eq!(board.take(&step, revision), Err(Refused::IsBusy), "{held}");
        assert!(board.drawing().is_like(&before));
    }
    board.hold(&ids(["b2"]));
    assert_eq!(board.take(&step, revision), Ok(()));
    assert!(board.drawing().is_like(copy.drawing()));
    // It counts as if the owner did it, and they can take it back.
    let refused = change_text(&mut board, "b1");
    assert_eq!(refused, ["b1 keeps its text, because the owner chose it"]);
    board.edit(&step.undone());
    assert!(
        board.read().contains("b1| Shop\n") && board.read().contains("Stock list") && !board.read().contains("Van")
    );
}

/// Two copies give their new things the same ids, and one could undo what the other just did.
#[test]
fn a_step_from_an_older_copy_is_refused_whoever_was_first() {
    let mut board = shop();
    let step = by(&mut board.clone(), Agent::Asked, json!({ "boxes": [{ "id": "n", "text": "Van" }] })).step;
    let revision = board.revision();
    let others: [fn(&mut Board); 5] = [
        |board| drop(change(board, json!({ "boxes": [{ "id": "n", "text": "Till" }] }))),
        |board| drop(by(board, Agent::Asked, json!({ "boxes": [{ "id": "n", "text": "Till" }] }))),
        |board| drop(edit(board, |drawing| drawing.write("b1", "Store"))),
        |board| board.begin("b1"),
        |board| {
            board.begin("b1");
            board.end();
        },
    ];
    for (at, other) in others.into_iter().enumerate() {
        let mut board = board.clone();
        other(&mut board);
        let now = board.clone();
        assert_eq!(board.take(&step, revision), Err(Refused::IsOlder), "{at}");
        assert!(board == now);
        // It is kept, so a copy from before a new start is older too.
        let kept: Board = serde_json::from_str(&serde_json::to_string(&board).unwrap()).unwrap();
        assert_eq!(kept.revision(), board.revision());
    }
    assert_eq!(board.take(&step, revision), Ok(()));
}

/// An image arrives, an agent draws, or the owner takes something back somewhere else.
#[test]
fn only_the_owner_ends_what_they_write() {
    let mut board = shop();
    board.begin("b1");
    let refused = change_text(&mut board, "b1");
    assert_eq!(refused, ["b1 keeps its text, because the owner is busy with it right now"], "before the first letter");
    let mut typing = Typing::new("b1");
    let step = typing.types(board.drawing(), "4111 11");
    board.edit(&step);
    let other = edit(&mut board, |drawing| {
        drawing.draw_image("photo", "a photo", b"\x89PNG", [40., 40.], [2_000., 0.]).unwrap();
    });
    board.edit(&other.undone());
    change(&mut board, json!({ "boxes": [{ "id": "n", "text": "Van" }] }));
    by(&mut board, Agent::Asked, json!({ "boxes": [{ "id": "b2", "text": "Post" }] }));
    assert!(board.is_written_in() && board.read().contains("b1| Shop\n"), "{}", board.read());
    let settled = board.settled();
    assert!(settled.words("b1") == "Shop" && settled.words("b2") == "Post" && !settled.file().contains("4111"));
    board.end();
    assert!(board.read().contains("b1| 4111 11\n") && board.settled().is_like(board.drawing()));
    // One that is new and has no text yet isn't there for anybody else.
    edit(&mut board, |drawing| drawing.draw_text("t", "", [0., 900.]));
    board.begin("t");
    assert!(board.settled().thing("t").is_none() && board.drawing().thing("t").is_some());
    // When it goes again without a text, the owner didn't clear the board.
    let mut board = Board::default();
    board.begin("t");
    let new = edit(&mut board, |drawing| drawing.draw_text("t", "", [0., 0.]));
    board.edit(&new.undone());
    board.end();
    assert!(board.drawing().is_empty() && !board.is_emptied());
}

#[test]
fn images_can_be_kept_somewhere_else() {
    let mut board = shop();
    edit(&mut board, |drawing| drawing.draw_image("photo", "a photo", b"\x89PNG", [40., 40.], [2_000., 0.]).unwrap());
    let whole = board.drawing().clone();
    let files = board.take_files();
    assert_eq!(files.len(), 1);
    assert_eq!(board.drawing().file_ids().collect::<Vec<_>>(), [files[0].0.as_str()]);
    assert!(!serde_json::to_string(&board).unwrap().contains("base64"));
    let mut again = board.drawing().clone();
    again.add_files(files.into_iter().map(|(_, file)| file));
    assert_eq!(again.file(), whole.file());
}

fn change_text(board: &mut Board, id: &str) -> Vec<String> {
    change(board, json!({ "boxes": [{ "id": id, "text": "Something else" }] })).refused
}

/// The names of an agent are about the board that it saw, whatever has them by now.
#[test]
fn a_second_try_never_touches_what_somebody_else_did_since() {
    let seen = shop();
    let since = |seen: &Board, board: &Board, change: Value| {
        let mut board = board.clone();
        let done = board.change_since(seen, serde_json::from_value(change).unwrap());
        check(board.drawing(), &board.read());
        done.map(|outcome| (board, outcome))
    };
    // Somebody else's new box got the name that the agent has for its own one, and has the text of another one.
    let mut now = seen.clone();
    change(&mut now, json!({ "boxes": [{ "id": "x", "text": "Shed" }, { "id": "y", "text": "Pond" }] }));
    let boxes = json!([{ "id": "b4", "text": "Lamp", "color": "red" }, { "id": "z", "text": "Pond", "color": "red" }]);
    let all = json!({ "boxes": boxes, "arrows": [{ "from": "b1", "to": "b4" }], "remove": ["b5"] });
    let (board, outcome) = since(&seen, &now, all).unwrap();
    assert_eq!(outcome.names, [["b4", "b8"], ["z", "b9"]]);
    assert_eq!(outcome.refused, ["b5 isn't there"]);
    for id in ["b4", "b5"] {
        assert_eq!(board.drawing().thing(id), now.drawing().thing(id), "{id} is as it was");
    }
    assert!(board.drawing().arrow(["b1", "b8"]).is_some());

    // Nothing happens to what somebody changed, and the agent hears what is different.
    let mut now = seen.clone();
    edit(&mut now, |drawing| drawing.write("b1", "Our shop"));
    edit(&mut now, |drawing| drawing.shift(&ids(["b2"]), [500., 0.]));
    edit(&mut now, |drawing| drawing.delete(&ids(["b3"])));
    edit(&mut now, |drawing| {
        drawing.draw("group", Kind::Group, Rect::new([3_000., 0.], [400., 300.]));
        drawing.write("group", "Office");
    });
    for (change, why) in [
        (json!({ "boxes": [{ "id": "b1", "color": "red" }] }), "b1 says \"Our shop\" now"),
        (
            json!({ "boxes": [{ "id": "x", "text": "Mail server" }] }),
            "Mail server looks different or is somewhere else now",
        ),
        (json!({ "remove": ["b3"] }), "b3 is gone"),
        (json!({ "remove": ["b1>b3"] }), "b1>b3 is gone"),
        (json!({ "boxes": [{ "id": "x", "text": "Lamp", "group": "Office" }] }), "Office is there now"),
    ] {
        assert_eq!(since(&seen, &now, change).map(|_| ()).unwrap_err(), [why]);
    }
    let mut now = seen.clone();
    edit(&mut now, |drawing| drawing.connect("new", ["b2", "b3"]));
    let arrows = json!({ "arrows": [{ "from": "b2", "to": "b3", "text": "mail" }] });
    assert_eq!(since(&seen, &now, arrows).map(|_| ()).unwrap_err(), ["b2>b3 is there now"]);
    // An arrow doesn't change the boxes that it goes to.
    assert!(since(&seen, &now, json!({ "boxes": [{ "id": "b2", "color": "red" }] })).is_ok());
}

#[test]
fn a_text_on_a_cleared_board_counts_once_it_says_something() {
    let mut board = shop();
    edit(&mut board, |drawing| drawing.delete(&ids(["b1", "b2", "b3"])));
    for text in ["", "Pond"] {
        board.begin("new");
        edit(&mut board, |drawing| drawing.draw_text("new", "", [0., 0.]));
        assert!(board.is_emptied());
        if text.is_empty() {
            edit(&mut board, |drawing| drawing.delete(&ids(["new"])));
        } else {
            let step = Typing::new("new").types(board.drawing(), text);
            board.edit(&step);
        }
        board.end();
        assert_eq!(board.is_emptied(), text.is_empty(), "{text:?}");
    }
}
