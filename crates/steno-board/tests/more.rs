//! Images, snapping and lining things up.

mod common;

use common::{Random, add_box, check, ids, rect};
use serde_json::{Value, json};
use steno_board::{Agent, Align, Board, Change, Drawing, Error, Grip, Keys, Kind, MOST_BYTES, Point, Rect, Snap, Step};

/// The smallest PNG there is: one black pixel.
const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8,
    0, 0, 0, 0, 0x3a, 0x7e, 0x9b, 0x55, 0, 0, 0, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0, 0, 0, 2, 0,
    1, 0x48, 0xaf, 0xa4, 0x71, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn photo() -> Drawing {
    let mut drawing = Drawing::default();
    add_box(&mut drawing, "a", "Shop", [900., 0.]);
    drawing.draw_image("photo", "the old shop.png", PIXEL, [1_600., 1_200.], [0., 0.]).unwrap();
    drawing
}

#[test]
fn an_image_is_a_thing_with_its_bytes_in_the_file() {
    let drawing = photo();
    let place = rect(&drawing, "photo");
    assert_eq!((place.size(), place.middle()), ([480., 360.], [0., 0.]));
    assert_eq!(drawing.image("photo"), Some(("image/png".into(), PIXEL.to_vec())));
    assert!(drawing.image("a").is_none() && drawing.image("nothing").is_none());
    let file: Value = serde_json::from_str(&drawing.file()).unwrap();
    let (id, data) = file["files"].as_object().unwrap().iter().next().unwrap();
    assert_eq!(
        (&json!(id), &data["id"], &data["mimeType"]),
        (&file["elements"][2]["fileId"], &json!(id), &json!("image/png"))
    );
    let opened = Drawing::open(&drawing.file()).unwrap();
    assert_eq!((opened.image("photo"), &opened), (drawing.image("photo"), &drawing));
    // Twice on the board is once in the file, and a small one keeps its size.
    let mut drawing = drawing.clone();
    drawing.draw_image("again", "x", PIXEL, [20., 10.], [0., 900.]).unwrap();
    drawing.duplicate(&ids(["photo"]), [0., 500.], "copy");
    let file: Value = serde_json::from_str(&drawing.file()).unwrap();
    assert_eq!((file["files"].as_object().unwrap().len(), rect(&drawing, "again").size()), (1, [20., 10.]));
    check(&drawing, "images");
}

#[test]
fn what_is_no_image_or_too_big_stays_out() {
    let mut drawing = Drawing::default();
    let mut add = |bytes: &[u8], size| drawing.draw_image("x", "x", bytes, size, [0., 0.]);
    let big = [PIXEL, &vec![0; MOST_BYTES]].concat();
    assert_eq!(add(&big, [10., 10.]), Err(Error::TooBig));
    assert_eq!(add(&big[..MOST_BYTES], [10., 10.]), Ok(()));
    for bytes in [&b"<svg onload='x()'>"[..], b"%PDF-1.7", b"", b"GI"] {
        assert_eq!(add(bytes, [10., 10.]), Err(Error::NotAnImage));
    }
    for size in [[0., 10.], [f64::NAN, 10.], [10., f64::INFINITY], [-5., 5.]] {
        assert_eq!(add(PIXEL, size), Err(Error::NotAnImage));
    }
    for (bytes, kind) in [(&b"\xff\xd8\xff\xe0"[..], "jpeg"), (b"GIF89a", "gif"), (b"RIFF\0\0\0\0WEBPVP8 ", "webp")] {
        drawing.draw_image(kind, kind, bytes, [10., 10.], [0., 0.]).unwrap();
        assert_eq!(drawing.image(kind).unwrap().0, format!("image/{kind}"));
    }
}

#[test]
fn a_step_takes_the_bytes_of_an_image_along() {
    let with = photo();
    let without = {
        let mut drawing = with.clone();
        drawing.delete(&ids(["photo"]));
        drawing
    };
    // Nobody keeps what no image needs.
    let stored = Drawing::open(&without.file()).unwrap();
    assert!(!without.file().contains("base64"));
    let mut board = Board::new(stored.clone());
    let step = Step::between(&without, &with);
    board.edit(&step);
    assert_eq!(board.drawing().image("photo"), with.image("photo"));
    let deleted = Step::between(&with, &without);
    board.edit(&deleted);
    let mut board: Board = serde_json::from_str(&serde_json::to_string(&board).unwrap()).unwrap();
    assert!(board.drawing().image("photo").is_none());
    board.edit(&deleted.undone());
    assert_eq!(board.drawing().image("photo"), with.image("photo"));
    assert!(board.drawing().is_like(&with));
}

/// A model reads a name, and nothing else.
#[test]
fn an_agent_only_reads_the_name_of_an_image() {
    let mut board = Board::with_owners(photo(), &[]);
    assert_eq!(board.read(), "a| Shop\nphoto| the old shop.png, picture\n");
    let boxes = json!([
        { "id": "photo", "text": "The shop in 1990" }, { "id": "photo", "color": "red" }, { "id": "x", "text": "Till" },
    ]);
    let change: Change =
        serde_json::from_value(json!({ "boxes": boxes, "arrows": [{ "from": "x", "to": "photo" }] })).unwrap();
    let outcome = board.change(Agent::ByItself, change);
    assert_eq!(outcome.refused, ["photo is an image, and keeps its colors"]);
    assert!(board.read().contains("photo| The shop in 1990, picture\n") && board.read().contains(">photo| \n"));
    assert_eq!(board.drawing().image("photo").unwrap().1, PIXEL);
    check(board.drawing(), "an arrow to an image");
}

#[test]
fn an_image_shows_in_a_picture_and_turns_inside_out() {
    let mut drawing = photo();
    let one = ids(["photo"]);
    assert!(drawing.picture(&one).contains("href=\"data:image/png;base64,iVBOR"));
    // It keeps its shape, also when only one side is pulled.
    drawing.pull(&one, Grip::Size([1, 0]), [[0., 0.], [240., 0.]], Default::default());
    assert_eq!(rect(&drawing, "photo").size(), [720., 540.]);
    drawing.pull(&one, Grip::Size([1, 1]), [[0., 0.], [-1_440., 540.]], Default::default());
    assert_eq!(drawing.thing("photo").unwrap().get("scale"), Some(&json!([-1, 1])));
    assert!(drawing.picture(&one).contains("scale(-1 1)"));

    // One that is somewhere else is never fetched.
    let mut file: Value = serde_json::from_str(&drawing.file()).unwrap();
    let id = file["elements"][2]["fileId"].as_str().unwrap().to_owned();
    file["files"][&id]["dataURL"] = "https://example.com/spy.png".into();
    let drawing = Drawing::open(&file.to_string()).unwrap();
    assert!(!drawing.picture(&[]).contains("example.com") && drawing.image("photo").is_none());
}

const VIEW: Rect = Rect { x: -1_000., y: -1_000., right: 1_000., bottom: 1_000. };

/// Two boxes of 100 by 60, at 0, 0 and at 300, 200.
fn two() -> Drawing {
    let mut drawing = Drawing::default();
    drawing.draw("a", Kind::Box, Rect::new([0., 0.], [100., 60.]));
    drawing.draw("b", Kind::Box, Rect::new([300., 200.], [100., 60.]));
    drawing
}

#[test]
fn a_move_snaps_to_sides_and_middles_and_says_where() {
    let drawing = two();
    let snap = |by| drawing.snap_shift(&ids(["b"]), by, VIEW, 6.);
    // Left on left and top on top, with a line along both boxes.
    let Snap { by, lines } = snap([-296., -300.]);
    assert_eq!((by, lines), ([-300., -300.], vec![[[0., -100.], [0., 60.]]]));
    let Snap { by, lines } = snap([-150., -203.]);
    assert_eq!((by, lines), ([-150., -200.], vec![[[0., 0.], [250., 0.]]]));
    // Its left side on the middle of the other.
    assert_eq!(snap([-245., -90.]).by, [-250., -90.]);
    assert_eq!(snap([-150., 90.]), Snap { by: [-150., 90.], lines: vec![] });
    // Both at once, and each line counts with how far the other one moved it.
    let both = snap([-303., -197.]);
    assert_eq!((both.by, both.lines[0]), ([-300., -200.], [[0., 0.], [0., 60.]]));
    // Exactly right already, it still shows why.
    assert_eq!(snap([-300., -400.]).lines.len(), 1);

    // Not to itself, to what goes along, or to what nobody sees.
    let mut tied = drawing.clone();
    tied.bundle(&ids(["a", "b"]), "pair");
    assert_eq!(tied.snap_shift(&ids(["b"]), [-3., 2.], VIEW, 6.).lines, Vec::<[Point; 2]>::new());
    let far = Rect::new([200., 100.], [500., 500.]);
    assert_eq!(drawing.snap_shift(&ids(["b"]), [-296., -300.], far, 6.).by, [-296., -300.]);
}

#[test]
fn a_pull_snaps_only_the_side_that_moves() {
    let drawing = two();
    let snap = |grip, by| drawing.snap_pull(&ids(["b"]), grip, by, Keys::default(), VIEW, 6.);
    assert_eq!(snap(Grip::Size([-1, 0]), [-203., -138.]).by, [-200., -138.]);
    assert_eq!(snap(Grip::Size([-1, -1]), [-203., -138.]).by, [-200., -140.]);
    assert_eq!(snap(Grip::Turn, [-203., -138.]).lines.len(), 0);
    let mut turned = drawing.clone();
    turned.turn(&ids(["b"]), 0.3);
    assert_eq!(
        turned.snap_pull(&ids(["b"]), Grip::Size([1, 1]), [-300., -200.], Keys::default(), VIEW, 6.).lines.len(),
        0
    );
    assert_eq!(drawing.snap_point([103., 27.], VIEW, 6.).by, [100., 30.]);
}

#[test]
fn things_line_up_and_spread_evenly() {
    let mut start = Drawing::default();
    for (id, place) in [("a", [0., 0.]), ("b", [150., 90.]), ("c", [600., 40.]), ("d", [900., 300.])] {
        add_box(&mut start, id, id, place);
    }
    start.connect("e", ["a", "b"]);
    let all = ids(["a", "b", "c", "e"]);
    let places = |change: &dyn Fn(&mut Drawing)| {
        let mut drawing = start.clone();
        change(&mut drawing);
        check(&drawing, "in line");
        assert_eq!(rect(&drawing, "d"), rect(&start, "d"));
        let mut again = start.clone();
        let step = Step::between(&start, &drawing);
        step.apply(&mut again);
        step.undone().apply(&mut again);
        assert!(again.is_like(&start));
        ["a", "b", "c"].map(|id| [rect(&drawing, id).x, rect(&drawing, id).y])
    };
    assert_eq!(places(&|drawing| drawing.align(&all, Align::Left)), [[0., 0.], [0., 90.], [0., 40.]]);
    assert_eq!(places(&|drawing| drawing.align(&all, Align::Center)), [[300., 0.], [300., 90.], [300., 40.]]);
    assert_eq!(places(&|drawing| drawing.align(&all, Align::Right)), [[600., 0.], [600., 90.], [600., 40.]]);
    assert_eq!(places(&|drawing| drawing.align(&all, Align::Top)), [[0., 0.], [150., 0.], [600., 0.]]);
    assert_eq!(places(&|drawing| drawing.align(&all, Align::Middle)), [[0., 45.], [150., 45.], [600., 45.]]);
    assert_eq!(places(&|drawing| drawing.align(&all, Align::Bottom)), [[0., 90.], [150., 90.], [600., 90.]]);
    assert_eq!(places(&|drawing| drawing.spread(&all, false)), [[0., 0.], [300., 90.], [600., 40.]]);
    // From top to bottom there is no room for the one in the middle.
    assert_eq!(places(&|drawing| drawing.spread(&all, true)), [[0., 0.], [150., 90.], [600., 40.]]);
    // Two have nothing between them to share, and what goes together stays as it is.
    assert_eq!(places(&|drawing| drawing.spread(&ids(["a", "c"]), false))[2], [600., 40.]);
    let pair = places(&|drawing| {
        drawing.bundle(&ids(["a", "b"]), "pair");
        drawing.align(&ids(["a", "b", "c"]), Align::Bottom);
    });
    assert_eq!(pair, [[0., 0.], [150., 90.], [600., 90.]]);
}

/// The step of a new arrow has the image that it goes to, and somebody can need that.
#[test]
fn an_image_that_comes_back_with_an_arrow_has_its_bytes() {
    let start = photo();
    let mut after = start.clone();
    after.connect("e", ["a", "photo"]);
    let step = Step::between(&start, &after);
    let mut without = start.clone();
    without.delete(&ids(["photo"]));
    let mut now = Drawing::open(&without.file()).unwrap();
    step.apply(&mut now);
    assert_eq!(now.thing("e").unwrap().ends(), [Some("a"), Some("photo")]);
    assert_eq!(now.image("photo"), start.image("photo"));
    assert_eq!(Drawing::open(&now.file()).unwrap().image("photo"), start.image("photo"));
}

#[test]
fn an_arrow_in_a_group_keeps_its_boxes_when_that_lines_up() {
    let mut start = Drawing::default();
    for (id, place) in [("a", [300., 0.]), ("b", [900., 0.]), ("c", [0., 200.]), ("d", [700., 400.])] {
        add_box(&mut start, id, id, place);
    }
    start.connect("e", ["a", "b"]);
    start.bundle(&ids(["a", "e"]), "pair");
    let some = ids(["a", "e", "c", "d"]);
    let ends = |drawing: &Drawing| drawing.thing("e").unwrap().ends().map(|end| end.map(str::to_owned));
    let mut left = start.clone();
    left.align(&some, Align::Left);
    assert_eq!((rect(&left, "a").x, rect(&left, "d").x, ends(&left)), (0., 0., ends(&start)));
    // How far the arrow reaches doesn't count, because it isn't moved itself.
    let mut right = start.clone();
    right.align(&some, Align::Right);
    assert_eq!((rect(&right, "a").right, rect(&right, "c").right, ends(&right)), (800., 800., ends(&start)));
    let mut even = start.clone();
    even.spread(&some, false);
    assert_eq!((rect(&even, "a").x, ends(&even)), (350., ends(&start)));
    assert_eq!(left.snap_shift(&ids(["a", "e"]), [0., -497.], VIEW, 6.).lines.len(), 1);
}

#[test]
fn nothing_moves_twice_when_it_lines_up_with_a_frame() {
    let mut start = Drawing::default();
    start.draw("box", Kind::Box, Rect::new([260., 60.], [100., 60.]));
    start.draw("frame", Kind::Group, Rect::new([0., 0.], [200., 200.]));
    start.draw("in", Kind::Box, Rect::new([20., 20.], [60., 40.]));
    for order in [["box", "frame"], ["frame", "box"]] {
        let mut drawing = start.clone();
        drawing.align(&ids(order), Align::Center);
        assert_eq!(["box", "frame"].map(|id| rect(&drawing, id).middle()[0]), [180., 180.], "{order:?}");
        assert_eq!((rect(&drawing, "in").x, drawing.thing("box").unwrap().group()), (100., Some("frame")));
        check(&drawing, "a frame");
    }
}

#[test]
fn what_lies_over_each_other_stays_when_there_is_no_room() {
    let places = |all: [(f64, f64); 3]| {
        let mut drawing = Drawing::default();
        for (id, (x, width)) in ["a", "b", "c"].into_iter().zip(all) {
            drawing.draw(id, Kind::Box, Rect::new([x, 0.], [width, 60.]));
        }
        drawing.spread(&ids(["a", "b", "c"]), false);
        ["a", "b", "c"].map(|id| rect(&drawing, id).x)
    };
    assert_eq!(places([(0., 1_000.), (100., 20.), (200., 20.)]), [0., 100., 200.]);
    // The one in the middle reaches out on the left, and still the outer two are those with the outer middles.
    assert_eq!(places([(100., 20.), (0., 300.), (500., 20.)]), [100., 160., 500.]);
}

#[test]
fn a_photo_snaps_with_one_side_and_keeps_its_shape() {
    let mut drawing = Drawing::default();
    drawing.draw_image("photo", "x", PIXEL, [100., 100.], [50., 50.]).unwrap();
    drawing.draw("wide", Kind::Box, Rect::new([143., 400.], [300., 60.]));
    let one = ids(["photo"]);
    let corner = Grip::Size([1, 1]);
    // The hand is at 120, 140, so the photo is 140 by 140 there.
    let snap = drawing.snap_pull(&one, corner, [20., 40.], Keys::default(), VIEW, 6.);
    assert_eq!(snap.lines, [[[143., 0.], [143., 460.]]]);
    drawing.pull(&one, corner, [[0., 0.], snap.by], Keys::default());
    assert_eq!(rect(&drawing, "photo").size(), [143., 143.]);
}

/// Whatever somebody pulls, each line that shows runs along a side of what comes out.
#[test]
fn the_lines_are_where_the_sides_end_up() {
    let mut random = Random(9);
    let mut count = 0;
    for round in 0..600 {
        let mut drawing = Drawing::default();
        for at in 0..8 {
            let place = [random.about(400), random.about(400)];
            let size = [40. + random.below(200) as f64, 40. + random.below(200) as f64];
            drawing.draw(&format!("b{at}"), Kind::Box, Rect::new(place, size));
        }
        let size = [20. + random.below(200) as f64, 20. + random.below(200) as f64];
        drawing.draw_image("photo", "x", PIXEL, size, [0., 0.]).unwrap();
        let id = ids([random.one_of(&["photo", "b0"]).unwrap()]);
        let keys = Keys { keeps_shape: random.below(2) == 0, from_middle: random.below(3) == 0 };
        let sides = [random.below(3) as i8 - 1, random.below(3) as i8 - 1];
        let by = [random.about(60), random.about(60)];
        let snap = drawing.snap_pull(&id, Grip::Size(sides), by, keys, VIEW, 6.);
        drawing.pull(&id, Grip::Size(sides), [[0., 0.], snap.by], keys);
        let is = rect(&drawing, &id[0]);
        let is_fixed = keys.keeps_shape || id[0] == "photo";
        assert!(!is_fixed || snap.lines.len() < 2, "{round}: {snap:?}");
        for [from, to] in snap.lines {
            let axis = usize::from(from[1] == to[1]);
            let all = [[is.x, is.right], [is.y, is.bottom]];
            let is_there = all[axis].iter().any(|side| (side - from[axis]).abs() < 1e-3);
            let reaches = from[1 - axis] <= all[1 - axis][0] + 1e-3 && to[1 - axis] >= all[1 - axis][1] - 1e-3;
            assert!(is_there && reaches, "{round}: {from:?} {to:?} of {sides:?} {keys:?}, {is:?}");
            count += 1;
        }
    }
    assert!(count > 150, "{count}");
}

#[test]
fn flat_lines_survive_a_resize_beside_a_guide() {
    let mut drawing = Drawing::default();
    drawing.draw_line("a", Kind::Line, [[0., 20.], [100., 20.]]);
    drawing.draw_line("b", Kind::Line, [[150., 20.], [250., 20.]]);
    drawing.draw("box", Kind::Box, Rect::new([600., 23.], [100., 60.]));
    let both = ids(["a", "b"]);
    for keeps_shape in [true, false] {
        let mut drawing = drawing.clone();
        let (keys, corner) = (Keys { keeps_shape, ..Keys::default() }, Grip::Size([1, 1]));
        let snap = drawing.snap_pull(&both, corner, [50., 0.], keys, VIEW, 6.);
        assert_eq!(snap, Snap { by: [50., 0.], lines: vec![] });
        drawing.pull(&both, corner, [[0., 0.], snap.by], keys);
        assert_eq!(drawing.thing("b").unwrap().points(), [[180., 20.], [300., 20.]]);
    }
}

#[test]
fn a_box_that_lines_up_out_of_its_frame_leaves_that() {
    let mut start = Drawing::default();
    start.draw("frame", Kind::Group, Rect::new([0., 0.], [200., 200.]));
    start.draw("in", Kind::Box, Rect::new([20., 20.], [20., 20.]));
    start.draw("out", Kind::Box, Rect::new([300., 20.], [100., 60.]));
    start.draw("far", Kind::Box, Rect::new([1_000., 300.], [100., 60.]));
    assert_eq!(start.thing("in").unwrap().group(), Some("frame"));
    start.bundle(&ids(["in", "out"]), "pair");
    start.align(&ids(["in", "out", "frame", "far"]), Align::Right);
    assert_eq!(["in", "frame"].map(|id| rect(&start, id).x), [720., 900.]);
    assert_eq!(start.thing("in").unwrap().group(), None);
}

#[test]
fn a_photo_snaps_past_its_other_side() {
    let mut drawing = Drawing::default();
    drawing.draw_image("photo", "x", PIXEL, [100., 100.], [50., 50.]).unwrap();
    drawing.draw("box", Kind::Box, Rect::new([-20., 400.], [15., 60.]));
    let (one, side) = (ids(["photo"]), Grip::Size([1, 0]));
    let snap = drawing.snap_pull(&one, side, [-98., 0.], Keys::default(), VIEW, 8.);
    assert_eq!(snap.lines.len(), 1);
    drawing.pull(&one, side, [[0., 0.], snap.by], Keys::default());
    assert_eq!((rect(&drawing, "photo").x, rect(&drawing, "photo").right), (-5., 0.));
}
