//! Files from Excalidraw and whiteboards from before. `files/excalidraw.excalidraw` was made by Excalidraw 0.18.1.

mod common;

use common::{arrows, check, ids, rect, texts};
use serde_json::{Value, json};
use steno_board::{Drawing, Error, Grip, Keys, Kind, Step};

const FILE: &str = include_str!("files/excalidraw.excalidraw");

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.6
}

#[test]
fn a_file_from_excalidraw_comes_back_as_it_was() {
    let drawing = Drawing::open(FILE).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&drawing.file()).unwrap(), serde_json::from_str::<Value>(FILE).unwrap());
    // Also letter by letter, but for the last line.
    assert_eq!(drawing.file(), FILE.trim_end());
    let stored: Drawing = serde_json::from_str(&serde_json::to_string(&drawing).unwrap()).unwrap();
    assert_eq!(stored, drawing);
    assert_eq!(texts(&drawing)[..3], ids(["The shop sends every order to the office", "Office", "Paid?"]));
    assert_eq!(arrows(&drawing)[0], "The shop sends every order to the office > Office: order");
}

#[test]
fn only_a_board_is_a_board() {
    for file in
        ["# Notes", "[]", r#"{"elements": 3}"#, r#"{"elements": [3]}"#, r#"{"elements": [{"id": "a"}, {"id": "a"}]}"#]
    {
        assert_eq!(Drawing::open(file), Err(Error::NotABoard), "{file}");
    }
    assert!(Drawing::open("").unwrap().is_empty());
    let new: Value = serde_json::from_str(&Drawing::default().file()).unwrap();
    assert_eq!((&new["type"], &new["version"], &new["elements"]), (&json!("excalidraw"), &json!(2), &json!([])));
}

/// Moving something away and back gives the same file, so Steno puts texts and arrows where Excalidraw has them.
#[test]
fn things_from_excalidraw_stay_what_they_are_when_they_move() {
    let start = Drawing::open(FILE).unwrap();
    let mut drawing = start.clone();
    drawing.shift(&ids(["shop"]), [50., -30.]);
    check(&drawing, "moved");
    drawing.shift(&ids(["shop"]), [-50., 30.]);
    for old in start.things() {
        let (old, new) = (old, drawing.thing(old.id()).unwrap());
        let is_in_place = [old.rect().x, old.rect().y, old.rect().right, old.rect().bottom]
            .into_iter()
            .zip([new.rect().x, new.rect().y, new.rect().right, new.rect().bottom])
            .all(|(old, new)| near(old, new));
        // Excalidraw led this one before it knew where it ends.
        let is_arrow = old.kind() == Kind::Arrow
            || old.holder().is_some_and(|holder| start.arrows("shop").any(|arrow| arrow.id() == holder));
        assert!(is_in_place || is_arrow, "{:?} and {:?}", old, new);
        if !is_arrow {
            assert_eq!(old.get("text"), new.get("text"));
        }
    }
    // What nobody touched is exactly as it was.
    for id in ["roof", "note", "photo", "pen", "room", "desk", "chair"] {
        assert_eq!(start.thing(id), drawing.thing(id));
    }
}

/// Excalidraw breaks lines in its own font. Steno breaks them at the same words.
#[test]
fn texts_from_excalidraw_break_at_the_same_words() {
    let drawing = Drawing::open(FILE).unwrap();
    for id in ["shop", "office", "paid", "order"] {
        let old = drawing.label(id).unwrap();
        let mut drawing = drawing.clone();
        drawing.write(id, "Another text");
        drawing.write(id, old.get("originalText").unwrap().as_str().unwrap());
        let new = drawing.label(id).unwrap();
        assert_eq!(old.get("text"), new.get("text"), "{id}");
        let [old, new] = [old.rect().size(), new.rect().size()];
        assert!(old[1] == new[1] && (old[0] - new[0]).abs() < old[0] * 0.04, "{id}: {old:?} and {new:?}");
    }
}

#[test]
fn everything_on_it_can_be_changed_and_taken_back() {
    let start = Drawing::open(FILE).unwrap();
    let all: Vec<_> =
        start.things().filter(|thing| thing.holder().is_none()).map(|thing| thing.id().to_owned()).collect();
    for id in &all {
        let one = std::slice::from_ref(id);
        let changes: [&dyn Fn(&mut Drawing); 5] = [
            &|drawing| drawing.shift(one, [33., 44.]),
            &|drawing| drawing.turn(one, 0.5),
            &|drawing| drawing.pull(one, Grip::Size([1, 1]), [[0., 0.], [30., 40.]], Keys::default()),
            &|drawing| drawing.write(one[0].as_str(), "Something else"),
            &|drawing| drawing.delete(one),
        ];
        for (at, change) in changes.into_iter().enumerate() {
            let mut changed = start.clone();
            change(&mut changed);
            let step = Step::between(&start, &changed);
            let mut drawing = start.clone();
            step.apply(&mut drawing);
            assert!(drawing.is_like(&changed), "{id}, {at}");
            step.undone().apply(&mut drawing);
            assert!(drawing.is_like(&start), "{id}, {at}: {}", drawing.file());
        }
    }
}

#[test]
fn a_whiteboard_from_before_becomes_a_board() {
    let node = |id: &str, text: &str, [x, y]: [i64; 2]| json!({ "id": id, "type": "text", "text": text, "x": x, "y": y, "width": 260, "height": 60 });
    let group =
        json!({ "id": "g", "type": "group", "label": "Store", "x": -30, "y": -30, "width": 320, "height": 260 });
    let mut red = node("a", "Till", [0, 0]);
    red["color"] = "1".into();
    let canvas = json!({
        "nodes": [group, red, node("b", "Receipt printer", [0, 140]), node("c", "Accounting", [480, 140])],
        "edges": [
            { "id": "e", "fromNode": "a", "fromSide": "bottom", "toNode": "b", "toSide": "top", "label": "receipts" },
            { "id": "f", "fromNode": "a", "toNode": "c" },
        ],
    });
    let drawing = Drawing::from_canvas(&canvas.to_string()).unwrap();
    check(&drawing, "from a canvas");
    assert_eq!(texts(&drawing), ["Till", "Receipt printer", "Accounting", "Store"]);
    assert_eq!(arrows(&drawing), ["Till > Receipt printer: receipts", "Till > Accounting"]);
    let [a, b] = ["a", "b"].map(|id| rect(&drawing, id));
    assert_eq!(([a.x, a.y, a.right, a.bottom], [b.x, b.y]), ([0., 0., 260., 60.], [0., 140.]));
    let members: Vec<_> =
        drawing.members("g").filter(|thing| thing.holder().is_none()).map(|thing| thing.id()).collect();
    assert_eq!((members, drawing.thing("a").unwrap().is_filled()), (vec!["a", "b"], true));
    for broken in ["no", "[]", "{\"nodes\": 7}", "{\"nodes\": [{\"text\": \"without an id\"}]}"] {
        assert_eq!(Drawing::from_canvas(broken), Err(Error::NotABoard), "{broken}");
    }
}

#[test]
fn a_picture_shows_everything_and_only_what_was_asked_for() {
    let drawing = Drawing::open(FILE).unwrap();
    let all = drawing.picture(&[]);
    for text in ["The shop sends", "Office", "Paid?", "Closed on", "The room", "<ellipse", "<path", "rotate("] {
        assert!(all.contains(text), "{text}");
    }
    let some = drawing.picture(&ids(["shop", "office"]));
    assert!(some.contains("Office") && some.contains(">order<") && !some.contains("Paid?") && some.len() < all.len());
    let mut drawing = Drawing::default();
    drawing.draw_text("a", "<script>\"&", [0., 0.]);
    assert!(drawing.picture(&[]).contains("&lt;script&gt;&quot;&amp;"));
    assert!(Drawing::default().picture(&[]).starts_with("<svg"));
}
