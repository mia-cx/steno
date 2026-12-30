//! Whiteboards from a Call, with made-up answers in place of a model.

mod common;

use std::collections::HashSet;

use common::Random;
use serde_json::{Value, json};
use steno_core::{
    transcript::{SourceId, TurnId},
    word_lists::WordLists,
};
use steno_notes::{Call, Error, Notes, Said, Whiteboard};

const LISTS: &WordLists = &WordLists { dictionary: Vec::new(), corrections: Vec::new(), replacements: Vec::new() };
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

fn call<'a>(turns: &'a [Said<'a>]) -> Call<'a> {
    Call { turns, lists: LISTS, language: Some("English"), room: 4096 }
}

/// `id: text` or `id: text (group)`, `from>to: text`, and what goes.
fn answer(boxes: &[&str], arrows: &[&str], remove: &[&str]) -> String {
    let of_box = |line: &&str| {
        let (id, text) = line.split_once(": ").unwrap();
        let (text, group) = text.split_once(" (").unwrap_or((text, ""));
        json!({ "id": id, "text": text, "group": group.trim_end_matches(')') })
    };
    let of_arrow = |line: &&str| {
        let (ends, text) = line.split_once(':').unwrap();
        let (from, to) = ends.split_once('>').unwrap();
        json!({ "from": from, "to": to, "text": text.trim() })
    };
    let boxes: Value = boxes.iter().map(of_box).collect();
    let arrows: Value = arrows.iter().map(of_arrow).collect();
    json!({ "boxes": boxes, "arrows": arrows, "remove": remove }).to_string()
}

fn canvas(board: &Whiteboard) -> Value {
    serde_json::from_str(&board.canvas()).unwrap()
}

/// The board of the first turn: a shop with two arrows.
fn shop(turns: &[Said]) -> Whiteboard {
    let mut board = Whiteboard::new("how an order goes");
    let request = board.next(&call(&turns[..1]), &Notes::default()).unwrap();
    let boxes = ["a: Shop", "b: Mail server", "c: Stock list"];
    board.take(&request, &answer(&boxes, &["a>b: order", "a>c:"], &[])).unwrap();
    board
}

fn all<'a>(canvas: &'a Value, what: &str) -> &'a [Value] {
    canvas[what].as_array().unwrap()
}

/// The box or group with this text.
fn node<'a>(canvas: &'a Value, text: &str) -> &'a Value {
    let mut nodes = all(canvas, "nodes").iter();
    nodes.find(|node| words(node) == text).unwrap_or_else(|| panic!("no {text} in {canvas:#}"))
}

fn words(node: &Value) -> &str {
    let field = if node["type"] == "group" { "label" } else { "text" };
    node[field].as_str().unwrap_or_default()
}

fn texts(canvas: &Value) -> Vec<&str> {
    all(canvas, "nodes").iter().map(words).collect()
}

/// "Shop > Mail server: order"
fn arrows(canvas: &Value) -> Vec<String> {
    let text = |id: &Value| words(all(canvas, "nodes").iter().find(|node| node["id"] == *id).unwrap());
    let arrow = |edge: &Value| {
        let label = edge["label"].as_str().map(|label| format!(": {label}"));
        format!("{} > {}{}", text(&edge["fromNode"]), text(&edge["toNode"]), label.unwrap_or_default())
    };
    all(canvas, "edges").iter().map(arrow).collect()
}

/// Left, top, right and bottom.
fn rect(node: &Value) -> [i64; 4] {
    let [x, y, width, height] = ["x", "y", "width", "height"].map(|field| node[field].as_i64().unwrap());
    [x, y, x + width, y + height]
}

fn overlap(a: &Value, b: &Value) -> bool {
    let (a, b) = (rect(a), rect(b));
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn is_inside(node: &Value, group: &Value) -> bool {
    let (node, group) = (rect(node), rect(group));
    group[0] <= node[0] && group[1] <= node[1] && node[2] <= group[2] && node[3] <= group[3]
}

/// Checks a file against <https://jsoncanvas.org/spec/1.0/>, and that no new box or group is in the way of another.
fn check(canvas: &Value, before: &Value) {
    let mut ids = HashSet::new();
    let nodes = all(canvas, "nodes");
    for node in nodes {
        assert!(ids.insert(node["id"].as_str().unwrap()), "twice: {node}");
        assert!(rect(node)[0] < rect(node)[2] && rect(node)[1] < rect(node)[3], "{node}");
        let field = match node["type"].as_str().unwrap() {
            "text" => "text",
            "file" => "file",
            "link" => "url",
            "group" => "label",
            other => panic!("{other}"),
        };
        assert!(node[field].is_string(), "{node}");
    }
    for edge in all(canvas, "edges") {
        assert!(ids.contains(edge["fromNode"].as_str().unwrap()) && ids.contains(edge["toNode"].as_str().unwrap()));
        for side in ["fromSide", "toSide"].iter().filter_map(|side| edge.get(side)) {
            assert!(["top", "right", "bottom", "left"].contains(&side.as_str().unwrap()), "{edge}");
        }
        assert!(edge.get("label").is_none_or(Value::is_string), "{edge}");
    }
    for edge in all(canvas, "edges") {
        assert!(ids.insert(edge["id"].as_str().unwrap()), "twice: {edge}");
    }
    let is_new = |node: &&Value| all(before, "nodes").iter().all(|old| old["id"] != node["id"]);
    for new in nodes.iter().filter(is_new) {
        for other in nodes.iter().filter(|other| other["id"] != new["id"] && overlap(other, new)) {
            let is_fine =
                other["type"] == "group" && is_inside(new, other) || new["type"] == "group" && is_inside(other, new);
            assert!(is_fine, "{new} is in the way of {other}");
        }
    }
}

#[test]
fn is_drawn_from_the_request_the_notes_and_the_transcript() {
    let (turns, mut notes) = (turns(&TALK), Notes::default());
    notes.add(steno_notes::Kind::Question, "Who pays the mail server?");
    let board = Whiteboard::new("how an order goes");
    let request = board.next(&call(&turns), &notes).unwrap();
    for words in ["how an order goes", "Who pays the mail server?", "sends every order"] {
        assert!(request.text.contains(words), "{words}");
    }
    let canvas = canvas(&shop(&turns));
    assert_eq!(arrows(&canvas), ["Shop > Mail server: order", "Shop > Stock list"]);
    check(&canvas, &json!({ "nodes": [] }));
    // It reads from top to bottom.
    let [shop, mail, stock] = ["Shop", "Mail server", "Stock list"].map(|text| rect(node(&canvas, text)));
    assert!(shop[3] < mail[1] && mail[1] == stock[1]);
    assert_eq!(canvas, self::canvas(&self::shop(&turns)), "the same every time");
}

#[test]
fn a_board_follows_people_who_change_their_minds() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = shop(&turns);
    let before = canvas(&board);
    let request = board.next(&call(&turns), &notes).unwrap();
    assert!(request.text.contains("1| Shop\n2| Mail server\n3| Stock list\nArrows:\n1>2| order\n1>3| \n"));
    let changes = answer(&["2: New mail server", "x: Office"], &["x>3: stock", "1>x:"], &["1>3"]);
    board.take(&request, &changes).unwrap();
    let after = canvas(&board);
    assert_eq!(arrows(&after), ["Shop > New mail server: order", "Office > Stock list: stock", "Shop > Office"]);
    // Nothing jumps, and a box keeps its identity.
    for (old, new) in all(&before, "nodes").iter().zip(all(&after, "nodes")) {
        assert_eq!((&old["id"], rect(old)), (&new["id"], rect(new)));
    }
    check(&after, &before);
    assert!(board.next(&call(&turns), &notes).is_none());

    // The last pass reads all of it again, and a box takes its arrows with it.
    board.read_again();
    let request = board.next(&call(&turns), &notes).unwrap();
    board.take(&request, &answer(&["2: Mail"], &[], &["4", "2"])).unwrap();
    assert_eq!(texts(&canvas(&board)), ["Shop", "Mail", "Stock list"]);
    assert_eq!(arrows(&canvas(&board)), ["Shop > Mail: order"]);
}

#[test]
fn a_group_holds_its_boxes_and_grows_with_them() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = Whiteboard::new("the plan");
    let request = board.next(&call(&turns[..1]), &notes).unwrap();
    let boxes = ["a: Shop", "b: Desk (Office)", "c: Mail server", "d: Printer (Office)"];
    board.take(&request, &answer(&boxes, &["a>b:", "b>c:", "c>d:"], &[])).unwrap();
    let before = canvas(&board);
    check(&before, &json!({ "nodes": [] }));
    let holds = |canvas: &Value, text: &str| is_inside(node(canvas, text), node(canvas, "Office"));
    assert_eq!(["Shop", "Desk", "Mail server", "Printer"].map(|text| holds(&before, text)), [false, true, false, true]);

    let request = board.next(&call(&turns[..2]), &notes).unwrap();
    assert!(request.text.contains("Desk (in Office)"));
    board.take(&request, &answer(&["x: Phone (office)", "y: Lamp (office)"], &["1>x:"], &[])).unwrap();
    let after = canvas(&board);
    check(&after, &before);
    assert!(["Desk", "Printer", "Phone", "Lamp"].iter().all(|text| holds(&after, text)), "{after:#}");
    assert!(!holds(&after, "Shop") && !holds(&after, "Mail server"));

    // An empty group goes too.
    let request = board.next(&call(&turns), &notes).unwrap();
    let number = |text: &str| {
        let line = request.text.lines().find(|line| line.contains(&format!("| {text}"))).unwrap();
        line.split_once('|').unwrap().0.to_owned()
    };
    let gone = ["Desk", "Printer", "Phone", "Lamp"].map(number);
    board.take(&request, &answer(&[], &[], &gone.each_ref().map(String::as_str))).unwrap();
    assert_eq!(texts(&canvas(&board)), ["Shop", "Mail server"]);
}

/// People often name the parts only after they talked about what is in them.
#[test]
fn a_box_moves_to_the_part_that_people_give_it_and_not_when_the_owner_put_it_there() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = shop(&turns);
    let mut file = canvas(&board);
    file["nodes"][1]["x"] = json!(-300);
    board.edit(&file.to_string(), None).unwrap();
    let request = board.next(&call(&turns), &notes).unwrap();
    let boxes = ["1: Shop (Town)", "2: Mail server (Town)", "3: Stock (Town)", "x: Desk (Office)"];
    board.take(&request, &answer(&boxes, &["3>x:"], &[])).unwrap();
    let after = canvas(&board);
    check(&after, &file);
    assert_eq!(rect(node(&after, "Mail server")), rect(node(&file, "Mail server")));
    let town = |text: &str| is_inside(node(&after, text), node(&after, "Town"));
    assert_eq!(["Shop", "Stock", "Mail server", "Desk"].map(town), [true, true, false, false]);
    assert_eq!(arrows(&after), ["Shop > Mail server: order", "Shop > Stock", "Stock > Desk"]);
    // It is the same box, and its old group goes when nothing is left in it.
    assert_eq!(node(&after, "Stock")["id"], node(&file, "Stock list")["id"]);
    board.read_again();
    let request = board.next(&call(&turns), &notes).unwrap();
    let number = request.text.lines().find(|line| line.contains("| Desk")).unwrap().split_once('|').unwrap().0;
    board.take(&request, &answer(&[&format!("{number}: Desk (Town)")], &[], &[])).unwrap();
    assert!(is_inside(node(&canvas(&board), "Desk"), node(&canvas(&board), "Town")));
    assert!(!texts(&canvas(&board)).contains(&"Office"));
}

#[test]
fn what_the_owner_did_stays() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = shop(&turns);
    let request = board.next(&call(&turns), &notes).unwrap();
    let mut file = canvas(&board);
    // They move one box, write another anew, delete the third, and add one with an arrow.
    file["nodes"][0]["x"] = json!(-900);
    file["nodes"][1]["text"] = json!("Our mail server");
    file["nodes"].as_array_mut().unwrap().pop();
    file["edges"].as_array_mut().unwrap().pop();
    let mine = json!({ "id": "mine", "type": "text", "text": "Bank", "x": 0, "y": 700, "width": 100, "height": 50 });
    file["nodes"].as_array_mut().unwrap().push(mine);
    let arrow = json!({ "id": "e", "fromNode": file["nodes"][0]["id"], "toNode": "mine" });
    file["edges"].as_array_mut().unwrap().push(arrow);
    board.edit(&file.to_string(), None).unwrap();
    assert_eq!(canvas(&board), file);
    assert_eq!(board.take(&request, &answer(&[], &[], &["1"])), Err(Error::Late), "it was about the old board");

    board.read_again();
    let request = board.next(&call(&turns), &notes).unwrap();
    assert!(request.text.contains("- Stock list\n- Mail server\n"), "{}", request.text);
    let boxes = ["2: Mail", "3: Money", "x: stock list", "y: Mail server", "z: Office"];
    let changes = answer(&boxes, &["1>3: pays", "1>x:", "z>1:"], &["1", "2", "3", "1>3"]);
    board.take(&request, &changes).unwrap();
    let after = canvas(&board);
    assert_eq!(texts(&after), ["Shop", "Our mail server", "Bank", "Office"]);
    assert_eq!(all(&after, "nodes")[..3], all(&file, "nodes")[..]);
    assert_eq!(arrows(&after), ["Shop > Our mail server: order", "Shop > Bank", "Office > Shop"]);
    check(&after, &file);
}

#[test]
fn a_box_is_high_enough_for_every_line() {
    let heights = ["one", "one two", "one\ntwo", "one\n\ntwo\n"].map(Whiteboard::height);
    assert_eq!(heights, [60, 60, 84, 132]);
    let long = "a text that needs more than one line";
    assert_eq!(Whiteboard::height(&format!("{long}\n{long}")), Whiteboard::height(long) * 2 - 36);
}

#[test]
fn an_agent_reads_the_board_without_what_the_owner_took_away() {
    let turns = turns(&TALK);
    let mut board = shop(&turns);
    let mut file = canvas(&board);
    file["nodes"].as_array_mut().unwrap().pop();
    file["edges"].as_array_mut().unwrap().pop();
    board.edit(&file.to_string(), None).unwrap();
    assert_eq!(board.text(), "Boxes:\n1| Shop\n2| Mail server\nArrows:\n1>2| order\n");
}

#[test]
fn an_arrow_that_the_owner_deleted_stays_away() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = shop(&turns);
    let mut file = canvas(&board);
    file["edges"].as_array_mut().unwrap().remove(0);
    board.edit(&file.to_string(), None).unwrap();
    let request = board.next(&call(&turns), &notes).unwrap();
    board.take(&request, &answer(&[], &["1>2: order", "2>1: receipt"], &[])).unwrap();
    assert_eq!(arrows(&canvas(&board)), ["Shop > Stock list", "Mail server > Shop: receipt"]);
}

/// The owner deletes something and takes that back.
#[test]
fn what_the_owner_brought_back_is_not_forbidden() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = shop(&turns);
    let before = canvas(&board);
    let mut file = before.clone();
    file["nodes"].as_array_mut().unwrap().pop();
    file["edges"].as_array_mut().unwrap().clear();
    board.edit(&file.to_string(), None).unwrap();
    assert!(board.next(&call(&turns), &notes).unwrap().text.contains("Never bring them back:\n- Stock list"));
    board.edit(&before.to_string(), None).unwrap();
    let request = board.next(&call(&turns), &notes).unwrap();
    assert!(!request.text.contains("Never bring them back"), "{}", request.text);
    board.take(&request, &answer(&["x: Office"], &["1>2: order", "x>3: list"], &["1>2"])).unwrap();
    assert_eq!(canvas(&board)["edges"].as_array().unwrap().len(), 3);
}

#[test]
fn what_the_owner_takes_back_is_the_models_again() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    // Whether a model can still change its text, and take it away.
    let is_the_models = |board: &Whiteboard| {
        [answer(&["2: Post office"], &[], &[]), answer(&[], &[], &["2"])].map(|answer| {
            let mut board = board.clone();
            let request = board.next(&call(&turns), &notes).unwrap();
            board.take(&request, &answer).unwrap();
            !texts(&canvas(&board)).contains(&"Mail server")
        })
    };
    for (writes, deletes) in [(true, false), (false, true), (true, true)] {
        let mut board = shop(&turns);
        assert_eq!(is_the_models(&board), [true, true]);
        let mut files = vec![canvas(&board)];
        if writes {
            let mut file = files[0].clone();
            file["nodes"][1]["text"] = "Mine".into();
            files.push(file);
        }
        if deletes {
            let mut file = files.last().unwrap().clone();
            file["nodes"].as_array_mut().unwrap().remove(1);
            file["edges"].as_array_mut().unwrap().remove(0);
            files.push(file);
        }
        for file in files.iter().chain(files.iter().rev()) {
            board.edit(&file.to_string(), None).unwrap();
        }
        assert_eq!(is_the_models(&board), [true, true]);
        assert_eq!(canvas(&board), files[0]);
    }
    // One that they moved can get another text, and stays until they move it back.
    let mut board = shop(&turns);
    let before = canvas(&board);
    let mut file = before.clone();
    file["nodes"][1]["x"] = json!(-300);
    file["edges"].as_array_mut().unwrap().clear();
    board.edit(&file.to_string(), None).unwrap();
    assert_eq!(is_the_models(&board), [true, false]);
    board.edit(&before.to_string(), None).unwrap();
    assert_eq!(is_the_models(&board), [true, true]);
}

/// The first digits of a card number look like nothing private, so nobody would hide them from a service.
#[test]
fn what_the_owner_typed_on_the_way_is_never_asked_about_or_kept() {
    const CARD: &str = "4111 1111 1111 1111";
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = shop(&turns);
    let mut requests = Vec::new();
    let mut ask = |board: &Whiteboard| requests.push(board.next(&call(&turns), &notes).unwrap().text);
    let mut type_in = |board: &mut Whiteboard, what: &str, at: usize, field: &str, before: &str| {
        let id = canvas(board)[what][at]["id"].as_str().unwrap().to_owned();
        for end in 1..=CARD.len() {
            let mut file = canvas(board);
            file[what][at][field] = CARD[..end].into();
            board.edit(&file.to_string(), Some([id.clone(), before.into()])).unwrap();
            ask(board);
        }
        // They are done with it.
        board.edit(&board.canvas(), None).unwrap();
    };
    type_in(&mut board, "nodes", 1, "text", "Mail server");
    let last = board.next(&call(&turns), &notes).unwrap().text;
    assert!(last.contains("bring them back:\n- Mail server\n"), "only the text from before: {last}");
    type_in(&mut board, "edges", 0, "label", "order");
    let mut file = canvas(&board);
    file["nodes"].as_array_mut().unwrap().remove(1);
    file["edges"].as_array_mut().unwrap().remove(0);
    board.edit(&file.to_string(), None).unwrap();
    requests.push(board.next(&call(&turns), &notes).unwrap().text);
    let kept = serde_json::to_string(&board).unwrap();
    for text in requests.iter().chain([&last, &kept]) {
        assert!(!text.replace(CARD, "").contains("| 4") && !text.replace(CARD, "").contains("411"), "{text}");
    }
}

#[test]
fn an_arrow_turns_to_a_box_that_the_owner_moved_unless_they_chose_its_sides() {
    let turns = turns(&TALK);
    let sides = |file: &Value| {
        let arrow = &all(file, "edges")[0];
        ["fromSide", "toSide"].map(|side| arrow[side].as_str().unwrap().to_owned())
    };
    let mail = |file: &mut Value, x: i64, y: i64| {
        let node = file["nodes"].as_array_mut().unwrap().iter_mut().find(|node| node["text"] == "Mail server").unwrap();
        (node["x"], node["y"]) = (x.into(), y.into());
    };
    let change = |board: &mut Whiteboard, change: &dyn Fn(&mut Value)| {
        let mut file = canvas(board);
        change(&mut file);
        board.edit(&file.to_string(), None).unwrap();
        canvas(board)
    };
    for writes_on_it in [false, true] {
        let mut board = shop(&turns);
        assert_eq!(sides(&canvas(&board)), ["bottom", "top"]);
        if writes_on_it {
            change(&mut board, &|file| file["edges"][0]["label"] = "every order".into());
        }
        let above = change(&mut board, &|file| mail(file, 0, -900));
        assert_eq!(sides(&above), ["top", "bottom"]);
        let beside = change(&mut board, &|file| mail(file, 900, 0));
        assert_eq!(sides(&beside), ["right", "left"]);
    }
    // They drew this one from a side of their own.
    let mut board = shop(&turns);
    change(&mut board, &|file| {
        let arrow = &mut file["edges"][0];
        (arrow["id"], arrow["fromSide"]) = ("mine".into(), "left".into());
    });
    assert_eq!(sides(&change(&mut board, &|file| mail(file, 0, -900))), ["left", "top"]);
}

/// Each of two offices has a printer. One that is there already is only named again.
#[test]
fn two_new_boxes_with_one_text_in_two_groups_are_two_boxes() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = Whiteboard::new("the offices");
    let request = board.next(&call(&turns[..1]), &notes).unwrap();
    let boxes = ["a: Printer (East)", "b: Printer (West)", "c: printer", "d: Shop"];
    board.take(&request, &answer(&boxes, &["d>a: one", "d>b: two"], &[])).unwrap();
    let before = canvas(&board);
    check(&before, &json!({ "nodes": [] }));
    let holds = |canvas: &Value, group: &str| {
        let is_printer = |node: &&Value| words(node) == "Printer" && is_inside(node, self::node(canvas, group));
        all(canvas, "nodes").iter().filter(is_printer).map(|node| node["id"].clone()).collect::<Vec<_>>()
    };
    let [east, west] = ["East", "West"].map(|group| holds(&before, group));
    assert_eq!((east.len(), west.len(), texts(&before).len()), (1, 1, 5));
    let to: Vec<_> = all(&before, "edges").iter().map(|edge| edge["toNode"].clone()).collect();
    assert_eq!(to, [east[0].clone(), west[0].clone()]);

    let request = board.next(&call(&turns), &notes).unwrap();
    board.take(&request, &answer(&["x: Printer (West)", "y: Printer", "z: Desk"], &["z>x:"], &[])).unwrap();
    let after = canvas(&board);
    assert_eq!((holds(&after, "East"), holds(&after, "West"), texts(&after).len()), (east, west.clone(), 6));
    assert_eq!(all(&after, "edges")[2]["toNode"], west[0]);
}

#[test]
fn a_group_that_the_owner_deleted_stays_away() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = Whiteboard::new("the shop");
    let request = board.next(&call(&turns[..1]), &notes).unwrap();
    board.take(&request, &answer(&["a: Shop (Town)"], &[], &[])).unwrap();
    let mut file = canvas(&board);
    file["nodes"].as_array_mut().unwrap().retain(|node| node["type"] != "group");
    board.edit(&file.to_string(), None).unwrap();
    let request = board.next(&call(&turns), &notes).unwrap();
    board.take(&request, &answer(&["1: Shop (Town)", "x: Desk (town)"], &[], &[])).unwrap();
    assert_eq!(texts(&canvas(&board)), ["Shop", "Desk"]);
}

#[test]
fn a_broken_answer_changes_nothing_and_an_emptied_board_stays_empty() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = Whiteboard::new("the shop");
    // Before anything is there, there is nothing to empty. A box without a word is nothing.
    let nothing = r#"{"nodes": [], "edges": []}"#;
    let blank = json!({ "id": "a", "type": "text", "text": " ", "x": 0, "y": 0, "width": 260, "height": 60 });
    for file in [nothing.to_owned(), json!({ "nodes": [blank], "edges": [] }).to_string(), nothing.to_owned()] {
        board.edit(&file, None).unwrap();
    }
    let request = board.next(&call(&turns), &notes).unwrap();
    assert_eq!(board.take(&request, ""), Err(Error::Broken));
    let shorter = board.next(&call(&turns), &notes).unwrap();
    assert!(shorter.text.len() < request.text.len());
    assert_eq!(board.take(&request, &answer(&["a: Shop"], &[], &[])), Err(Error::Late));
    board.take(&shorter, &answer(&["a: Shop"], &["a>a:", "a>q:"], &["9", "a>9", ""])).unwrap();
    let mut board: Whiteboard = serde_json::from_str(&serde_json::to_string(&board).unwrap()).unwrap();
    assert_eq!((texts(&canvas(&board)), arrows(&canvas(&board)).len()), (vec!["Shop"], 0));

    board.edit(r#"{"nodes": [], "edges": []}"#, None).unwrap();
    board.read_again();
    assert!(board.next(&call(&turns), &notes).is_none());
}

/// The model gets the boxes that the new part is about, and can only change those.
#[test]
fn a_big_board_still_fits() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = Whiteboard::new("everything");
    let request = board.next(&call(&turns[..1]), &notes).unwrap();
    let boxes: Vec<_> = (0..400).map(|number| format!("n{number}: Part {number} of something else")).collect();
    let mut boxes: Vec<_> = boxes.iter().map(String::as_str).collect();
    boxes[399] = "n399: The old building";
    let arrows: Vec<_> = (1..400).map(|number| format!("n{}>n{number}: then", number / 3)).collect();
    board.take(&request, &answer(&boxes, &arrows.iter().map(String::as_str).collect::<Vec<_>>(), &[])).unwrap();
    let before = canvas(&board);
    check(&before, &json!({ "nodes": [] }));
    let request = board.next(&call(&turns), &notes).unwrap();
    let size = request.system.len() + request.text.len();
    assert!(size / 3 + request.max_tokens as usize <= 4096, "{size} bytes");
    let is_shown = |at: &usize| request.text.contains(&format!("\n{}| ", at + 1));
    let hidden = (0..400).find(|at| !is_shown(at)).unwrap();
    let building = all(&before, "nodes").iter().position(|node| words(node) == "The old building").unwrap();
    assert!(is_shown(&building));
    let [hidden, building] = [hidden, building].map(|at| (at + 1).to_string());
    board.take(&request, &answer(&[], &[], &[&hidden, &building])).unwrap();
    assert_eq!(all(&canvas(&board), "nodes").len(), 399);
}

/// They begin with an empty field, and an empty box isn't worth a place in a request.
#[test]
fn a_box_stays_in_the_request_while_the_owner_types_in_it() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = Whiteboard::new("everything");
    let request = board.next(&call(&turns[..1]), &notes).unwrap();
    let boxes: Vec<_> = (0..400).map(|number| format!("n{number}: Part {number} of something else")).collect();
    let mut boxes: Vec<_> = boxes.iter().map(String::as_str).collect();
    boxes[200] = "n200: The old building";
    board.take(&request, &answer(&boxes, &[], &[])).unwrap();
    let mut file = canvas(&board);
    let building =
        file["nodes"].as_array_mut().unwrap().iter_mut().find(|node| words(node) == "The old building").unwrap();
    building["text"] = "".into();
    let id = building["id"].as_str().unwrap().to_owned();
    board.edit(&file.to_string(), Some([id, "The old building".into()])).unwrap();
    let request = board.next(&call(&turns), &notes).unwrap();
    assert!(request.text.contains("| The old building\n"), "{}", request.text);
}

/// The name of a group stands behind each of its boxes, so fewer of them fit than their texts alone say.
#[test]
fn a_box_that_was_not_shown_has_no_number() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let mut board = Whiteboard::new("everything");
    let request = board.next(&call(&turns[..1]), &notes).unwrap();
    let group = "a part with a long name ".repeat(5);
    let boxes: Vec<_> = (0..40).map(|number| format!("n{number}: Part {number} ({group})")).collect();
    let arrows: Vec<_> = (1..40).map(|number| format!("n0>n{number}:")).collect();
    let [boxes, arrows] = [&boxes, &arrows].map(|lines| lines.iter().map(String::as_str).collect::<Vec<_>>());
    board.take(&request, &answer(&boxes, &arrows, &[])).unwrap();
    let before = canvas(&board);
    let request = board.next(&call(&turns), &notes).unwrap();
    let is_shown = |number: &str| request.text.contains(&format!("\n{number}| "));
    let ends = request.text.lines().filter_map(|line| line.split_once('|')?.0.split_once('>'));
    let ends: Vec<_> = ends.flat_map(|(from, to)| [from, to]).collect();
    assert!(!ends.is_empty() && ends.iter().all(|end| is_shown(end)), "{}", request.text);
    // The first one is the group.
    let numbers: Vec<_> = (2..=41).map(|number| number.to_string()).collect();
    let hidden: Vec<_> = numbers.iter().map(String::as_str).filter(|number| !is_shown(number)).collect();
    assert!(!hidden.is_empty());
    let change = format!("{}: Something else", hidden[0]);
    board.take(&request, &answer(&[&change], &[], &hidden[1..])).unwrap();
    let after = canvas(&board);
    // It counts as a new box, and nothing that the model didn't see changed.
    assert_eq!(texts(&after)[..41], texts(&before)[..]);
}

/// Whatever a model answers and the owner does in between, what the owner did stays, nothing jumps, and the file is right.
#[test]
fn random_changes_keep_what_the_owner_did() {
    const TEXTS: [&str; 9] = [
        "Shop",
        "Office",
        "Bank",
        "Mail",
        "Stock",
        "A long text that needs more than one line in its box",
        "",
        "Till",
        "Van",
    ];
    const IDS: [&str; 10] = ["1", "2", "3", "4", "5", "a", "b", "c", "d", "17"];
    let (turns, notes) = (turns(&["The shop sends the order."; 40]), Notes::default());
    let (mut taken, mut refused, mut grouped, mut moved) = (0, 0, 0, 0);
    for seed in 0..300 {
        let mut random = Random(seed);
        let mut board = Whiteboard::new("a plan");
        // The ids of what the owner wrote, the texts they threw away, and the arrows.
        let (mut owned, mut removed, mut cut) = (HashSet::new(), HashSet::new(), HashSet::new());
        let mut put = HashSet::new();
        for until in 1..25 {
            let Some(request) = board.next(&call(&turns[..until]), &notes) else { break };
            let before = canvas(&board);
            let boxes: Value = (0..random.below(5))
                .map(|_| json!({ "id": random.one_of(&IDS), "text": random.one_of(&TEXTS), "group": random.one_of(&["", "", "East", "West"]) }))
                .collect();
            let arrows: Value = (0..random.below(5))
                .map(|_| json!({ "from": random.one_of(&IDS), "to": random.one_of(&IDS), "text": random.one_of(&["", "then"]) }))
                .collect();
            let remove: Value =
                (0..random.below(3)).map(|_| random.one_of(&["1", "2", "3", "1>2", "2>3", "x"])).collect();
            let answer = json!({ "boxes": boxes, "arrows": arrows, "remove": remove }).to_string();
            board.take(&request, &answer).unwrap();
            let after = canvas(&board);
            let place = format!("seed {seed}, {until}: {before} became {after} after {answer}");
            check(&after, &before);
            taken += usize::from(before != after);
            grouped += all(&after, "nodes").iter().filter(|node| node["type"] == "group").count();
            for old in all(&before, "nodes") {
                let new = all(&after, "nodes").iter().find(|new| new["id"] == old["id"]);
                let is_owned = owned.contains(old["id"].as_str().unwrap());
                if old["type"] == "group" {
                    assert!(new.map_or(!is_owned, |new| is_inside(old, new) && words(old) == words(new)), "{place}");
                } else if is_owned {
                    assert_eq!(new, Some(old), "{place}");
                } else if let Some(new) = new
                    && rect(old)[..3] != rect(new)[..3]
                {
                    // It only moves into a group, and never when the owner put it there.
                    let groups = all(&after, "nodes").iter().filter(|node| node["type"] == "group");
                    assert!(groups.filter(|group| is_inside(new, group)).count() > 0, "{place}");
                    assert!(!put.contains(old["id"].as_str().unwrap()), "{place}");
                    moved += 1;
                }
            }
            for old in all(&before, "edges").iter().filter(|edge| owned.contains(edge["id"].as_str().unwrap())) {
                assert!(all(&after, "edges").contains(old), "{place}");
            }
            for new in all(&after, "nodes").iter().filter(|node| !owned.contains(node["id"].as_str().unwrap())) {
                // One of two with the same text can still be there.
                let was_there = all(&before, "nodes").iter().any(|old| words(old) == words(new));
                assert!(new["type"] == "group" || was_there || !removed.contains(words(new)), "{place}");
            }
            let ends = |edge: &Value| [&edge["fromNode"], &edge["toNode"]].map(|id| id.as_str().unwrap().to_owned());
            for new in all(&after, "edges").iter().filter(|edge| !owned.contains(edge["id"].as_str().unwrap())) {
                assert!(!cut.contains(&ends(new)), "{place}");
            }

            // The owner does something.
            let mut file = after.clone();
            let [nodes, edges] = ["nodes", "edges"].map(|what| all(&after, what).len());
            if nodes == 0 {
                continue;
            }
            let at = random.below(nodes);
            match random.below(6) {
                0 => {
                    file["nodes"][at]["x"] = json!(random.below(900) as i64 - 450);
                    file["nodes"][at]["y"] = json!(random.below(900) as i64 - 450);
                    if rect(&file["nodes"][at]) != rect(&after["nodes"][at]) {
                        put.insert(file["nodes"][at]["id"].as_str().unwrap().to_owned());
                    }
                }
                1 if file["nodes"][at]["type"] == "text" => {
                    removed.insert(words(&after["nodes"][at]).to_owned());
                    file["nodes"][at]["text"] = json!(format!("Mine {until}"));
                    owned.insert(file["nodes"][at]["id"].as_str().unwrap().to_owned());
                }
                2 if nodes > 1 => {
                    let gone = file["nodes"].as_array_mut().unwrap().remove(at);
                    if gone["type"] == "text" {
                        removed.insert(words(&gone).to_owned());
                    }
                    let edges = file["edges"].as_array_mut().unwrap();
                    edges.retain(|edge| edge["fromNode"] != gone["id"] && edge["toNode"] != gone["id"]);
                }
                3 => {
                    let id = format!("mine-{until}");
                    let (x, y) = (random.below(900) as i64 - 450, random.below(900) as i64 - 450);
                    let new = json!({ "id": id, "type": "text", "text": random.one_of(&TEXTS), "x": x, "y": y, "width": 200, "height": 80 });
                    file["nodes"].as_array_mut().unwrap().push(new);
                    let arrow =
                        json!({ "id": format!("arrow-{until}"), "fromNode": id, "toNode": file["nodes"][at]["id"] });
                    file["edges"].as_array_mut().unwrap().push(arrow);
                    owned.extend([id, format!("arrow-{until}")]);
                }
                4 if edges > 0 => {
                    let gone = file["edges"].as_array_mut().unwrap().remove(random.below(edges));
                    cut.insert(ends(&gone));
                }
                _ => continue,
            }
            refused += usize::from(board.take(&request, &answer) == Err(Error::Late));
            board.edit(&file.to_string(), None).unwrap();
            let now = canvas(&board);
            for (edge, now) in file["edges"].as_array_mut().unwrap().iter_mut().zip(all(&now, "edges")) {
                // One that nobody touched turns to a box that moved.
                if !owned.contains(edge["id"].as_str().unwrap()) {
                    for side in ["fromSide", "toSide"] {
                        edge[side] = now[side].clone();
                    }
                }
            }
            assert_eq!(now, file, "{place}");
        }
    }
    let counts = [taken, refused, grouped, moved];
    assert!(counts.iter().zip([2_500, 1_500, 1_500, 100]).all(|(count, least)| *count > least), "{counts:?}");
}
