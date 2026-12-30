//! Copy, cut and paste, between boards and with Excalidraw.

mod common;

use std::collections::HashSet;

use common::{Random, add_box, arrows, check, ids, rect, texts};
use serde_json::{Value, json};
use steno_board::{Board, Drawing, Error, Grip, Kind, MOST_BYTES, Pen, Point, Rect, Step, Weight};

/// The smallest PNG there is: one black pixel.
const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8,
    0, 0, 0, 0, 0x3a, 0x7e, 0x9b, 0x55, 0, 0, 0, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0, 0, 0, 2, 0,
    1, 0x48, 0xaf, 0xa4, 0x71, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// What Excalidraw 0.18.1 put on the clipboard for the things in `files/excalidraw.excalidraw`: for all of them, and for a part.
fn from_excalidraw(which: &str) -> String {
    let all: Value = serde_json::from_str(include_str!("files/clipboard.json")).unwrap();
    all[which].as_str().unwrap().to_owned()
}

/// A shop and a mail server in a frame, with an arrow, a stroke and a photo, and an arrow to a bank outside.
fn shop() -> Drawing {
    let mut drawing = Drawing::default();
    drawing.draw("g", Kind::Group, Rect::new([-50., -50.], [700., 300.]));
    drawing.write("g", "East");
    add_box(&mut drawing, "shop", "Shop", [0., 0.]);
    add_box(&mut drawing, "mail", "Mail", [400., 0.]);
    add_box(&mut drawing, "bank", "Bank", [0., 600.]);
    drawing.connect("e", ["shop", "mail"]);
    drawing.write("e", "order");
    drawing.connect("f", ["shop", "bank"]);
    let mut pen = Pen::new(Weight::Medium, [200., 100.], None);
    (1..30).for_each(|at| pen.pull([200. + f64::from(at) * 4., 100. + f64::from(at % 7) * 5.], None));
    pen.lift(&mut drawing, "s");
    drawing.draw_image("photo", "the shop.png", PIXEL, [80., 80.], [500., 180.]).unwrap();
    drawing
}

fn all(drawing: &Drawing) -> Vec<String> {
    let all = drawing.things().filter(|thing| thing.holder().is_none());
    all.map(|thing| thing.id().to_owned()).collect()
}

/// Pastes on a copy, and looks whether it is a step that can be taken back, also on a board that was stored meanwhile.
fn paste(drawing: &Drawing, text: &str, at: Point) -> (Drawing, Vec<String>) {
    let mut after = drawing.clone();
    let new = after.paste(text, at, "new").unwrap();
    check(&after, "pasted");
    assert!(new.iter().all(|id| after.thing(id).is_some() && drawing.thing(id).is_none()));
    let step = Step::between(drawing, &after);
    let mut board = Board::with_owners(Drawing::open(&drawing.file()).unwrap(), &[]);
    board.edit(&step);
    assert!(board.drawing().is_like(&after));
    board.edit(&step.clone().undone());
    assert!(board.drawing().is_like(drawing));
    board.edit(&step.undone().undone());
    let pictures = |drawing: &Drawing| {
        let all = drawing.things().filter(|thing| thing.kind() == Kind::Picture);
        all.map(|thing| drawing.image(thing.id())).collect::<Vec<_>>()
    };
    assert_eq!(pictures(board.drawing()), pictures(&after));
    (after, new)
}

#[test]
fn what_excalidraw_copied_comes_whole() {
    let there = Drawing::open(include_str!("files/excalidraw.excalidraw")).unwrap();
    let mut start = Drawing::default();
    add_box(&mut start, "shop", "Mine", [5_000., 0.]);
    let (drawing, new) = paste(&start, &from_excalidraw("all"), [100., 200.]);
    assert_eq!(drawing.things().count(), there.things().count() + 2);
    assert_eq!(arrows(&drawing), arrows(&there));
    assert_eq!(texts(&drawing)[1..], texts(&there));
    let middle = drawing.bounds(&new).unwrap().middle();
    assert!((middle[0] - 100.).abs() < 0.01 && (middle[1] - 200.).abs() < 0.01, "{middle:?}");
    // The frame is selected, and what is in it goes along with that.
    let room = new.iter().find(|id| drawing.thing(id).unwrap().kind() == Kind::Group).unwrap();
    assert_eq!((drawing.members(room).count(), new.len()), (3, 11));
    assert!(drawing.members(room).all(|thing| !new.contains(&thing.id().to_owned())));
    assert_eq!(
        drawing.image(&new[new.iter().position(|id| drawing.image(id).is_some()).unwrap()]).unwrap().0,
        "image/png"
    );
    // Everything looks as it did, in the same order, with the fields that only Excalidraw knows.
    let own =
        ["id", "x", "y", "index", "version", "versionNonce", "updated", "boundElements", "containerId", "frameId"];
    let more = ["groupIds", "startBinding", "endBinding", "fileId", "link"];
    let fields = |file: &str| -> Vec<Value> {
        let file: Value = serde_json::from_str(file).unwrap();
        let mut things = file["elements"].as_array().unwrap().clone();
        things.retain(|thing| thing["x"].as_f64() < Some(4_000.));
        for thing in &mut things {
            thing.as_object_mut().unwrap().retain(|field, _| !own.contains(&&**field) && !more.contains(&&**field));
        }
        things
    };
    let (is, was) = (fields(&drawing.file()), fields(&from_excalidraw("all")));
    assert_eq!(is.len(), was.len());
    for (is, was) in is.iter().zip(&was) {
        let all = was.as_object().unwrap().keys().chain(is.as_object().unwrap().keys());
        // One was locked there. Nobody could press it here, so it isn't any more.
        let other: Vec<_> = all.filter(|field| *field != "locked" && is[*field] != was[*field]).collect();
        assert!(other.is_empty(), "{other:?} of {was}, now {is}");
    }
}

#[test]
fn a_part_of_a_board_lets_go_of_the_rest() {
    let (drawing, new) = paste(&Drawing::default(), &from_excalidraw("part"), [0., 0.]);
    assert_eq!((new.len(), drawing.things().count()), (7, 10));
    assert_eq!(arrows(&drawing).len(), 1);
    assert!(arrows(&drawing)[0].ends_with("> nothing: order"), "{:?}", arrows(&drawing));
    // Excalidraw still says which frame they were in.
    assert!(from_excalidraw("part").contains("\"frameId\":\"room\""));
    assert!(drawing.things().all(|thing| thing.group().is_none()));
}

#[test]
fn things_go_from_one_board_to_another() {
    let start = shop();
    // Copying a frame takes along what is in it, and the arrows between that.
    let text = start.copy(&ids(["g"])).unwrap().unwrap();
    let (drawing, new) = paste(&Drawing::default(), &text, [0., 0.]);
    assert_eq!(arrows(&drawing), ["Shop > Mail: order"]);
    assert_eq!(texts(&drawing), ["East", "Shop", "Mail", "", "the shop.png"]);
    let frame = new.iter().find(|id| drawing.thing(id).unwrap().kind() == Kind::Group).unwrap();
    assert_eq!((rect(&drawing, frame).middle(), new.len()), ([0., 0.], 2));
    let photo = drawing.things().find(|thing| thing.kind() == Kind::Picture).unwrap();
    assert_eq!(drawing.image(photo.id()).unwrap().1, PIXEL);
    // Again on the same board, everything is there twice, and the image is in the file once.
    let (twice, again) = paste(&drawing, &text, [900., 900.]);
    assert_eq!(twice.things().count(), 2 * drawing.things().count());
    assert!(again.iter().all(|id| !new.contains(id)));
    let file: Value = serde_json::from_str(&twice.file()).unwrap();
    assert_eq!(file["files"].as_object().unwrap().len(), 1);
    // Back and forth, nothing gets lost.
    let (back, _) = paste(&Drawing::default(), &drawing.copy(&all(&drawing)).unwrap().unwrap(), [0., 0.]);
    assert_eq!((arrows(&back), texts(&back)), (arrows(&drawing), texts(&drawing)));

    // An arrow that is copied with only one of its boxes keeps that one.
    let (drawing, _) = paste(&Drawing::default(), &start.copy(&ids(["shop", "f"])).unwrap().unwrap(), [0., 0.]);
    assert_eq!(arrows(&drawing), ["Shop > nothing"]);
    // A frame takes what somebody pastes into it.
    let (drawing, new) = paste(&start, &start.copy(&ids(["bank"])).unwrap().unwrap(), [300., 30.]);
    assert_eq!(drawing.thing(&new[0]).unwrap().group(), Some("g"));
    assert_eq!((start.copy(&[]), start.copy(&ids(["nothing"]))), (Ok(None), Ok(None)));
}

#[test]
fn a_cut_takes_away_what_it_copied() {
    let start = shop();
    let mut drawing = start.clone();
    let text = drawing.cut(&ids(["g"])).unwrap().unwrap();
    assert_eq!(start.copy(&ids(["g"])), Ok(Some(text.clone())));
    check(&drawing, "cut");
    assert_eq!((texts(&drawing), drawing.things().count()), (vec!["Bank".to_owned()], 2));
    // The arrow to the bank went too, as when somebody deletes the shop, and undo brings it back.
    let mut undone = drawing.clone();
    Step::between(&start, &drawing).undone().apply(&mut undone);
    assert!(undone.is_like(&start) && arrows(&undone).contains(&"Shop > Bank".to_owned()));
    let (drawing, _) = paste(&drawing, &text, [300., 100.]);
    assert_eq!(arrows(&drawing), ["Shop > Mail: order"]);
    assert_eq!(drawing.clone().cut(&[]), Ok(None));
}

#[test]
fn any_other_text_becomes_a_text() {
    let start = shop();
    let words = |text: &str| {
        let (drawing, new) = paste(&start, text, [2_000., 50.]);
        assert_eq!((new.len(), drawing.things().count()), (1, start.things().count() + 1));
        let place = rect(&drawing, &new[0]);
        assert!((place.middle()[0] - 2_000.).abs() < 0.01 && (place.middle()[1] - 50.).abs() < 0.01, "{place:?}");
        (drawing.words(&new[0]).to_owned(), place.size())
    };
    assert_eq!(words("Call the bank").0, "Call the bank");
    assert_eq!(words("\r\n  one\r\n\ttwo\u{7}\u{0}  \n\n").0, "  one\n    two");
    let (long, [width, height]) = words(&"many words ".repeat(100));
    assert_eq!((long.len(), width), (1_099, 600.));
    assert!(height > 150., "{height}");
    // What only looks like a board is a text too.
    let half = &from_excalidraw("all")[..500];
    for text in ["{}", "{ \"type\": \"excalidraw\" }", "{ \"type\": \"other\", \"elements\": [] }", "[1, 2]", half] {
        assert_eq!(words(text).0, text);
    }
    for blank in ["", " \n\t \r\n", "\u{0}\u{7}", "{\"type\":\"excalidraw/clipboard\",\"elements\":[]}"] {
        let mut drawing = start.clone();
        assert_eq!((drawing.paste(blank, [0., 0.], "new"), &drawing), (Ok(Vec::new()), &start), "{blank:?}");
    }
    assert_eq!(start.clone().paste(&"x".repeat(100_001), [0., 0.], "new"), Err(Error::TooBig));
}

/// A clipboard with these things. Each gets what every thing has.
fn clipboard(things: Value, files: Value) -> String {
    let whole = |thing: &Value| {
        let mut all = json!({ "type": "rectangle", "x": 0, "y": 0, "width": 100, "height": 60, "strokeWidth": 2 });
        all.as_object_mut().unwrap().extend(thing.as_object().unwrap().clone());
        all
    };
    let things: Vec<_> = things.as_array().unwrap().iter().map(whole).collect();
    json!({ "type": "excalidraw/clipboard", "elements": things, "files": files }).to_string()
}

fn image_file(bytes: &[u8], kind: &str) -> Value {
    use base64::{Engine, prelude::BASE64_STANDARD};
    json!({ "id": "f", "mimeType": kind, "dataURL": format!("data:{kind};base64,{}", BASE64_STANDARD.encode(bytes)) })
}

#[test]
fn the_limits_on_images_hold_on_the_clipboard() {
    let photo = json!({ "id": "p", "type": "image", "fileId": "f" });
    let big = [PIXEL, &vec![0; MOST_BYTES]].concat();
    let away = json!({ "id": "f", "mimeType": "image/png", "dataURL": "https://example.com/spy.png" });
    let bad = [
        (image_file(&big, "image/png"), Error::TooBig),
        (image_file(b"<svg onload='x()'/>", "image/svg+xml"), Error::NotAnImage),
        (image_file(b"MZ and more", "image/png"), Error::NotAnImage),
        (away, Error::NotAnImage),
        (json!({ "id": "f", "dataURL": "data:image/png;base64,!!!" }), Error::NotAnImage),
        (json!("f"), Error::NotAnImage),
    ];
    for (file, error) in bad {
        let start = shop();
        let files = json!({ "f": file });
        let mut drawing = start.clone();
        assert_eq!(drawing.paste(&clipboard(json!([photo]), files.clone()), [0., 0.], "new"), Err(error));
        assert_eq!(drawing, start);
        // Beside something else, its place stays empty.
        let (drawing, new) = paste(&start, &clipboard(json!([photo, { "id": "b" }]), files), [0., 0.]);
        assert_eq!((new.len(), drawing.image(&new[0])), (2, None));
        assert!(!drawing.file().contains("example.com") && !drawing.file().contains("svg"));
    }

    // One that says it is another image doesn't take the place of that.
    let start = shop();
    let own: Value = serde_json::from_str(&start.file()).unwrap();
    let id = own["files"].as_object().unwrap().keys().next().unwrap().clone();
    let gif = image_file(b"GIF89a, and not a png", "image/png");
    let text = clipboard(json!([{ "id": "p", "type": "image", "fileId": id }]), json!({ id: gif }));
    let (drawing, new) = paste(&start, &text, [0., 900.]);
    assert_eq!(drawing.image("photo").unwrap().1, PIXEL);
    assert_eq!(drawing.image(&new[0]), Some(("image/gif".into(), b"GIF89a, and not a png".to_vec())));
}

/// Everything holds together, whatever came in: nothing belongs to what isn't there, to itself, or round in circles.
fn holds_together(drawing: &Drawing, told: &str) {
    for thing in drawing.things() {
        let needs: Vec<_> = thing.ends().into_iter().flatten().chain(thing.holder()).collect();
        for need in &needs {
            let there = drawing.thing(need).unwrap_or_else(|| panic!("{} has lost {need}, {told}", thing.id()));
            assert!(there.id() != thing.id() && there.holder().is_none(), "{told}");
            assert!(there.ends() == [None, None] || thing.holder() == Some(there.id()), "{told}");
        }
        assert!(thing.kind() == Kind::Arrow || thing.ends() == [None, None], "{told}");
        assert!(thing.group().is_none_or(|group| drawing.thing(group).unwrap().kind() == Kind::Group), "{told}");
        assert!(!thing.is_locked(), "{told}");
        let bounds = thing.bounds();
        assert!([bounds.x, bounds.y, bounds.right, bounds.bottom].iter().all(|side| side.abs() < 1e8), "{told}");
    }
}

/// The owner goes on with what they pasted, in every way.
fn goes_on(start: &Drawing, pasted: &Drawing, new: &[String], told: &str) {
    holds_together(pasted, told);
    let step = Step::between(start, pasted);
    let mut board = Board::with_owners(Drawing::default(), &[]);
    board.edit(&step);
    holds_together(board.drawing(), told);
    board.edit(&step.undone());
    let mut drawing = pasted.clone();
    assert!(!drawing.picture(new).is_empty());
    drawing.shift(new, [10., 10.]);
    drawing.turn(new, 0.3);
    drawing.pull(new, Grip::Size([1, 1]), [[0., 0.], [30., 20.]], Default::default());
    drawing.corner(new, true);
    drawing.hit([5., 5.], 4.);
    drawing.duplicate(new, [5., 5.], "copy");
    drawing.write(&new[0], "word");
    holds_together(&drawing, told);
    drawing.delete(new);
    assert!(Drawing::open(&drawing.file()).is_ok(), "{told}");
}

#[test]
fn a_trap_can_only_fail() {
    let start = shop();
    let points = json!([[0, 0], [50, 50]]);
    let end = |id: &str| json!({ "elementId": id, "fixedPoint": [0.5, 0.5] });
    let arrow = |id: &str, from: &str, to: &str| json!({ "id": id, "type": "arrow", "points": points, "startBinding": end(from), "endBinding": end(to) });
    // These come in, but not as they wanted.
    let tamed = [
        (
            "two texts in each other",
            json!([
                { "id": "a", "type": "text", "text": "a", "containerId": "b" },
                { "id": "b", "type": "text", "text": "b", "containerId": "a" },
            ]),
        ),
        ("a text in itself", json!([{ "id": "a", "type": "text", "text": "a", "containerId": "a" }])),
        (
            "boxes that need each other",
            json!([
                { "id": "a", "startBinding": end("b"), "containerId": "b" }, { "id": "b", "endBinding": end("a"), "containerId": "a" },
            ]),
        ),
        ("arrows at arrows", json!([arrow("a", "b", "a"), arrow("b", "a", "b")])),
        (
            "frames in each other",
            json!([
                { "id": "a", "type": "frame", "frameId": "b" }, { "id": "b", "type": "frame", "frameId": "a" }, { "id": "c", "frameId": "d" },
            ]),
        ),
        (
            "two texts in one box",
            json!([
                { "id": "a" }, { "id": "b", "type": "text", "text": "b", "containerId": "a" },
                { "id": "c", "type": "text", "text": "c", "containerId": "a" }, arrow("d", "c", "b"),
            ]),
        ),
        (
            "somebody else's names",
            json!([
                { "id": "shop", "locked": true, "version": 1e300, "boundElements": [{ "id": "mail", "type": "arrow" }, 5] },
                arrow("e", "mail", "shop"),
            ]),
        ),
        (
            "a place that is no place",
            json!([
                { "id": "a" },
                { "id": "b", "type": "arrow", "points": points, "startBinding": { "elementId": "a", "fixedPoint": [1e300, "x"] } },
            ]),
        ),
        (
            "fields that are something else",
            json!([
                { "id": "a", "groupIds": "x", "boundElements": {}, "customData": 5, "roundness": [], "fillStyle": "hachure",
                  "backgroundColor": "#fff", "link": "javascript:alert(1)", "strokeColor": "\"/><script>" },
                { "id": "b", "type": "arrow", "points": points, "elbowed": true, "fixedSegments": [5, { "index": 1e18 }] },
                { "id": "c", "type": "image", "scale": "x", "crop": { "x": "y" }, "customData": { "steno": 5 } },
            ]),
        ),
    ];
    for (told, things) in tamed {
        let mut drawing = start.clone();
        let new = drawing
            .paste(&clipboard(things, json!({})), [0., 0.], "new")
            .unwrap_or_else(|error| panic!("{told}: {error}"));
        goes_on(&start, &drawing, &new, told);
        for thing in start.things() {
            assert_eq!(drawing.thing(thing.id()), Some(thing), "{told}");
        }
        let file = drawing.file();
        assert!(!file.contains("javascript:") && !drawing.picture(&[]).contains("<script"), "{told}");
    }
    // These don't.
    let refused = [
        ("the same name twice", json!([{ "id": "a" }, { "id": "a" }])),
        ("no name", json!([{ "x": 5 }])),
        ("far away", json!([{ "id": "a", "x": 1e300 }])),
        ("less than nothing", json!([{ "id": "a", "width": -5 }])),
        ("a word as a number", json!([{ "id": "a", "height": "high" }])),
        ("an arrow without a way", json!([{ "id": "a", "type": "arrow", "points": [[0, 0]] }])),
        ("a line with a hole", json!([{ "id": "a", "type": "line", "points": [[0, 0], null, [5, 5]] }])),
        ("a stroke that goes too far", json!([{ "id": "a", "type": "freedraw", "points": [[0, 0], [1e9, 0]] }])),
        ("huge letters", json!([{ "id": "a", "type": "text", "text": "a", "fontSize": 1e12 }])),
    ];
    for (told, things) in refused {
        let mut drawing = start.clone();
        assert_eq!(drawing.paste(&clipboard(things, json!({})), [0., 0.], "new"), Err(Error::NotABoard), "{told}");
        assert_eq!(drawing, start, "{told}");
    }
    let mut drawing = start.clone();
    assert!(drawing.paste("{\"type\":\"excalidraw/clipboard\",\"elements\":[5]}", [0., 0.], "new").is_err());
    let many: Vec<_> = (0..5_001).map(|at| json!({ "id": at.to_string() })).collect();
    let long = json!([{ "id": "a", "type": "text", "text": "x".repeat(9_000_000) }]);
    for things in [json!(many), long] {
        assert_eq!(drawing.paste(&clipboard(things, json!({})), [0., 0.], "new"), Err(Error::TooBig));
    }
    // So many lists in each other would take all of the memory for calls.
    let deep =
        format!("{{\"type\":\"excalidraw/clipboard\",\"elements\":{}{}}}", "[".repeat(200_000), "]".repeat(200_000));
    assert_eq!(drawing.paste(&deep, [0., 0.], "new"), Err(Error::TooBig));
    assert_eq!(drawing, start);
}

/// Somebody breaks a real clipboard in random places.
#[test]
fn a_broken_clipboard_never_breaks_a_board() {
    let whole: Value = serde_json::from_str(&from_excalidraw("all")).unwrap();
    let names: Vec<String> =
        whole["elements"].as_array().unwrap().iter().map(|thing| thing["id"].as_str().unwrap().to_owned()).collect();
    let start = shop();
    let (mut came, mut failed) = (0, 0);
    let mut random = Random(77);
    for round in 0..1_500 {
        let mut broken = whole.clone();
        let mut told = Vec::new();
        for _ in 0..1 + random.below(4) {
            let things = broken["elements"].as_array_mut().unwrap();
            let count = things.len();
            let thing = things[random.below(count)].as_object_mut().unwrap();
            let fields: Vec<_> = thing.keys().cloned().collect();
            let field = match random.below(3) {
                0 => ["containerId", "frameId", "startBinding", "endBinding", "points", "type"][random.below(6)]
                    .to_owned(),
                _ => random.one_of(&fields).unwrap(),
            };
            let name = random.one_of(&names).unwrap();
            let kinds = ["arrow", "text", "frame", "line", "freedraw", "image", "rectangle", "nothing"];
            let new = match random.below(10) {
                0 => Value::Null,
                1 => json!(name),
                2 => json!({ "elementId": name, "fixedPoint": [0.5, 2] }),
                3 => json!(-1),
                4 => json!(1e300),
                5 => json!([[0, 0], [1e5, -7]]),
                6 => json!(kinds[random.below(8)]),
                7 => json!({}),
                8 => json!(true),
                _ => json!(0),
            };
            // Sometimes it isn't there at all.
            if random.below(4) == 0 {
                told.push(format!("without {field}"));
                thing.remove(&field);
            } else {
                told.push(format!("{field}: {new}"));
                thing.insert(field, new);
            }
        }
        if random.below(6) == 0 {
            let field = ["type", "elements", "files"][random.below(3)];
            told.push(format!("without all {field}"));
            broken.as_object_mut().unwrap().remove(field);
        }
        let told = format!("{round}: {told:?}");
        let mut drawing = start.clone();
        match drawing.paste(&broken.to_string(), [0., 0.], "new") {
            Ok(new) => {
                goes_on(&start, &drawing, &new, &told);
                came += 1;
            }
            Err(_) => {
                assert_eq!(drawing, start, "{told}");
                failed += 1;
            }
        }
    }
    assert!(came > 300 && failed > 300, "{came} and {failed}");
}

/// ⌘D on a frame takes along the arrows in it too.
#[test]
fn a_copy_of_a_frame_has_its_arrows() {
    let mut drawing = shop();
    let new = drawing.duplicate(&ids(["g"]), [0., 1_000.], "copy");
    check(&drawing, "a frame");
    assert_eq!(new.len(), 1);
    assert_eq!(arrows(&drawing), ["Shop > Mail: order", "Shop > Bank", "Shop > Mail: order"]);
    let boxes: HashSet<_> = drawing.members(&new[0]).map(|thing| thing.id()).collect();
    let copy = drawing.things().rfind(|thing| thing.kind() == Kind::Arrow).unwrap();
    assert!(copy.ends().into_iter().flatten().all(|end| boxes.contains(end)));
}

/// Any JSON with something in it that a board has too. The app gets everything that somebody copied anywhere.
fn some_json(random: &mut Random, depth: usize) -> Value {
    let words = ["excalidraw", "excalidraw/clipboard", "type", "elements", "files", "id", "a", ""];
    let word = |random: &mut Random| words[random.below(8)].to_owned();
    match random.below(if depth == 0 { 5 } else { 8 }) {
        0 => Value::Null,
        1 => json!(random.below(2) == 0),
        2 => json!(random.about(1_000)),
        3 | 4 => json!(word(random)),
        5 => (0..random.below(4)).map(|_| some_json(random, depth - 1)).collect(),
        _ => Value::Object((0..random.below(5)).map(|_| (word(random), some_json(random, depth - 1))).collect()),
    }
}

#[test]
fn json_that_is_no_board_is_a_text() {
    let start = shop();
    for text in ["{\"name\": \"excalidraw\"}", "{\"excalidraw\": 1}", "{\"elements\": [], \"a\": \"excalidraw\"}"] {
        let (drawing, new) = paste(&start, text, [0., 0.]);
        assert_eq!((new.len(), drawing.words(&new[0])), (1, text));
    }
    let mut random = Random(5);
    let mut came = 0;
    for round in 0..3_000 {
        let all: serde_json::Map<_, _> = (0..1 + random.below(4))
            .map(|_| {
                let field = ["type", "elements", "files", "excalidraw"][random.below(4)].to_owned();
                (field, some_json(&mut random, 3))
            })
            .collect();
        let text = Value::Object(all).to_string();
        let mut drawing = start.clone();
        match drawing.paste(&text, [0., 0.], "new") {
            Ok(new) if new.is_empty() => assert_eq!(drawing, start, "{round}: {text}"),
            Ok(new) => {
                assert_eq!(drawing.words(&new[0]), text, "{round}");
                came += 1;
            }
            Err(_) => assert_eq!(drawing, start, "{round}: {text}"),
        }
    }
    assert!(came > 2_000, "{came}");
}

#[test]
fn a_copy_of_a_frame_only_takes_arrows_with_both_ends_in_it() {
    let mut start = shop();
    // One to nowhere, and a second frame with an arrow from the first.
    start.draw_line("loose", Kind::Arrow, [[50., 30.], [50., -300.]]);
    assert_eq!(start.thing("loose").unwrap().ends(), [Some("shop"), None]);
    start.draw("h", Kind::Group, Rect::new([1_000., -50.], [300., 300.]));
    add_box(&mut start, "van", "Van", [1_100., 0.]);
    start.connect("x", ["mail", "van"]);
    let copied = |some: &[&str]| {
        let text = start.copy(&ids(some.iter().copied())).unwrap().unwrap();
        let mut twice = start.clone();
        twice.duplicate(&ids(some.iter().copied()), [0., 2_000.], "copy");
        // Only the copies are left then.
        twice.delete(&all(&start));
        let new = arrows(&twice);
        let there = arrows(&paste(&Drawing::default(), &text, [0., 0.]).0);
        assert_eq!(new, there, "{some:?}");
        there
    };
    assert_eq!(copied(&["g"]), ["Shop > Mail: order"]);
    assert_eq!(copied(&["g", "loose"]), ["Shop > Mail: order", "Shop > nothing"]);
    assert_eq!(copied(&["g", "h"]), ["Shop > Mail: order", "Mail > Van"]);
    assert_eq!(copied(&["g", "van"]), ["Shop > Mail: order", "Mail > Van"]);
    assert!(copied(&["shop", "mail"]).is_empty());
}

#[test]
fn nothing_is_cut_that_could_not_be_pasted() {
    let board = |things: Value, files: Value| {
        let file: Value = serde_json::from_str(&clipboard(things, files)).unwrap();
        Drawing::open(&file.to_string()).unwrap()
    };
    let many: Vec<_> = (0..5_001).map(|at| json!({ "id": at.to_string() })).collect();
    let long = json!([{ "id": "a", "type": "text", "text": "x".repeat(9_000_000) }]);
    for start in [board(json!(many), json!({})), board(long, json!({}))] {
        let mut drawing = start.clone();
        assert_eq!(drawing.cut(&all(&start)), Err(Error::TooBig));
        assert_eq!((start.copy(&all(&start)), &drawing), (Err(Error::TooBig), &start));
        // A part of it is no problem.
        assert!(drawing.cut(&all(&start)[1..]).is_ok());
    }
    // A file from Excalidraw can have an image that no clipboard brings here. It can go to Excalidraw.
    let photo = json!([{ "id": "p", "type": "image", "fileId": "f" }, { "id": "b" }]);
    let start = board(photo.clone(), json!({ "f": image_file(b"<svg/>", "image/svg+xml") }));
    let mut drawing = start.clone();
    assert!(start.copy(&all(&start)).unwrap().unwrap().contains("svg"));
    assert_eq!((drawing.cut(&all(&start)), &drawing), (Err(Error::NotAnImage), &start));
    // One that is missing already has nothing to lose.
    let mut drawing = board(photo, json!({}));
    assert!(drawing.cut(&all(&start)).unwrap().is_some() && drawing.is_empty());
}
