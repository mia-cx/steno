//! What a model sees of a drawing board during a Call, and what its answers do there. The rules of the board itself are tested
//! in `steno-board`.

use serde_json::{Value, json};
use steno_board::{Change, Kind, Rect, Step};
use steno_core::{
    transcript::{SourceId, TurnId},
    word_lists::WordLists,
};
use steno_notes::{Call, Error, Notes, OldWhiteboard, Request, Said, Sketch};

const TALK: [&str; 3] = [
    "The shop sends every order to the mail server and to the stock list.",
    "No wait, the shop doesn't send it to the stock list. The office does that.",
    "And the office is in the old building.",
];

fn turns<'a>(texts: &[&'a str]) -> Vec<Said<'a>> {
    let turn = |(number, text): (usize, &&'a str)| Said {
        turn: TurnId { source: SourceId(0), number: number as u32 },
        start: number as u64,
        speaker: "Ann",
        text,
    };
    texts.iter().enumerate().map(turn).collect()
}

fn next(sketch: &Sketch, turns: &[Said]) -> Option<Request> {
    let lists = WordLists { dictionary: vec!["DuckDB".into()], ..WordLists::default() };
    sketch.next(&Call { turns, lists: &lists, language: Some("English"), room: 4096 }, &Notes::default())
}

fn answer(boxes: Value, arrows: Value, remove: &[&str]) -> String {
    json!({ "boxes": boxes, "arrows": arrows, "remove": remove }).to_string()
}

fn a_box(id: &str, text: &str, group: &str) -> Value {
    json!({ "id": id, "text": text, "group": group })
}

fn an_arrow(from: &str, to: &str, text: &str) -> Value {
    json!({ "from": from, "to": to, "text": text })
}

/// The board of the first turn: a shop with two arrows.
fn shop() -> Sketch {
    let mut sketch = Sketch::new("how an order goes");
    let request = next(&sketch, &turns(&TALK[..1])).unwrap();
    let boxes = json!([a_box("a", "Shop", ""), a_box("b", "Mail server", ""), a_box("c", "Stock list", "")]);
    let arrows = json!([an_arrow("a", "b", "order"), an_arrow("a", "c", "")]);
    sketch.take(&request, &answer(boxes, arrows, &[])).unwrap();
    sketch
}

/// What the owner does.
fn edit(sketch: &mut Sketch, edit: impl FnOnce(&mut steno_board::Drawing)) {
    let mut new = sketch.board().drawing().clone();
    edit(&mut new);
    let step = Step::between(sketch.board().drawing(), &new);
    sketch.edit(&step);
}

#[test]
fn a_model_sees_numbers_and_changes_the_board_with_them() {
    let mut sketch = shop();
    let before = sketch.board().clone();
    let request = next(&sketch, &turns(&TALK)).unwrap();
    assert!(request.text.contains("how an order goes") && request.text.contains("The office does that."));
    let board = "Boxes:\n1| Shop\n2| Mail server\n3| Stock list\nArrows:\n1>2| order\n1>3| \n";
    assert!(request.text.contains(board), "{}", request.text);
    // "b1" is what the board calls the shop. The model can't know that, so it means a new box.
    let boxes = json!([
        a_box("2", "New duckdb server", ""),
        a_box("b1", "Office", "Old building"),
        a_box(" 3 ", "", "Old building")
    ]);
    let arrows = json!([an_arrow("b1", "3", "stock"), an_arrow("b1", "nothing", "")]);
    let step = sketch.take(&request, &answer(boxes, arrows, &["1>3", "9"])).unwrap();
    let read = sketch.board().read();
    for line in [
        "b1| Shop\n",
        "b2| New DuckDB server\n",
        "b3| Stock list (in Old building)\n",
        "| Office (in Old building)\n",
        "b1>b2| order\n",
        ">b3| stock\n",
    ] {
        assert!(read.contains(line), "{line} isn't in\n{read}");
    }
    assert_eq!(read.lines().count(), 6);
    assert!(next(&sketch, &turns(&TALK)).is_none());

    // The owner takes all of it back at once.
    sketch.edit(&step.undone());
    assert!(sketch.board().drawing().is_like(before.drawing()));
    sketch.read_again();
    let stored: Sketch = serde_json::from_str(&serde_json::to_string(&sketch).unwrap()).unwrap();
    assert!(next(&stored, &turns(&TALK)).unwrap().text.contains("The shop sends every order"));
}

/// Its numbers would be wrong.
#[test]
fn an_answer_about_an_older_board_comes_too_late() {
    let mut sketch = shop();
    let everything = answer(json!([]), json!([]), &["1", "2", "3"]);
    let request = next(&sketch, &turns(&TALK)).unwrap();
    edit(&mut sketch, |drawing| drawing.draw("mine", Kind::Box, Rect::new([600., 0.], [200., 60.])));
    assert_eq!(sketch.take(&request, &everything).err(), Some(Error::Late));
    let request = next(&sketch, &turns(&TALK)).unwrap();
    let asked: Change = serde_json::from_value(json!({ "boxes": [{ "id": "x", "text": "Till" }] })).unwrap();
    assert!(sketch.change(asked).refused.is_empty());
    assert_eq!(sketch.take(&request, &everything).err(), Some(Error::Late));
    assert_eq!(sketch.board().boxes().count(), 5);

    // A broken one changes nothing, and the next request covers less.
    let request = next(&sketch, &turns(&TALK)).unwrap();
    assert_eq!(sketch.take(&request, "").err(), Some(Error::Broken));
    assert!(next(&sketch, &turns(&TALK)).unwrap().text.len() < request.text.len());
}

#[test]
fn a_model_that_draws_by_itself_leaves_the_owner_alone() {
    let mut sketch = shop();
    edit(&mut sketch, |drawing| {
        drawing.write("b2", "Our mail server");
        drawing.delete(&["b3".to_owned()]);
    });
    let request = next(&sketch, &turns(&TALK)).unwrap();
    assert!(
        request.text.contains(
            "The owner took these away. Never bring them back:\n- Stock list\n- Mail server\nBoxes:\n1| Shop\n"
        )
    );
    let boxes = json!([a_box("2", "Mail", ""), a_box("x", "stock list", "")]);
    let step = sketch.take(&request, &answer(boxes, json!([]), &["2"])).unwrap();
    assert!(step.is_empty());

    let all: Vec<_> = sketch.board().boxes().map(|thing| thing.id().to_owned()).collect();
    edit(&mut sketch, |drawing| drawing.delete(&all));
    sketch.read_again();
    assert!(next(&sketch, &turns(&TALK)).is_none(), "the owner cleared it");
}

/// The model gets the boxes that the new part is about, and has no number for the others.
#[test]
fn a_big_board_still_fits() {
    let mut sketch = Sketch::new("everything");
    let request = next(&sketch, &turns(&TALK[..1])).unwrap();
    let group = "a part with a long name ".repeat(3);
    let boxes: Vec<_> =
        (0..200).map(|at| a_box(&format!("n{at}"), &format!("Part {at} of something else"), &group)).collect();
    let boxes = [boxes, vec![a_box("n200", "The old building", "")]].concat();
    let arrows: Vec<_> = (1..=200).map(|at| an_arrow(&format!("n{}", at / 3), &format!("n{at}"), "then")).collect();
    sketch.take(&request, &answer(json!(boxes), json!(arrows), &[])).unwrap();
    let request = next(&sketch, &turns(&TALK)).unwrap();
    let size = request.system.len() + request.text.len();
    assert!(size / 3 + request.max_tokens as usize <= 4096, "{size} bytes");
    assert!(request.text.contains("| The old building\n"));
    let numbers: Vec<_> = (1..=201).map(|number| number.to_string()).collect();
    let is_shown = |number: &&String| request.text.contains(&format!("\n{number}| "));
    let (shown, hidden): (Vec<_>, Vec<_>) = numbers.iter().partition(is_shown);
    assert!(shown.len() > 5 && hidden.len() > 100);
    let ends = request.text.lines().filter_map(|line| line.split_once('|')?.0.split_once('>'));
    assert!(ends.flat_map(|(from, to)| [from, to]).all(|end| shown.iter().any(|number| *number == end)));
    let hidden: Vec<_> = hidden.into_iter().map(String::as_str).collect();
    sketch.take(&request, &answer(json!([]), json!([]), &hidden)).unwrap();
    assert_eq!(sketch.board().boxes().count(), 201);
}

#[test]
fn a_whiteboard_from_before_is_all_the_owners() {
    let turns = turns(&TALK);
    // The owner gave the mail server another text.
    let old = json!({
        "asked": "how an order goes",
        "canvas": {
            "nodes": [
                {
                    "id": "steno-3",
                    "type": "group",
                    "x": -30,
                    "y": -30,
                    "width": 320,
                    "height": 120,
                    "label": "Town"
                },
                {
                    "id": "steno-1",
                    "type": "text",
                    "x": 0,
                    "y": 0,
                    "width": 260,
                    "height": 60,
                    "text": "Shop"
                },
                {
                    "id": "steno-2",
                    "type": "text",
                    "x": 0,
                    "y": 140,
                    "width": 260,
                    "height": 60,
                    "text": "Our mail server"
                }
            ],
            "edges": [
                {
                    "id": "steno-5",
                    "fromNode": "steno-1",
                    "toNode": "steno-2",
                    "label": "order",
                    "fromSide": "bottom",
                    "toSide": "top"
                }
            ]
        },
        "owned": {
            "steno-2": "Mail server"
        },
        "put": {},
        "gone": {},
        "typing": null,
        "removed": [
            "Mail server"
        ],
        "cut": [],
        "is_emptied": false,
        "id_count": 5,
        "reader": {
            "position": {
                "0": [
                    0,
                    1
                ]
            },
            "round": 2,
            "limit": null
        }
    });
    let old: OldWhiteboard = serde_json::from_value(old).unwrap();

    let sketch = Sketch::from_old(old).unwrap();
    let read = sketch.board().read();
    assert!(
        read.contains("Shop (in Town)") && read.contains("Our mail server") && read.ends_with("| order\n"),
        "{read}"
    );
    // Nobody knows any more what the owner had thrown away, so no model draws on it by itself. An agent can when it is asked.
    assert!(next(&sketch, &turns).is_none());
    let mut again: Sketch = serde_json::from_str(&serde_json::to_string(&sketch).unwrap()).unwrap();
    again.read_again();
    assert!(next(&again, &turns).is_none());
    let change = json!({ "boxes": [{ "id": "steno-1", "text": "Store" }] });
    assert_eq!(
        again.change(serde_json::from_value(change).unwrap()).of_owner,
        ["the text of steno-1 was the owner's choice"]
    );
    // One that is damaged is no empty board.
    let broken = json!({ "asked": "a plan", "canvas": { "nodes": 7 } });
    assert!(Sketch::from_old(serde_json::from_value(broken).unwrap()).is_err());
}

#[test]
fn a_model_reads_only_the_name_of_an_image() {
    let mut sketch = shop();
    edit(&mut sketch, |drawing| {
        drawing.draw_image("photo", "the old shop.png", b"\x89PNG and more", [400., 300.], [900., 0.]).unwrap();
    });
    let request = next(&sketch, &turns(&TALK)).unwrap();
    assert!(request.text.contains("4| the old shop.png\n"), "{}", request.text);
    assert!(!request.text.contains("base64") && !request.text.contains("iVBO"));
}
