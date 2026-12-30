//! How long the window waits. Only a build for use says something about that:
//!
//! ```sh
//! scripts/cargo test --release -p steno-board --test speed -- --ignored --nocapture
//! ```

mod common;

use std::time::Instant;

use common::{Random, ids};
use steno_board::{Align, Board, Color, Drawing, Eraser, Fill, Grip, Keys, Kind, Layer, Look, Pen, Rect, Step, Weight};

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

fn slowest(what: &str, most: f64, work: impl FnMut()) {
    slowest_of(200, what, most, work);
}

fn slowest_of(count: usize, what: &str, most: f64, mut work: impl FnMut()) {
    let mut times: Vec<_> = (0..count)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed().as_secs_f64() * 1_000.
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("{what}: {:.2} ms, and {:.2} ms at worst of {count}", times[count / 2], times[count - 1]);
    // Something else on the computer always slows down a few of them.
    let late = times[count - 1 - (count / 10).max(5)];
    assert!(late < most || most == 0., "{what} takes {late:.2} ms");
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

/// The owner selects everything and does something with it. A drag gets less time than a click, because it comes again for every
/// picture on the screen.
#[test]
#[ignore = "only a build for use is as fast"]
fn everything_at_once_answers_in_time() {
    let mut drawing = big();
    for at in 0..20 {
        let place = Rect::new([f64::from(at % 5) * 2_560. - 20., f64::from(at / 5) * 700. - 20.], [1_600., 500.]);
        drawing.draw(&format!("frame-{at}"), Kind::Group, place);
    }
    let all: Vec<_> =
        drawing.things().filter(|thing| thing.kind() != Kind::Text).map(|thing| thing.id().to_owned()).collect();
    drawing.shift(&all, [1., 1.]);
    drawing.shift(&ids(["box-1"]), [20., 0.]);
    assert!(drawing.things().filter(|thing| thing.group().is_some()).count() > 300);
    let view = Rect::new([0., 0.], [4_000., 2_000.]);
    let on_all = |what: &str, most: f64, work: &dyn Fn(&mut Drawing)| {
        slowest_of(20, what, most, || {
            let mut new = drawing.clone();
            work(&mut new);
            assert!(new != drawing);
        });
    };
    let corner = Grip::Size([1, 1]);
    on_all("a move of everything", 8., &|new| new.shift(&all, [10., 10.]));
    on_all("a size for everything", 24., &|new| new.pull(&all, corner, [[0., 0.], [900., 300.]], Keys::default()));
    on_all("a turn of everything", 24., &|new| new.turn(&all, 0.3));
    on_all("everything in one column", 32., &|new| new.align(&all, Align::Left));
    on_all("everything apart", 16., &|new| new.spread(&all[..40], false));
    on_all("a look for everything", 16., &|new| new.look(&all, Look { color: Some(Color::Red), ..Look::default() }));
    on_all("most of it to the back", 16., &|new| new.layer(&all[300..], Layer::Back));
    on_all("everything in one bundle", 16., &|new| new.bundle(&all, "all"));
    on_all("everything twice", 16., &|new| drop(new.duplicate(&all, [40., 40.], "copy")));
    on_all("everything away", 16., &|new| new.delete(&all));
    let copied = drawing.copy(&all).unwrap().unwrap();
    slowest_of(20, "copying everything", 48., || assert!(drawing.copy(&all).unwrap().is_some()));
    on_all("cutting everything", 96., &|new| assert!(new.cut(&all).unwrap().is_some()));
    on_all("pasting everything", 96., &|new| assert!(new.paste(&copied, [0., 0.], "new").unwrap().len() > 400));
    // Somebody made this one to take long: all arrows are at one box.
    let arrow = r#"{"type":"arrow","points":[[0,0],[9,9]],"startBinding":{"elementId":"a"},"id":"#;
    let arrows: String = (0..4_999).map(|at| format!(",{arrow}\"{at}\"}}")).collect();
    let trap = format!(r#"{{"type":"excalidraw/clipboard","elements":[{{"type":"rectangle","id":"a"}}{arrows}]}}"#);
    on_all("a trap with 5,000 arrows", 200., &|new| {
        assert_eq!(new.paste(&trap, [0., 0.], "new").unwrap().len(), 5_000)
    });
    let mut trapped = drawing.clone();
    trapped.paste(&trap, [0., 0.], "new").unwrap();
    slowest_of(20, "the step of that", 100., || drop(Step::between(&drawing, &trapped)));
    let trap = Step::between(&drawing, &trapped);
    slowest_of(20, "that step on the board, with its arrows", 1_000., || trap.apply(&mut drawing.clone()));
    slowest_of(20, "a press on everything", 2., || drop(drawing.press([100., 45.], 4., &all, false)));
    slowest_of(20, "a box around everything", 8., || {
        assert!(drawing.select([[-900., -900.], [90_000., 90_000.]], &[], false).len() > 1_000);
    });
    slowest_of(20, "where everything snaps", 8., || drop(drawing.snap_shift(&all, [5., 5.], view, 6.)));

    let mut moved = drawing.clone();
    moved.shift(&all, [10., 10.]);
    slowest_of(20, "the step of everything", 16., || assert!(!Step::between(&drawing, &moved).is_empty()));
    let step = Step::between(&drawing, &moved);
    slowest_of(20, "that step on the board", 16., || {
        let mut new = drawing.clone();
        step.apply(&mut new);
        assert!(new.thing("box-1") == moved.thing("box-1") || new.is_like(&moved));
    });
    let board = Board::with_owners(drawing.clone(), &[]);
    slowest_of(20, "the board takes that over", 32., || board.clone().edit(&step));
    let undone = step.clone().undone();
    slowest_of(20, "the same step taken back", 16., || undone.apply(&mut moved.clone()));
    let empty = Drawing::default();
    slowest_of(20, "the step that takes everything away", 16., || drop(Step::between(&drawing, &empty)));
    let away = Step::between(&drawing, &empty);
    slowest_of(20, "that step on the board, too", 16., || away.apply(&mut drawing.clone()));
    let back = Step::between(&empty, &drawing);
    slowest_of(20, "everything new on the board", 32., || back.apply(&mut Drawing::default()));
}
