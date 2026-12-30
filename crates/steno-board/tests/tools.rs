//! The tools of the board: pen, eraser, copies, order, grouping and arrows with corners.

mod common;

use common::{Random, add_box, check, ids, rect};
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

/// Where the hand turned sharply, the ink cuts the corner, so the way of the hand and the ink are far apart.
#[test]
fn a_stroke_is_where_its_ink_is() {
    let mut drawing = Drawing::default();
    let mut pen = Pen::new(Weight::Medium, [0., 0.], None);
    [[100., 0.], [100., 100.], [200., 100.]].into_iter().for_each(|to| pen.pull(to, None));
    pen.lift(&mut drawing, "s");
    let rubbed = |from: Point, to: Point| {
        let mut eraser = Eraser::new(&drawing, from, 2.);
        eraser.pull(&drawing, to);
        !eraser.touched().is_empty()
    };
    let marked = |[x, y]: Point| !drawing.select([[x - 1., y - 1.], [x + 1., y + 1.]], &[], false).is_empty();
    // On the ink, and at the corner where the hand was.
    for (point, is_ink) in [([84.3, 55.7], true), ([100., 2.], false)] {
        assert_eq!(drawing.hit(point, 4.).is_some(), is_ink, "a press at {point:?}");
        assert_eq!(
            !Eraser::new(&drawing, point, 2.).touched().is_empty(),
            is_ink,
            "a click of the eraser at {point:?}"
        );
        assert_eq!(rubbed([point[0] + 0.5, point[1] - 2.5], point), is_ink, "a pull of the eraser to {point:?}");
        assert_eq!(marked(point), is_ink, "a box around {point:?}");
    }

    // Thick ink counts all the way to its middle, also where it lies over itself.
    let mut drawing = Drawing::default();
    let mut pen = Pen::new(Weight::Bold, [0., 0.], Some(1.));
    (1..=80).for_each(|at| pen.pull([f64::from(at) / 20. * 100., f64::from(at % 2) * 3.], Some(1.)));
    pen.pull([0., 0.], Some(1.));
    pen.lift(&mut drawing, "thick");
    for x in 1..40 {
        for y in [-8., 0., 1.5, 8.] {
            assert_eq!(drawing.hit([f64::from(x) * 10., y], 0.).map(|thing| thing.id()), Some("thick"), "{x}, {y}");
        }
    }
}

#[test]
fn an_arrow_in_a_group_keeps_both_its_boxes() {
    let mut start = shop();
    start.bundle(&ids(["shop", "f"]), "pair");
    let press = start.press([50., 30.], 4., &[], false);
    assert_eq!(press.selected.len(), 2);
    let drawing = step(&start, |drawing| drawing.shift(&press.selected, [120., 40.]));
    assert_eq!(drawing.thing("f").unwrap().ends(), [Some("shop"), Some("bank")]);
    // It still follows the one outside.
    let tip = |drawing: &Drawing| *drawing.thing("f").unwrap().points().last().unwrap();
    let after = step(&drawing, |drawing| drawing.shift(&ids(["bank"]), [0., 90.]));
    assert_eq!(tip(&after)[1], tip(&drawing)[1] + 90.);
    // By itself, it lets go.
    let alone = step(&shop(), |drawing| drawing.shift(&ids(["f"]), [120., 40.]));
    assert_eq!(alone.thing("f").unwrap().ends(), [None, None]);

    // An end that is attached to nothing goes along with the group.
    let mut start = shop();
    start.draw_line("loose", Kind::Arrow, [[420., 100.], [420., 250.]]);
    start.pull(&ids(["loose"]), steno_board::Grip::Point(0), [[0., 0.], [450., 30.]], Default::default());
    start.bundle(&ids(["shop", "loose"]), "pair");
    let drawing = step(&start, |drawing| drawing.shift(&ids(["shop", "loose"]), [30., 40.]));
    let loose = drawing.thing("loose").unwrap();
    assert_eq!((loose.ends(), loose.points().last()), ([Some("mail"), None], Some(&[450., 290.])));
}

#[test]
fn an_eraser_takes_an_arrow_by_its_text() {
    let mut drawing = shop();
    drawing.write("e", "order\nand pay\nand wait\nand get\nit all");
    let text = drawing.label("e").unwrap().rect();
    let point = [text.x + text.size()[0] / 2., text.y + 25.];
    assert_eq!(Eraser::new(&drawing, point, 2.).touched(), ["e"]);
    let mut eraser = Eraser::new(&drawing, [point[0], -400.], 2.);
    eraser.pull(&drawing, point);
    assert!(eraser.touched().iter().any(|id| id == "e"));
}

#[test]
fn an_arrow_goes_around_boxes_however_many_there_are() {
    let mut start = Drawing::default();
    add_box(&mut start, "a", "a", [0., 0.]);
    add_box(&mut start, "b", "b", [1_200., 0.]);
    for at in 0..8 {
        add_box(&mut start, &format!("aside-{at}"), "x", [150. + f64::from(at) * 120., 90.]);
    }
    add_box(&mut start, "wall", "wall", [600., 0.]);
    start.connect("e", ["a", "b"]);
    let drawing = step(&start, |drawing| drawing.corner(&ids(["e"]), true));
    check_corners(&drawing, "e", "many");
    assert!(!goes_through(&drawing, "e"), "{:?}", drawing.thing("e").unwrap().points());

    // One around the box that it starts at can't be in its way, and the others still are.
    let mut start = start.clone();
    start.draw("yard", Kind::Box, Rect::new([-60., -100.], [220., 260.]));
    let drawing = step(&start, |drawing| drawing.corner(&ids(["e"]), true));
    let (arrow, wall) = (drawing.thing("e").unwrap(), rect(&drawing, "wall"));
    assert!(!arrow.outline().touches(wall), "{:?}", arrow.points());
}

#[test]
fn an_arrow_that_was_turned_has_straight_corners() {
    let mut start = shop();
    start.draw_line("loose", Kind::Arrow, [[700., 0.], [900., 40.]]);
    start.draw("x", Kind::Box, Rect::new([700., 200.], [100., 60.]));
    let ends = |drawing: &Drawing| {
        let outline = drawing.thing("loose").unwrap().outline();
        [outline.points[0], *outline.points.last().unwrap()]
    };
    let near = |a: [Point; 2], b: [Point; 2]| (0..2).all(|at| (a[at][0] - b[at][0]).hypot(a[at][1] - b[at][1]) < 0.01);
    let is_straight = |drawing: &Drawing| {
        let lines = drawing.thing("loose").unwrap().outline().lines();
        lines.into_iter().all(|[a, b]| (a[0] - b[0]).abs() < 0.01 || (a[1] - b[1]).abs() < 0.01)
    };
    let turned = step(&start, |drawing| drawing.turn(&ids(["loose", "x"]), 0.7));
    let drawing = step(&turned, |drawing| drawing.corner(&ids(["loose"]), true));
    assert!(is_straight(&drawing) && near(ends(&drawing), ends(&turned)), "{:?}", ends(&drawing));
    // The other way around too.
    let cornered = step(&start, |drawing| drawing.corner(&ids(["loose"]), true));
    let drawing = step(&cornered, |drawing| drawing.turn(&ids(["loose", "x"]), 0.7));
    assert!(is_straight(&drawing) && near(ends(&drawing), ends(&turned)), "{:?}", ends(&drawing));
}

/// Two that change places look the same, whichever of them somebody moved. Undo still knows.
#[test]
fn undo_of_the_order_knows_what_was_moved() {
    use steno_board::Layer::*;
    let start = pile();
    for (id, layer, newer) in
        [("a", Forward, Front), ("b", Forward, Front), ("c", Backward, Back), ("d", Backward, Back)]
    {
        let mut after = start.clone();
        after.layer(&ids([id]), layer);
        let undone = Step::between(&start, &after).undone();
        // Somebody moved the same one again since, so that stays.
        let mut now = after.clone();
        now.layer(&ids([id]), newer);
        assert_ne!(names(&now), names(&after));
        let wanted = names(&now).join(" ");
        undone.apply(&mut now);
        assert_eq!(names(&now).join(" "), wanted, "{id}, {layer:?}");
        // Nobody did, so it goes back.
        let mut now = after.clone();
        undone.apply(&mut now);
        assert_eq!(names(&now), names(&start), "{id}, {layer:?}");
    }
}

/// The arrow leaves a diamond or an ellipse beside its middle, where the box around that shape is further out.
#[test]
fn an_arrow_from_beside_the_middle_goes_around_boxes() {
    use steno_board::Grip;
    let mut random = Random(21);
    let mut beside = 0;
    for round in 0..300 {
        let mut drawing = Drawing::default();
        for (at, id) in ["a", "b", "c", "d", "e", "f"].into_iter().enumerate() {
            let kind = if id == "a" || id == "f" { [Kind::Ellipse, Kind::Diamond][random.below(2)] } else { Kind::Box };
            let place = [at as f64 % 3. * 400. + random.about(60), (at / 3) as f64 * 300. + random.about(60)];
            drawing.draw(id, kind, Rect::new(place, [100. + random.below(100) as f64, 60. + random.below(60) as f64]));
        }
        drawing.connect("x", ["a", "f"]);
        drawing.corner(&ids(["x"]), true);
        for (end, id) in [(0, "a"), (1, "f")] {
            let to =
                rect(&drawing, id).at([0.3 + random.below(41) as f64 / 100., 0.3 + random.below(41) as f64 / 100.]);
            let end = if end == 0 { 0 } else { drawing.thing("x").unwrap().points().len() - 1 };
            drawing.pull(&ids(["x"]), Grip::Point(end), [[0., 0.], to], Default::default());
        }
        let told = format!("{round}: {:?}", drawing.thing("x").unwrap().points());
        check_corners(&drawing, "x", &told);
        let arrow = drawing.thing("x").unwrap();
        for id in ["b", "c", "d", "e"] {
            assert!(!arrow.outline().touches(rect(&drawing, id).wider(-1.)), "{told} runs through {id}");
        }
        for id in ["a", "f"] {
            let shape = drawing.thing(id).unwrap().outline();
            assert!(
                arrow.outline().lines().all(|line| shape.crossings(line).next().is_none()),
                "{told} runs through {id}"
            );
        }
        beside += usize::from(arrow.points().len() > 2);
    }
    assert!(beside > 200, "{beside}");
}

#[test]
fn a_piece_stays_straight_when_a_free_end_moves() {
    use steno_board::Grip;
    let mut start = Drawing::default();
    add_box(&mut start, "a", "a", [0., 0.]);
    add_box(&mut start, "other", "other", [600., 0.]);
    start.draw_line("x", Kind::Arrow, [[50., 30.], [400., 130.]]);
    let one = ids(["x"]);
    start.pull(&one, Grip::Point(0), [[0., 0.], [95., 30.]], Default::default());
    start.corner(&one, true);
    start.pull(&one, Grip::Between(1), [[0., 0.], [250., 0.]], Default::default());
    let piece = |drawing: &Drawing| {
        check_corners(drawing, "x", "a free end");
        let points = drawing.thing("x").unwrap().points();
        (points[1][0], points[2][0], *points.last().unwrap())
    };
    assert_eq!(piece(&start), (250., 250., [400., 130.]));
    let drawing = step(&start, |drawing| drawing.shift(&ids(["x", "other"]), [0., 200.]));
    assert_eq!(piece(&drawing), (250., 250., [400., 330.]));
    let drawing = step(&start, |drawing| {
        drawing.pull(&one, Grip::Point(3), [[0., 0.], [420., 500.]], Default::default());
    });
    assert_eq!(piece(&drawing), (250., 250., [420., 500.]));
}

#[test]
fn a_turn_leads_loose_arrows_at_the_end_and_only_when_it_turns() {
    use steno_board::{Grip, Keys};
    let mut start = Drawing::default();
    start.draw_line("x", Kind::Arrow, [[0., 0.], [200., 0.]]);
    start.corner(&ids(["x"]), true);
    start.draw("box", Kind::Box, Rect::new([130., 30.], [90., 70.]));
    let both = ids(["x", "box"]);
    let turned = step(&start, |drawing| drawing.turn(&both, std::f64::consts::FRAC_PI_2));
    check_corners(&turned, "x", "turned");
    // Nothing is in its way before or after that.
    assert_eq!(turned.thing("x").unwrap().points().len(), 2, "{:?}", turned.thing("x").unwrap().points());

    let mut start = Drawing::default();
    start.draw_line("x", Kind::Arrow, [[0., 0.], [300., 200.]]);
    start.corner(&ids(["x"]), true);
    start.pull(&ids(["x"]), Grip::Between(1), [[0., 0.], [60., 0.]], Default::default());
    start.draw("box", Kind::Box, Rect::new([500., 0.], [90., 70.]));
    let mut same = start.clone();
    let keys = Keys { keeps_shape: true, ..Keys::default() };
    same.pull(&both, Grip::Turn, [[290., -200.], [330., -200.]], keys);
    assert_eq!(same, start);
}

#[test]
fn a_transparent_stroke_has_a_transparent_background() {
    let mut drawing = Drawing::default();
    let mut pen = Pen::new(Weight::Thin, [0., 0.], None);
    [[100., 0.], [100., 100.], [0., 100.], [0., 3.]].into_iter().for_each(|to| pen.pull(to, None));
    pen.lift(&mut drawing, "s");
    drawing.look(&ids(["s"]), Look { fill: Some(Fill::Solid), ..Look::default() });
    let file = drawing.file().replace("\"opacity\": 100", "\"opacity\": 40");
    let picture = Drawing::open(&file).unwrap().picture(&[]);
    assert_eq!(picture.matches("<path").count(), 2);
    assert_eq!(picture.matches("opacity=\"0.4\"").count(), 2, "{picture}");
}

fn hatched(kind: Kind, style: &str, change: impl FnOnce(&mut Value)) -> Drawing {
    let mut drawing = Drawing::default();
    match kind {
        Kind::Line => {
            drawing.draw_line("x", kind, [[0., 0.], [200., 0.]]);
        }
        _ => drawing.draw("x", kind, Rect::new([0., 0.], [200., 120.])),
    }
    drawing.look(&ids(["x"]), Look { fill: Some(Fill::Lines), color: Some(Color::Blue), ..Look::default() });
    let mut file: Value = serde_json::from_str(&drawing.file()).unwrap();
    file["elements"][0]["fillStyle"] = style.into();
    file["elements"][0]["roundness"] = Value::Null;
    change(&mut file["elements"][0]);
    Drawing::open(&file.to_string()).unwrap()
}

/// How many lines, and how long they are together.
fn count(drawing: &Drawing) -> (usize, f64) {
    let lengths = drawing.thing("x").unwrap().hatching().unwrap().iter().map(|[a, b]| (a[0] - b[0]).hypot(a[1] - b[1]));
    (lengths.clone().filter(|length| *length > 2.).count(), lengths.sum())
}

/// How many lines there are and how long they are together, for one direction and for the other one. This comes from
/// hachure-fill 0.5.2, which Excalidraw uses, for the same shapes with the same angle and distance.
const WANTED: [(Kind, [(usize, f64); 2]); 4] = [
    (Kind::Box, [(28, 3_003.), (27, 3_013.)]),
    (Kind::Ellipse, [(21, 2_345.), (19, 2_335.)]),
    (Kind::Diamond, [(18, 1_495.), (16, 1_496.)]),
    (Kind::Line, [(39, 1_119.), (39, 1_130.)]),
];

#[test]
fn a_hatched_fill_has_the_lines_of_excalidraw() {
    for (kind, wanted) in WANTED {
        let star = |thing: &mut Value| {
            if kind == Kind::Line {
                thing["points"] = serde_json::json!([[0, 0], [200, 0], [20, 120], [100, -60], [180, 120], [0, 0]]);
            }
        };
        let [one, both] = ["hachure", "cross-hatch"].map(|style| count(&hatched(kind, style, star)));
        for (is, wanted) in [one, (both.0 - one.0, both.1 - one.1)].into_iter().zip(wanted) {
            assert!(is.0.abs_diff(wanted.0) <= 1, "{kind:?}: {is:?} is not {wanted:?}");
            assert!((is.1 - wanted.1).abs() < wanted.1 * 0.02, "{kind:?}: {is:?} is not {wanted:?}");
        }
    }
}

#[test]
fn a_hatched_fill_stays_inside_and_turns_with_its_shape() {
    for kind in [Kind::Box, Kind::Ellipse, Kind::Diamond] {
        for (angle, is_round) in [(0., false), (0.6, false), (0., true), (2.2, true)] {
            let drawing = hatched(kind, "hachure", |thing| {
                thing["angle"] = angle.into();
                if is_round && kind == Kind::Box {
                    thing["roundness"] = serde_json::json!({ "type": 3 });
                }
            });
            let thing = drawing.thing("x").unwrap();
            let lines = thing.hatching().unwrap();
            let steep = [(angle - 49_f64.to_radians()).cos(), (angle - 49_f64.to_radians()).sin()];
            let across = |[x, y]: Point| y * steep[0] - x * steep[1];
            for [a, b] in lines {
                assert!((across(*a) - across(*b)).abs() < 1e-6, "{kind:?}, {angle}");
                let middle = [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
                assert!(thing.outline().holds(middle) && thing.outline().distance_to(*a) < 10., "{kind:?}, {angle}");
            }
            let rows: Vec<_> = lines.iter().map(|[a, _]| across(*a)).collect();
            assert!(rows.windows(2).all(|pair| (pair[1] - pair[0] - 8.).abs() < 1e-6), "{kind:?}, {angle}: {rows:?}");
            // Round corners have nothing in them.
            let far = |corner: &Point| {
                let ends = lines.iter().flatten().map(|end| (end[0] - corner[0]).hypot(end[1] - corner[1]));
                ends.fold(f64::INFINITY, f64::min)
            };
            let nearest = thing.outline().points.iter().map(far).fold(f64::INFINITY, f64::min);
            assert!(kind != Kind::Box || (nearest > 12.) == is_round, "{angle}: {nearest}");
        }
    }
}

#[test]
fn only_what_is_hatched_has_lines_and_a_picture_shows_them() {
    let open = |thing: &mut Value| thing["points"] = serde_json::json!([[0, 0], [100, 0], [100, 100]]);
    assert!(hatched(Kind::Box, "solid", |_| {}).thing("x").unwrap().hatching().is_none());
    assert!(hatched(Kind::Line, "hachure", open).thing("x").unwrap().hatching().is_none());
    assert!(
        hatched(Kind::Box, "hachure", |thing| thing["backgroundColor"] = "transparent".into())
            .thing("x")
            .unwrap()
            .hatching()
            .is_none()
    );

    let mut drawing = hatched(Kind::Box, "hachure", |thing| thing["opacity"] = 50.into());
    let color = drawing.thing("x").unwrap().get("backgroundColor").unwrap().as_str().unwrap().to_owned();
    let picture = drawing.picture(&[]);
    assert!(picture.contains(&format!("stroke=\"{color}\" stroke-width=\"1\"")), "{picture}");
    assert!(!picture.contains(&format!("fill=\"{color}\"")), "{picture}");
    // It moves along, and a new size gets new lines.
    let first = drawing.thing("x").unwrap().hatching().unwrap()[0];
    drawing.shift(&ids(["x"]), [30., 40.]);
    let moved = drawing.thing("x").unwrap().hatching().unwrap()[0];
    assert!((0..2).all(|end| (0..2).all(|axis| (moved[end][axis] - first[end][axis] - [30., 40.][axis]).abs() < 1e-6)));
    let before = count(&drawing).0;
    drawing.pull(&ids(["x"]), steno_board::Grip::Size([1, 1]), [[0., 0.], [200., 120.]], Default::default());
    assert!(count(&drawing).0 > before * 3 / 2);

    // A stroke that comes back to its start.
    let mut pen = Pen::new(Weight::Thin, [0., 0.], None);
    [[100., 0.], [100., 100.], [0., 100.], [0., 3.]].into_iter().for_each(|to| pen.pull(to, None));
    pen.lift(&mut drawing, "s");
    drawing.look(&ids(["s"]), Look { fill: Some(Fill::Lines), ..Look::default() });
    assert!(drawing.thing("s").unwrap().hatching().unwrap().len() > 25);

    // A file can have any size, and that never takes for ever.
    let huge = hatched(Kind::Box, "cross-hatch", |thing| {
        (thing["width"], thing["height"], thing["strokeWidth"]) = (1e12.into(), 1e12.into(), 0.into());
    });
    assert!(huge.thing("x").unwrap().hatching().unwrap().len() < 10_000);
}

#[test]
fn the_head_of_a_dashed_arrow_has_no_dashes() {
    use steno_board::Line;
    for (line, dashes) in [(Line::Dashed, 1), (Line::Dotted, 1), (Line::Solid, 0)] {
        let mut drawing = Drawing::default();
        drawing.draw_line("x", Kind::Arrow, [[0., 0.], [200., 0.]]);
        drawing.turn(&ids(["x"]), 0.5);
        drawing.look(&ids(["x"]), Look { line: Some(line), ..Look::default() });
        let picture = drawing.picture(&[]);
        assert_eq!((picture.matches("<path").count(), picture.matches("dasharray").count()), (2, dashes), "{picture}");
        assert_eq!(picture.matches("rotate(").count(), 2);
    }
}

/// A copy shares its fields with the original until it has too many of its own. Nobody may notice that.
#[test]
fn a_copy_changes_as_the_original_would() {
    use steno_board::Grip;
    let file = include_str!("files/excalidraw.excalidraw");
    let change = |drawing: &mut Drawing, round: usize| {
        let all: Vec<_> =
            drawing.things().filter(|thing| thing.holder().is_none()).map(|thing| thing.id().to_owned()).collect();
        let look =
            Look { color: Some(Color::Red), fill: Some(Fill::Lines), weight: Some(Weight::Bold), ..Look::default() };
        match round % 7 {
            0 => drawing.shift(&all, [10., 20.]),
            1 => drawing.look(&all, look),
            2 => drawing.turn(&all, 0.4),
            3 => drawing.pull(&all, Grip::Size([1, 1]), [[0., 0.], [50., 70.]], Default::default()),
            4 => drawing.bundle(&all, &format!("bundle-{round}")),
            5 => drawing.write(&all[0], &format!("round {round}")),
            _ => drawing.layer(&all[..1], steno_board::Layer::Front),
        }
    };
    let mut alone = Drawing::open(file).unwrap();
    let start = Drawing::open(file).unwrap();
    let mut copy = start.clone();
    let mut older = Vec::new();
    for round in 0..21 {
        change(&mut alone, round);
        older.push((copy.clone(), copy.file()));
        change(&mut copy, round);
        assert_eq!(copy.file(), alone.file(), "{round}");
        assert_eq!(copy, alone);
    }
    assert!(older.iter().all(|(drawing, file)| drawing.file() == *file));
    let changes = older.windows(2).filter(|pair| pair[0].0 != pair[1].0).count();
    assert!(changes > 12, "{changes}");
    assert_eq!(start, Drawing::open(file).unwrap());
}

/// New things come in the order in which they need each other, and still lie as they lay for whoever made them.
#[test]
fn copies_of_boxes_and_the_arrows_below_them_keep_their_order() {
    use steno_board::Layer::*;
    let mut start = Drawing::default();
    for (at, id) in ["a", "b", "c"].into_iter().enumerate() {
        add_box(&mut start, id, id, [at as f64 * 40., 0.]);
    }
    start.connect("r", ["a", "c"]);
    start.connect("s", ["a", "b"]);
    start.write("r", "order");
    let all = ids(["a", "b", "c", "r", "s"]);
    let order = |drawing: &Drawing| drawing.things().map(|thing| thing.id().to_owned()).collect::<Vec<_>>();
    for (below, layer) in [(&["r", "s"][..], Back), (&["r"][..], Back), (&["b", "s"][..], Back), (&["a"][..], Front)] {
        let mut start = start.clone();
        start.layer(&ids(below.iter().copied()), layer);
        let copied = step(&start, |drawing| drop(drawing.duplicate(&all, [10., 10.], "copy")));
        let step = Step::between(&start, &copied);
        let mut now = start.clone();
        step.apply(&mut now);
        assert_eq!(order(&now), order(&copied), "{below:?}");
        // Somebody else added something on top meanwhile. The copies still lie as they did among each other.
        let mut now = start.clone();
        add_box(&mut now, "new", "new", [900., 0.]);
        step.apply(&mut now);
        let copies =
            |drawing: &Drawing| order(drawing).into_iter().filter(|id| id.contains("copy")).collect::<Vec<_>>();
        assert_eq!(copies(&now), copies(&copied), "{below:?}");
        // A whole new board, and one that comes back after everything was deleted.
        let mut now = Drawing::default();
        Step::between(&now, &copied).apply(&mut now);
        assert_eq!(order(&now), order(&copied), "{below:?}");
        let mut gone = copied.clone();
        gone.delete(&all);
        let mut now = gone.clone();
        Step::between(&copied, &gone).undone().apply(&mut now);
        assert_eq!(order(&now), order(&copied), "{below:?}");
    }
}
