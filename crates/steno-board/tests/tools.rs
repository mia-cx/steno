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
