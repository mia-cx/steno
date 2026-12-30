//! How long the window waits. Only a build for use says something about that:
//!
//! ```sh
//! scripts/cargo test --release -p steno-board --test speed -- --ignored --nocapture
//! ```

mod common;

use std::time::Instant;

use common::{Random, ids};
use steno_board::{Board, Drawing, Eraser, Fill, Kind, Look, Pen, Rect, Step, Weight};

/// 800 boxes with a text and 400 arrows between them.
fn big() -> Drawing {
    let (mut drawing, mut random) = (Drawing::default(), Random(1));
    for at in 0..800 {
        let id = format!("box-{at}");
        let place = [f64::from(at % 40) * 320., f64::from(at / 40) * 140.];
        let kind = [Kind::Box, Kind::Ellipse, Kind::Diamond][random.below(3)];
        drawing.draw(&id, kind, Rect::new(place, [260., 90.]));
        drawing.write(&id, "The shop sends every order");
    }
    for at in 0..400 {
        let ends = [random.below(800), random.below(800)].map(|end| format!("box-{end}"));
        drawing.connect(&format!("arrow-{at}"), [&ends[0], &ends[1]]);
    }
    drawing
}

fn slowest(what: &str, most: f64, mut work: impl FnMut()) {
    let mut times: Vec<_> = (0..200)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed().as_secs_f64() * 1_000.
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("{what}: {:.2} ms, and {:.2} ms at worst of 200", times[100], times[199]);
    assert!(times[180] < most, "{what} takes {:.2} ms", times[180]);
}

#[test]
#[ignore = "only a build for use is as fast"]
fn a_board_with_2000_things_answers_in_time() {
    let drawing = big();
    assert!(drawing.things().count() >= 1_990, "{}", drawing.things().count());
    slowest("a hit", 2., || assert!(drawing.hit([13_000., 3_000.], 4.).is_none()));
    slowest("a press", 2., || drop(drawing.press([100., 45.], 4., &ids(["box-3"]), false)));
    let one = ids(["box-411"]);
    slowest("a move on the screen", 2., || {
        let mut new = drawing.clone();
        new.shift(&one, [10., 10.]);
        assert!(new.thing("box-411") != drawing.thing("box-411"));
    });
    let mut moved = drawing.clone();
    moved.shift(&one, [10., 10.]);
    slowest("the step of a move", 2., || assert!(!Step::between(&drawing, &moved).is_empty()));
    let lines: Vec<_> = (0..400).map(|at| format!("arrow-{at}")).collect();
    let mut corners = drawing.clone();
    let count = |at: &i32| drawing.arrows(&format!("box-{at}")).count();
    let busiest = (0..800).max_by_key(count).map(|at| format!("box-{at}")).unwrap();
    assert!(drawing.arrows(&busiest).count() >= 3);
    corners.corner(&lines, true);
    slowest("a move with corners on the screen", 2., || {
        let mut new = corners.clone();
        new.shift(std::slice::from_ref(&busiest), [10., 10.]);
    });
    // With an image of 3 MB on it, and lines for what it snaps to.
    let mut pictured = drawing.clone();
    let bytes: Vec<_> = [0x89, b'P', b'N', b'G'].into_iter().chain((0..3_000_000).map(|at| at as u8)).collect();
    pictured.draw_image("photo", "photo.png", &bytes, [400., 300.], [-900., 0.]).unwrap();
    let view = Rect::new([0., 0.], [4_000., 2_000.]);
    slowest("a move that snaps, beside an image", 2., || {
        let snap = pictured.snap_shift(&one, [13., 11.], view, 6.);
        let mut new = pictured.clone();
        new.shift(&one, snap.by);
    });
    let board = Board::new(drawing.clone());
    let step = Step::between(&drawing, &moved);
    let mut boards: Vec<_> = (0..200).map(|_| board.clone()).collect();
    slowest("the board takes it over", 4., || boards.pop().unwrap().edit(&step));
}

/// A page full of handwriting: 200 strokes of 3,000 points, all across each other.
#[test]
#[ignore = "only a build for use is as fast"]
fn strokes_with_thousands_of_points_answer_in_time() {
    let (mut drawing, mut random) = (big(), Random(7));
    let scribble = |random: &mut Random| {
        let mut at = [random.below(4_000) as f64, random.below(2_000) as f64];
        let mut pen = Pen::new(Weight::Medium, at, None);
        for _ in 1..3_000 {
            at = [at[0] + random.about(9), at[1] + random.about(9)];
            pen.pull(at, None);
        }
        pen
    };
    for stroke in 0..200 {
        scribble(&mut random).lift(&mut drawing, &format!("stroke-{stroke}"));
    }
    let mut pen = scribble(&mut random);
    slowest("the next point of a long stroke", 2., || {
        pen.pull([random.below(4_000) as f64, 500.], None);
        assert!(pen.ink().len() > 100);
    });
    let start = Instant::now();
    assert!(drawing.hit([-90_000., 0.], 4.).is_none());
    println!("the first hit of all: {:.2} ms", start.elapsed().as_secs_f64() * 1_000.);
    // The window has drawn them all by now.
    drawing.things().for_each(|thing| assert_eq!(thing.ink().is_empty(), thing.kind() != Kind::Stroke));
    let mut hits = 0;
    slowest("a hit among strokes", 2., || {
        let point = [random.below(4_000) as f64, random.below(2_000) as f64];
        hits += usize::from(drawing.hit(point, 4.).is_some_and(|thing| thing.kind() == Kind::Stroke));
    });
    assert!(hits > 20, "{hits}");
    let one = ids(["stroke-100"]);
    let mut moved = drawing.clone();
    slowest("a move of a stroke", 2., || {
        moved = drawing.clone();
        moved.shift(&one, [10., 10.]);
        assert!(moved.thing("stroke-100").unwrap().ink().len() > 100);
    });
    slowest("the step of a stroke", 2., || assert!(!Step::between(&drawing, &moved).is_empty()));
    let mut eraser = Eraser::new(&drawing, [0., 0.], 8.);
    let mut at = 0.;
    slowest("a pull of the eraser", 2., || {
        at += 15.;
        eraser.pull(&drawing, [at, 700.]);
    });
}

#[test]
#[ignore = "only a build for use is as fast"]
fn hatched_shapes_answer_in_time() {
    let (mut filled, one) = (big(), ids(["box-10"]));
    let boxes: Vec<_> = (0..800).map(|at| format!("box-{at}")).collect();
    filled.look(&boxes, Look { fill: Some(Fill::Lines), ..Look::default() });
    let paint =
        |drawing: &Drawing| drawing.things().filter_map(|thing| thing.hatching()).map(<[_]>::len).sum::<usize>();
    let start = Instant::now();
    assert!(paint(&filled) > 5_000);
    println!("the first lines of 800 hatched boxes: {:.2} ms", start.elapsed().as_secs_f64() * 1_000.);
    slowest("a move of one of 800 hatched boxes, with all lines", 2., || {
        let mut new = filled.clone();
        new.shift(&one, [10., 10.]);
        assert!(paint(&new) > 5_000);
    });
}
