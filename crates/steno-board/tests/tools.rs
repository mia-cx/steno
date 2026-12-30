//! The tools of the board: pen, eraser, copies, order, grouping and arrows with corners.

mod common;

use common::{Random, add_box, check, ids};
use serde_json::Value;
use steno_board::{Color, Drawing, Eraser, Fill, Kind, Look, Pen, Point, Rect, Step, Weight};

/// A change by the owner, that can be taken back and done again.
fn step(before: &Drawing, change: impl FnOnce(&mut Drawing)) -> Drawing {
    let mut after = before.clone();
    change(&mut after);
    check(&after, &after.file());
    let step = Step::between(before, &after);
    let mut now = before.clone();
    step.apply(&mut now);
    assert!(now.is_like(&after), "{} is not {}", now.file(), after.file());
    step.clone().undone().apply(&mut now);
    assert!(now.is_like(before), "{} is not {}", now.file(), before.file());
    step.undone().undone().apply(&mut now);
    assert!(now.is_like(&after));
    after
}

fn names(drawing: &Drawing) -> Vec<&str> {
    drawing.things().filter(|thing| thing.holder().is_none()).map(|thing| thing.id()).collect()
}

/// `files/strokes.json` was made by perfect-freehand 1.2.0, with the numbers that Excalidraw gives it.
#[test]
fn a_stroke_has_the_shape_that_it_has_in_excalidraw() {
    let samples: Value = serde_json::from_str(include_str!("files/strokes.json")).unwrap();
    for (name, sample) in samples.as_object().unwrap() {
        let read = |list: &Value| -> Vec<Point> {
            let of = |point: &Value| [point[0].as_f64().unwrap(), point[1].as_f64().unwrap()];
            list.as_array().unwrap().iter().map(of).collect()
        };
        let pressure = |at: usize| sample.get("pressures").map(|all| all[at].as_f64().unwrap());
        let points = read(&sample["points"]);
        let mut file: Value = serde_json::from_str(&Drawing::default().file()).unwrap();
        let mut thing = serde_json::json!({
            "id": "s", "type": "freedraw", "x": 0, "y": 0, "strokeWidth": 2, "angle": 0,
            "points": sample["points"], "simulatePressure": pressure(0).is_none(),
        });
        thing["pressures"] = sample.get("pressures").cloned().unwrap_or(serde_json::json!([]));
        file["elements"] = serde_json::json!([thing]);
        let drawing = Drawing::open(&file.to_string()).unwrap();
        let (is, wanted) = (drawing.thing("s").unwrap().ink(), read(&sample["edge"]));
        assert_eq!(is.len(), wanted.len(), "{name}");
        for (at, (is, wanted)) in is.iter().zip(&wanted).enumerate() {
            let far = (is[0] - wanted[0]).hypot(is[1] - wanted[1]);
            assert!(far < 1e-4, "{name}, {at}: {is:?} is not {wanted:?}");
        }
        // The pen shows the same while somebody draws.
        let mut pen = Pen::new(Weight::Medium, points[0], pressure(0));
        points.iter().enumerate().skip(1).for_each(|(at, point)| pen.pull(*point, pressure(at)));
        let shown = pen.ink();
        let mut drawing = Drawing::default();
        pen.lift(&mut drawing, "s");
        if name != "still" && name != "dot" {
            assert_eq!(shown.len(), wanted.len(), "{name}");
            let kept = drawing.thing("s").unwrap().ink();
            assert!(shown.iter().zip(kept).all(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) < 0.01), "{name}");
        }
    }
}

#[test]
fn a_stroke_is_a_thing_like_any_other() {
    let mut drawing = Drawing::default();
    drawing.draw("g", Kind::Group, Rect::new([0., 0.], [400., 200.]));
    let drawing = step(&drawing, |drawing| {
        let mut pen = Pen::new(Weight::Bold, [50., 50.], Some(0.3));
        for at in 1..30 {
            pen.pull([50. + f64::from(at) * 10., 50. + f64::from(at % 5) * 8.], Some(0.5));
        }
        pen.lift(drawing, "s");
    });
    let stroke = drawing.thing("s").unwrap();
    assert_eq!((stroke.kind(), stroke.group(), stroke.points().len()), (Kind::Stroke, Some("g"), 30));
    assert_eq!(drawing.hit([60., 58.], 4.).unwrap().id(), "s");
    assert!(drawing.hit([200., 120.], 4.).is_none());
    assert!(drawing.picture(&[]).contains(" Q"));
    let moved = step(&drawing, |drawing| drawing.shift(&ids(["s"]), [30., 40.]));
    let [before, after] = [&drawing, &moved].map(|drawing| drawing.thing("s").unwrap().ink()[3]);
    assert!((after[0] - before[0] - 30.).abs() < 1e-3 && (after[1] - before[1] - 40.).abs() < 1e-3);
    // A click makes a dot, and one that comes back to its start can be filled.
    let mut drawing = step(&moved, |drawing| Pen::new(Weight::Medium, [600., 20.], None).lift(drawing, "dot"));
    assert!(drawing.thing("dot").unwrap().ink().len() > 20);
    let mut pen = Pen::new(Weight::Thin, [700., 0.], None);
    [[800., 0.], [800., 100.], [700., 100.], [702., 3.]].into_iter().for_each(|to| pen.pull(to, None));
    pen.lift(&mut drawing, "loop");
    assert!(drawing.hit([750., 50.], 4.).is_none());
    drawing.look(&ids(["loop"]), Look { fill: Some(Fill::Solid), color: Some(Color::Red), ..Look::default() });
    assert_eq!(drawing.hit([750., 50.], 4.).unwrap().id(), "loop");
}

#[test]
fn an_eraser_takes_whole_things_and_all_of_one_pull_at_once() {
    let mut drawing = Drawing::default();
    drawing.draw("g", Kind::Group, Rect::new([-50., -50.], [900., 200.]));
    drawing.draw("hollow", Kind::Box, Rect::new([0., 0.], [100., 60.]));
    add_box(&mut drawing, "shop", "Shop", [200., 0.]);
    add_box(&mut drawing, "mail", "Mail", [500., 0.]);
    drawing.connect("e", ["shop", "mail"]);
    drawing.write("e", "order");
    drawing.draw_line("line", Kind::Line, [[700., -30.], [700., 90.]]);
    let pulled = |way: &[Point]| {
        let mut eraser = Eraser::new(&drawing, way[0], 5.);
        way[1..].iter().for_each(|to| eraser.pull(&drawing, *to));
        eraser.touched().join(" ")
    };
    // A click takes only what is on top, and nothing in the empty middle.
    assert_eq!(pulled(&[[250., 30.]]), "shop");
    assert_eq!(pulled(&[[50., 30.]]), "");
    assert_eq!(pulled(&[[50., 30.], [51., 30.]]), "");
    assert_eq!(pulled(&[[-50., 100.]]), "g");
    // Two far apart places of a fast hand, and everything between them. The frame stays.
    assert_eq!(pulled(&[[50., 30.], [780., 30.]]), "hollow shop mail e line");
    assert_eq!(pulled(&[[-50., 100.], [-50., -80.]]), "");
    // The text on an arrow stands for the arrow.
    let label = drawing.label("e").unwrap().rect();
    assert_eq!(pulled(&[[label.x + 5., 100.], [label.x + 5., label.bottom + 2.]]), "e");
    let mut eraser = Eraser::new(&drawing, [650., 10.], 5.);
    eraser.pull(&drawing, [240., 20.]);
    let after = step(&drawing, |drawing| drawing.delete(eraser.touched()));
    assert_eq!(names(&after), ["g", "hollow", "line"]);
}

/// Whatever the way, the eraser takes the same with few places of the hand as with many.
#[test]
fn a_fast_eraser_leaves_nothing_out() {
    let mut random = Random(5);
    let mut drawing = Drawing::default();
    for at in 0..60 {
        let place = Rect::new([random.about(500), random.about(500)], [60., 40.]);
        let kind = [Kind::Box, Kind::Ellipse, Kind::Diamond][at % 3];
        drawing.draw(&format!("t{at}"), kind, place);
    }
    let mut taken = 0;
    for _ in 0..80 {
        let [from, to] = [0, 1].map(|_| [random.about(500), random.about(500)]);
        let mut fast = Eraser::new(&drawing, from, 6.);
        fast.pull(&drawing, to);
        let mut slow = Eraser::new(&drawing, from, 6.);
        for part in 1..=100 {
            let part = f64::from(part) / 100.;
            slow.pull(&drawing, [from[0] + (to[0] - from[0]) * part, from[1] + (to[1] - from[1]) * part]);
        }
        let sorted = |eraser: &Eraser| {
            let mut all = eraser.touched().to_vec();
            all.sort();
            all
        };
        assert_eq!(sorted(&fast), sorted(&slow), "{from:?} to {to:?}");
        taken += fast.touched().len();
    }
    assert!(taken > 100, "{taken}");
}

/// A shop and a mail server in a group, with an arrow between them and one to a bank outside.
fn shop() -> Drawing {
    let mut drawing = Drawing::default();
    drawing.draw("g", Kind::Group, Rect::new([-50., -50.], [600., 200.]));
    add_box(&mut drawing, "shop", "Shop", [0., 0.]);
    add_box(&mut drawing, "mail", "Mail", [400., 0.]);
    add_box(&mut drawing, "bank", "Bank", [0., 400.]);
    drawing.connect("e", ["shop", "mail"]);
    drawing.write("e", "order");
    drawing.connect("f", ["shop", "bank"]);
    drawing
}

#[test]
fn a_copy_is_whole_and_leaves_the_original_alone() {
    let start = shop();
    let mut selected = Vec::new();
    let drawing = step(&start, |drawing| {
        selected = drawing.duplicate(&ids(["shop", "mail", "e", "f"]), [30., 900.], "copy");
    });
    assert_eq!(selected.len(), 4);
    assert!(selected.iter().all(|id| id.starts_with("copy-") && start.thing(id).is_none()));
    let [shop, mail, order, loose] = &selected[..] else { panic!() };
    assert_eq!([shop, mail].map(|id| drawing.words(id)), ["Shop", "Mail"]);
    assert_eq!(drawing.thing(order).unwrap().ends(), [Some(shop.as_str()), Some(mail.as_str())]);
    assert_eq!((drawing.words(order), drawing.thing(loose).unwrap().ends()), ("order", [Some(shop.as_str()), None]));
    for thing in start.things() {
        assert_eq!(Some(thing), drawing.thing(thing.id()), "nothing else changed");
    }
    // They are outside of the frame now, and copies of a frame bring their own.
    assert!(drawing.thing(shop).unwrap().group().is_none());
    let drawing = step(&start, |drawing| drop(drawing.duplicate(&ids(["g"]), [0., 900.], "more")));
    let frame = drawing.things().find(|thing| thing.kind() == Kind::Group && thing.id() != "g").unwrap();
    assert_eq!(drawing.members(frame.id()).filter(|thing| thing.kind() == Kind::Box).count(), 2);
    assert_eq!(drawing.members("g").count(), start.members("g").count());
    let mut again = drawing.clone();
    assert!(again.duplicate(&ids(["nothing"]), [0., 0.], "x").is_empty());
}

/// Boxes `a` to `e`, each partly on the one before, and `far` that touches none.
fn pile() -> Drawing {
    let mut drawing = Drawing::default();
    for (at, id) in ["a", "b", "far", "c", "d"].into_iter().enumerate() {
        let x = if id == "far" { 5_000. } else { at as f64 * 40. };
        add_box(&mut drawing, id, id, [x, 0.]);
    }
    drawing
}

#[test]
fn things_go_over_and_under_others() {
    let start = pile();
    let after = |ids_: &[&str], layer| {
        names(&step(&start, |drawing| drawing.layer(&ids(ids_.iter().copied()), layer))).join(" ")
    };
    use steno_board::Layer::*;
    assert_eq!(after(&["a"], Front), "b far c d a");
    assert_eq!(after(&["c", "a"], Front), "b far d a c");
    assert_eq!(after(&["d"], Back), "d a b far c");
    // One step goes past the next one that it covers, and not past one that is somewhere else.
    assert_eq!(after(&["b"], Forward), "a far c b d");
    assert_eq!(after(&["c"], Backward), "a c b far d");
    assert_eq!(after(&["far"], Forward), "a b far c d");
    assert_eq!(after(&["d"], Front), "a b far c d");
    // A text always lies right above its box.
    let drawing = step(&start, |drawing| drawing.layer(&ids(["b"]), Forward));
    let all: Vec<_> = drawing.things().map(|thing| thing.id()).collect();
    assert_eq!(all, ["a", "a-text", "far", "far-text", "c", "c-text", "b", "b-text", "d", "d-text"]);
    // In a frame, it stays below the frame.
    let mut drawing = shop();
    drawing.layer(&ids(["shop"]), Front);
    check(&drawing, "front");
    let all = names(&drawing);
    assert_eq!(all.iter().position(|id| *id == "shop").unwrap(), all.iter().position(|id| *id == "mail").unwrap() + 1);
}

/// Somebody else adds, removes and reorders things while the owner does.
#[test]
fn the_order_gives_way_to_what_is_newer() {
    use steno_board::Layer::*;
    let start = pile();
    let layered = |id: &str, layer| {
        let mut drawing = start.clone();
        drawing.layer(&ids([id]), layer);
        drawing
    };
    let front = Step::between(&start, &layered("a", Front));
    // The one that it went over is gone, and there is a new one.
    let mut now = start.clone();
    now.delete(&ids(["d"]));
    add_box(&mut now, "new", "new", [900., 0.]);
    front.apply(&mut now);
    assert_eq!(names(&now).join(" "), "b far c a new");
    let undone = front.undone();
    undone.apply(&mut now);
    assert_eq!(names(&now).join(" "), "a b far c new");
    // Somebody put it somewhere else since.
    let mut now = layered("a", Front);
    now.layer(&ids(["a"]), Backward);
    let before = names(&now).join(" ");
    undone.apply(&mut now);
    assert_eq!(names(&now).join(" "), before);
    check(&now, "order");

    let mut random = Random(3);
    for round in 0..300 {
        let mut drawing = start.clone();
        for _ in 0..3 {
            let before = drawing.clone();
            let some =
                [random.one_of(&["a", "b", "c", "d", "far"]), random.one_of(&["a", "b", "c"])].map(Option::unwrap);
            let layer = random.one_of(&[Front, Forward, Backward, Back]).unwrap();
            drawing.layer(&ids(some), layer);
            let step = Step::between(&before, &drawing);
            let mut now = before.clone();
            step.apply(&mut now);
            assert!(now.is_like(&drawing), "{round}: {some:?} {layer:?}");
            step.undone().apply(&mut now);
            assert!(now.is_like(&before), "{round}: {some:?} {layer:?}");
        }
    }
}

#[test]
fn what_is_grouped_goes_together() {
    let start = shop();
    let drawing = step(&start, |drawing| drawing.bundle(&ids(["shop", "bank"]), "pair"));
    let press = |drawing: &Drawing, point, selected: &[&str], shift| {
        let mut all = drawing.press(point, 4., &ids(selected.iter().copied()), shift).selected;
        all.sort();
        all.join(" ")
    };
    let (shop, mail) = ([50., 30.], [450., 30.]);
    assert_eq!(press(&start, shop, &[], false), "shop");
    assert_eq!(press(&drawing, shop, &[], false), "bank shop");
    assert_eq!(press(&drawing, shop, &["mail"], true), "bank mail shop");
    assert_eq!(press(&drawing, shop, &["mail", "bank", "shop"], true), "mail");
    assert_eq!(press(&drawing, mail, &["bank", "shop"], false), "mail");
    assert_eq!(drawing.select([[-60., 380.], [20., 420.]], &[], false).len(), 2);
    let moved = step(&drawing, |drawing| drawing.shift(&ids(["bank"]), [0., 50.]));
    assert_eq!(common::rect(&moved, "shop").y, 50.);
    // One in another comes apart from the outside.
    let outer = step(&drawing, |drawing| drawing.bundle(&ids(["shop", "mail"]), "all"));
    assert_eq!(press(&outer, mail, &[], false), "bank mail shop");
    let inner = step(&outer, |drawing| drawing.unbundle(&ids(["mail"])));
    assert_eq!((press(&inner, mail, &[], false), press(&inner, shop, &[], false)), ("mail".into(), "bank shop".into()));
    let apart = step(&inner, |drawing| drawing.unbundle(&ids(["shop"])));
    assert_eq!(press(&apart, shop, &[], false), "shop");
    // A copy goes together too, but not with the original.
    let mut copied = drawing.clone();
    let copies = copied.duplicate(&ids(["shop"]), [900., 0.], "copy");
    assert_eq!(copies.len(), 1);
    assert_eq!(copied.together(&copies).len(), 2);
    assert_eq!(copied.together(&ids(["shop"])).len(), 2);
    // One thing alone can't go together with anything.
    let mut alone = start.clone();
    alone.bundle(&ids(["shop", "g"]), "x");
    assert!(alone.is_like(&start));
}

/// Every piece goes straight across or down, and none goes through a box.
fn check_corners(drawing: &Drawing, id: &str, told: &str) {
    let arrow = drawing.thing(id).unwrap();
    let points = arrow.points();
    for pair in points.windows(2) {
        let [across, down] = [0, 1].map(|axis| (pair[0][axis] - pair[1][axis]).abs());
        assert!(across < 0.01 || down < 0.01, "{told}: {points:?}");
    }
    for (end, point) in arrow.ends().into_iter().zip([points[0], points[points.len() - 1]]) {
        let far = end.map(|end| drawing.thing(end).unwrap().outline());
        assert!(
            far.is_none_or(|outline| outline.is_near([point, point], 7.) && !outline.holds(point)),
            "{told}: {points:?}"
        );
    }
}

fn goes_through(drawing: &Drawing, id: &str) -> bool {
    let arrow = drawing.thing(id).unwrap();
    let boxes = drawing.things().filter(|thing| thing.kind().is_shape());
    boxes.map(|thing| thing.bounds().wider(-1.)).any(|bounds| arrow.outline().touches(bounds))
}

#[test]
fn an_arrow_with_corners_finds_its_way_around_boxes() {
    let start = shop();
    let drawing = step(&start, |drawing| drawing.corner(&ids(["e", "f"]), true));
    check_corners(&drawing, "e", "across");
    // Straight ahead it has no corners at all.
    assert_eq!((drawing.thing("e").unwrap().points().len(), drawing.thing("f").unwrap().points().len()), (2, 2));
    let moved = step(&drawing, |drawing| drawing.shift(&ids(["bank"]), [250., 0.]));
    check_corners(&moved, "f", "aside");
    let points = moved.thing("f").unwrap().points().to_vec();
    assert_eq!(points.len(), 4);
    assert!((points[1][1] - (points[0][1] + points[3][1]) / 2.).abs() < 0.01, "it turns in the middle: {points:?}");
    assert!(moved.picture(&[]).contains(" Q"));
    // Something in its way.
    let around = step(&moved, |drawing| add_box(drawing, "wall", "Wall", [40., 180.]));
    let around = step(&around, |drawing| drawing.shift(&ids(["bank"]), [-250., 0.]));
    check_corners(&around, "f", "around");
    assert!(!goes_through(&around, "f"), "{:?}", around.thing("f").unwrap().points());
    let straight = step(&around, |drawing| drawing.corner(&ids(["e", "f"]), false));
    assert!(straight.thing("f").unwrap().get("fixedSegments").is_none());

    let mut random = Random(11);
    let (mut through, mut short) = (0, 0);
    for round in 0..400 {
        let mut drawing = Drawing::default();
        for (at, id) in ["a", "b", "c", "d"].into_iter().enumerate() {
            let kind = [Kind::Box, Kind::Ellipse, Kind::Diamond][random.below(3)];
            let place = [at as f64 % 2. * 400. + random.about(80), (at / 2) as f64 * 300. + random.about(80)];
            drawing.draw(id, kind, Rect::new(place, [100. + random.below(100) as f64, 60. + random.below(60) as f64]));
        }
        let ends = [random.one_of(&["a", "b"]).unwrap(), random.one_of(&["c", "d"]).unwrap()];
        drawing.connect("e", ends);
        drawing.corner(&ids(["e"]), true);
        let told = format!("{round}: {}", drawing.file());
        check_corners(&drawing, "e", &told);
        check(&drawing, &told);
        through += usize::from(goes_through(&drawing, "e"));
        let points = drawing.thing("e").unwrap().points();
        let last = points.len() - 1;
        let ends =
            [[0, 1], [last, last - 1]].map(|[a, b]| (points[a][0] - points[b][0]).hypot(points[a][1] - points[b][1]));
        short += usize::from(ends.iter().any(|length| *length < 19.9));
    }
    assert_eq!(through, 0, "of 400 go through a box");
    // Some boxes nearly touch, and then there is no room for more.
    assert!(short < 8, "{short} of 400 have a tip without room");
}

#[test]
fn a_piece_that_somebody_moved_stays_there() {
    use steno_board::Grip;
    let mut start = shop();
    start.corner(&ids(["f"]), true);
    start.shift(&ids(["bank"]), [250., 0.]);
    let one = ids(["f"]);
    let grips: Vec<_> = start.grips(&one, 20.).into_iter().map(|(grip, _)| grip).collect();
    assert_eq!(grips, [Grip::Point(0), Grip::Point(3), Grip::Between(1)]);
    let drawing = step(&start, |drawing| {
        drawing.pull(&one, Grip::Between(1), [[0., 0.], [999., 330.]], Default::default());
    });
    let row = |drawing: &Drawing| drawing.thing("f").unwrap().points()[1][1];
    assert_eq!(row(&drawing), 330.);
    let kept = &drawing.thing("f").unwrap().get("fixedSegments").unwrap()[0];
    assert_eq!((&kept["index"], kept["start"][1].as_f64()), (&serde_json::json!(2), kept["end"][1].as_f64()));
    let drawing = step(&drawing, |drawing| drawing.shift(&ids(["bank"]), [60., 90.]));
    check_corners(&drawing, "f", "kept");
    assert_eq!(row(&drawing), 330.);

    // Pulling at the middle of a plain line bends it there, and an arrow then keeps that bend.
    let drawing = step(&shop(), |drawing| {
        drawing.pull(&ids(["e"]), Grip::Between(0), [[0., 0.], [250., -120.]], Default::default());
    });
    let drawing = step(&drawing, |drawing| drawing.shift(&ids(["mail"]), [40., 0.]));
    let points = drawing.thing("e").unwrap().points();
    assert_eq!((points.len(), points[1]), (3, [250., -120.]));
}

/// The arrow with corners in this file has the points that Excalidraw gave it.
#[test]
fn an_arrow_with_corners_from_excalidraw_goes_on_here() {
    let start = Drawing::open(include_str!("files/excalidraw.excalidraw")).unwrap();
    let drawing = step(&start, |drawing| drawing.shift(&ids(["paid"]), [40., 60.]));
    check_corners(&drawing, "back", "from Excalidraw");
    assert_eq!(drawing.thing("back").unwrap().points().len(), 3);
}
