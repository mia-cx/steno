//! What the owner does with the mouse. Most cases come from the tests of Markup in Wadjet.

mod common;

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use common::{add_box, arrows, check, ids, rect};
use steno_board::{Color, Drag, Drawing, Fill, Grip, Keys, Kind, Line, Look, Rect, Weight};

const FREE: Keys = Keys { keeps_shape: false, from_middle: false };
const SHIFT: Keys = Keys { keeps_shape: true, from_middle: false };

fn sides(rect: Rect) -> [f64; 4] {
    [rect.x, rect.y, rect.right, rect.bottom].map(|side| (side * 1000.).round() / 1000.)
}

/// An empty box, a painted one that lies partly on it, and an ellipse beside them.
fn three() -> Drawing {
    let mut drawing = Drawing::default();
    drawing.draw("hollow", Kind::Box, Rect::new([0., 0.], [100., 100.]));
    drawing.draw("full", Kind::Box, Rect::new([50., 50.], [100., 100.]));
    drawing.look(&ids(["full"]), Look { fill: Some(Fill::Solid), ..Look::default() });
    drawing.draw("round", Kind::Ellipse, Rect::new([300., 0.], [100., 60.]));
    drawing
}

#[test]
fn the_empty_middle_of_a_shape_is_empty_board() {
    let mut drawing = three();
    let hit = |drawing: &Drawing, point| drawing.hit(point, 4.).map(|thing| thing.id().to_owned());
    for (point, thing) in [
        ([25., 25.], None),
        ([0., 25.], Some("hollow")),
        ([-4.5, 25.], Some("hollow")),
        ([-6., 25.], None),
        ([75., 75.], Some("full")),
        // The corner of the box around an ellipse isn't on it.
        ([301., 1.], None),
        ([350., 0.], Some("round")),
        ([350., 30.], None),
    ] {
        assert_eq!(hit(&drawing, point).as_deref(), thing, "{point:?}");
    }
    // With a text in it, all of it can be pressed. The text stands for its box.
    drawing.write("hollow", "Shop");
    assert_eq!(hit(&drawing, [25., 25.]).as_deref(), Some("hollow"));
    drawing.turn(&ids(["round"]), FRAC_PI_2);
    assert_eq!((hit(&drawing, [350., -20.]).as_deref(), hit(&drawing, [300., 30.])), (Some("round"), None));
}

#[test]
fn a_press_selects_as_in_illustrator() {
    let drawing = three();
    let press = |point, selected: &[&str], shift| {
        let press = drawing.press(point, 4., &ids(selected.iter().copied()), shift);
        (press.selected.join(" "), press.drag)
    };
    let (edge, both, nothing) = ([0., 25.], [100., 75.], [600., 600.]);
    assert_eq!(press(edge, &[], false), ("hollow".into(), Drag::Move));
    assert_eq!(press(edge, &["round"], false), ("hollow".into(), Drag::Move));
    // One on something selected keeps all, also when another thing lies on top of it.
    assert_eq!(press(both, &["round", "hollow"], false), ("round hollow".into(), Drag::Move));
    assert_eq!(press(both, &[], false), ("full".into(), Drag::Move));
    assert_eq!(press(edge, &["round"], true), ("round hollow".into(), Drag::Move));
    assert_eq!(press(edge, &["round", "hollow"], true), ("round".into(), Drag::Nothing));
    assert_eq!(press(nothing, &["round"], false), (String::new(), Drag::Select));
    assert_eq!(press(nothing, &["round"], true), ("round".into(), Drag::Select));
}

#[test]
fn a_box_around_things_selects_what_it_touches() {
    let drawing = three();
    let select = |line, selected: &[&str], shift| drawing.select(line, &ids(selected.iter().copied()), shift).join(" ");
    assert_eq!(select([[-10., -10.], [10., 10.]], &[], false), "hollow");
    // Not in the empty middle, but in a painted one. And the way it is drawn doesn't matter.
    assert_eq!(select([[20., 20.], [40., 40.]], &[], false), "");
    assert_eq!(select([[90., 90.], [80., 80.]], &[], false), "full");
    assert_eq!(select([[500., 80.], [-500., -80.]], &[], false), "hollow full round");
    assert_eq!(select([[-10., -10.], [10., 10.]], &["round"], true), "round hollow");
    assert_eq!(select([[-10., -10.], [10., 10.]], &["round"], false), "hollow");
}

#[test]
fn a_pull_at_a_grip_leaves_the_other_side_where_it_is() {
    let pulled = |grip: [i8; 2], to, keys| {
        let mut drawing = three();
        drawing.pull(&ids(["hollow"]), Grip::Size(grip), [[0., 0.], to], keys);
        sides(rect(&drawing, "hollow"))
    };
    assert_eq!(pulled([1, 1], [50., 20.], FREE), [0., 0., 150., 120.]);
    assert_eq!(pulled([-1, 0], [50., 20.], FREE), [50., 0., 100., 100.]);
    assert_eq!(pulled([1, 1], [50., 20.], SHIFT), [0., 0., 150., 150.]);
    assert_eq!(pulled([0, 1], [0., 100.], SHIFT), [-50., 0., 150., 200.]);
    assert_eq!(pulled([1, 0], [50., 0.], Keys { from_middle: true, ..FREE }), [-50., 0., 150., 100.]);
    // Past the other side it goes on there, and it never gets to nothing.
    assert_eq!(pulled([1, 0], [-150., 0.], FREE), [-50., 0., 0., 100.]);
    assert_eq!(pulled([1, 0], [-100., 0.], FREE)[2], 1.);

    // Something that is turned gets bigger along its own sides, and the other corner stays.
    let mut drawing = three();
    drawing.turn(&ids(["hollow"]), FRAC_PI_2);
    let corner = |drawing: &Drawing| drawing.thing("hollow").unwrap().outline().points[0];
    let before = corner(&drawing);
    drawing.pull(&ids(["hollow"]), Grip::Size([1, 0]), [[0., 0.], [0., 60.]], FREE);
    assert_eq!(rect(&drawing, "hollow").size().map(f64::round), [160., 100.]);
    assert!((0..2).all(|axis| (corner(&drawing)[axis] - before[axis]).abs() < 0.01));
}

#[test]
fn several_things_change_as_one() {
    let mut drawing = Drawing::default();
    add_box(&mut drawing, "a", "Shop", [0., 0.]);
    add_box(&mut drawing, "b", "Mail", [300., 200.]);
    drawing.connect("e", ["a", "b"]);
    let both = ids(["a", "b"]);
    let start = drawing.clone();
    drawing.pull(&both, Grip::Size([1, 1]), [[400., 260.], [800., 520.]], FREE);
    assert_eq!(["a", "b"].map(|id| sides(rect(&drawing, id))), [[0., 0., 200., 120.], [600., 400., 800., 520.]]);
    check(&drawing, "bigger");

    let mut drawing = start.clone();
    drawing.pull(&both, Grip::Turn, [[400., 130.], [200., 330.]], FREE);
    // A quarter around the middle of both, which is at 200 by 130.
    assert_eq!(["a", "b"].map(|id| rect(&drawing, id).middle().map(f64::round)), [[300., -20.], [100., 280.]]);
    assert!((drawing.thing("a").unwrap().angle() - FRAC_PI_2).abs() < 1e-9);
    check(&drawing, "turned");
    let mut drawing = start.clone();
    drawing.pull(&ids(["a"]), Grip::Turn, [[50., -20.], [90., 0.]], SHIFT);
    assert!((drawing.thing("a").unwrap().angle() - FRAC_PI_4).abs() < 1e-9);
    drawing.turn(&ids(["a"]), 2. * PI - FRAC_PI_4);
    assert!(drawing.thing("a").unwrap().angle() < 1e-9);
}

#[test]
fn an_arrow_stays_attached_and_goes_around_what_is_in_its_way() {
    let mut drawing = Drawing::default();
    add_box(&mut drawing, "a", "Shop", [0., 0.]);
    add_box(&mut drawing, "b", "Mail", [0., 400.]);
    drawing.connect("e", ["a", "b"]);
    drawing.write("e", "order");
    let points = |drawing: &Drawing| drawing.thing("e").unwrap().points().to_vec();
    assert_eq!(points(&drawing).len(), 2);
    let [_, end] = points(&drawing)[..] else { panic!() };
    assert!((end[0] - 50.).abs() < 0.1 && end[1] == 394., "{end:?}");
    // Something comes between them, and goes again.
    add_box(&mut drawing, "c", "Bank", [0., 200.]);
    drawing.shift(&ids(["b"]), [10., 0.]);
    assert!(points(&drawing).len() == 3 && points(&drawing)[1][0] > 110.);
    check(&drawing, "around");
    drawing.shift(&ids(["b"]), [600., -400.]);
    assert_eq!(points(&drawing).len(), 2);
    let [start, end] = points(&drawing)[..] else { panic!() };
    assert!(start[0] == 106. && end[0] == 604., "{start:?} {end:?}");

    // Both together take it along as it is. By itself it comes loose.
    let before = points(&drawing);
    drawing.shift(&ids(["a", "b"]), [10., 20.]);
    assert_eq!(points(&drawing), before.iter().map(|[x, y]| [x + 10., y + 20.]).collect::<Vec<_>>());
    drawing.shift(&ids(["e"]), [0., 300.]);
    assert_eq!(arrows(&drawing), ["nothing > nothing"].map(|text| format!("{text}: order")));
    check(&drawing, "loose");
    assert_eq!(drawing.arrows("a").count(), 0);
}

#[test]
fn an_arrow_can_be_pressed_at_its_text() {
    let mut drawing = Drawing::default();
    drawing.draw_line("e", Kind::Arrow, [[0., 0.], [300., 0.]]);
    drawing.write("e", "order\nand bill");
    let label = drawing.label("e").unwrap().rect();
    for point in [[150., 0.], [label.x + 2., label.y + 2.], [label.right - 2., label.bottom - 2.]] {
        assert_eq!(drawing.hit(point, 4.).map(|thing| thing.id()), Some("e"), "{point:?}");
        assert_eq!(drawing.press(point, 4., &[], false).selected, ["e"]);
    }
    assert!(drawing.hit([150., label.bottom + 6.], 4.).is_none());
}

#[test]
fn an_end_of_an_arrow_attaches_where_it_is_dropped() {
    let mut drawing = Drawing::default();
    add_box(&mut drawing, "a", "Shop", [0., 0.]);
    add_box(&mut drawing, "b", "Mail", [300., 0.]);
    drawing.draw_line("e", Kind::Arrow, [[50., 30.], [320., 200.]]);
    assert_eq!(arrows(&drawing), ["Shop > nothing"]);
    drawing.pull(&ids(["e"]), Grip::Point(1), [[320., 200.], [310., 10.]], FREE);
    assert_eq!(arrows(&drawing), ["Shop > Mail"]);
    check(&drawing, "attached");
    // It keeps to that corner when the box moves, and doesn't look for a better side.
    drawing.shift(&ids(["b"]), [0., 500.]);
    let end = *drawing.thing("e").unwrap().points().last().unwrap();
    assert!(end[0] < 320. && (490. ..500.).contains(&end[1]), "{end:?}");
    // An arrow with two ends on one box goes nowhere.
    drawing.pull(&ids(["e"]), Grip::Point(1), [end, [20., 20.]], FREE);
    assert_eq!(arrows(&drawing), ["Shop > nothing"]);
    check(&drawing, "loose");
}

#[test]
fn a_group_takes_along_what_is_in_it_and_nothing_else() {
    let mut drawing = Drawing::default();
    drawing.draw("g", Kind::Group, Rect::new([0., 0.], [300., 300.]));
    add_box(&mut drawing, "a", "Shop", [50., 50.]);
    add_box(&mut drawing, "b", "Mail", [600., 50.]);
    let members = |drawing: &Drawing| {
        drawing
            .members("g")
            .filter(|thing| thing.holder().is_none())
            .map(|thing| thing.id().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(members(&drawing), ["a"]);
    // It goes over the other box, and doesn't take that.
    drawing.shift(&ids(["g"]), [500., 0.]);
    assert_eq!((members(&drawing), rect(&drawing, "a").x, rect(&drawing, "b").x), (ids(["a"]), 550., 600.));
    drawing.shift(&ids(["b"]), [20., 100.]);
    assert_eq!(members(&drawing), ["a", "b"]);
    drawing.shift(&ids(["a"]), [-900., 0.]);
    assert_eq!(members(&drawing), ["b"]);
    drawing.delete(&ids(["g"]));
    assert!(drawing.thing("b").unwrap().group().is_none());
    check(&drawing, "without its group");
}

#[test]
fn a_look_changes_only_what_is_asked() {
    let mut drawing = three();
    let one = ids(["full"]);
    let field = |drawing: &Drawing, field: &str| drawing.thing("full").unwrap().get(field).unwrap().to_string();
    drawing.look(&one, Look { color: Some(Color::Red), ..Look::default() });
    assert_eq!([field(&drawing, "strokeColor"), field(&drawing, "backgroundColor")], ["\"#e03131\"", "\"#ffc9c9\""]);
    drawing.look(
        &one,
        Look { fill: Some(Fill::Lines), line: Some(Line::Dashed), weight: Some(Weight::Bold), color: None },
    );
    let all =
        ["strokeColor", "backgroundColor", "fillStyle", "strokeStyle", "strokeWidth"].map(|name| field(&drawing, name));
    assert_eq!(all, ["\"#e03131\"", "\"#ffc9c9\"", "\"hachure\"", "\"dashed\"", "4"]);
    drawing.look(&one, Look { fill: Some(Fill::None), ..Look::default() });
    assert!(!drawing.thing("full").unwrap().is_filled());
    assert_eq!(Color::of(drawing.thing("full").unwrap()), Some(Color::Red));
}

#[test]
fn grips_are_at_the_edge_and_the_nearest_one_counts() {
    let mut drawing = three();
    drawing.draw_line("line", Kind::Line, [[0., 300.], [100., 300.]]);
    let one = ids(["hollow"]);
    assert_eq!(drawing.grips(&one, 20.).len(), 9);
    assert_eq!(drawing.grip_at([98., 97.], 8., &one, 20.), Some(Grip::Size([1, 1])));
    assert_eq!(drawing.grip_at([50., -19.], 8., &one, 20.), Some(Grip::Turn));
    assert_eq!(drawing.grip_at([50., 50.], 8., &one, 20.), None);
    assert_eq!(drawing.grip_at([99., 300.], 8., &ids(["line"]), 20.), Some(Grip::Point(1)));
    drawing.turn(&one, FRAC_PI_2);
    assert_eq!(drawing.grip_at([119., 50.], 8., &one, 20.), Some(Grip::Turn));
}
