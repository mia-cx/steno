#![allow(dead_code)]

use std::collections::HashSet;

use steno_board::{Drawing, Kind, Rect, Thing};

/// The generator that Knuth gives for MMIX. The upper bits are the random ones.
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % most
    }

    pub fn one_of<T: Clone>(&mut self, all: &[T]) -> Option<T> {
        (!all.is_empty()).then(|| all[self.below(all.len())].clone())
    }

    /// Up to this far to both sides.
    pub fn about(&mut self, far: usize) -> f64 {
        self.below(2 * far) as f64 - far as f64
    }
}

pub fn ids<'a>(all: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    all.into_iter().map(str::to_owned).collect()
}

/// A box with a text, 100 wide and 60 high.
pub fn add_box(drawing: &mut Drawing, id: &str, text: &str, [x, y]: [f64; 2]) {
    drawing.draw(id, Kind::Box, Rect::new([x, y], [100., 60.]));
    drawing.write(id, text);
}

pub fn texts(drawing: &Drawing) -> Vec<String> {
    let all = drawing.things().filter(|thing| thing.holder().is_none() && thing.kind() != Kind::Arrow);
    all.map(|thing| drawing.words(thing.id()).to_owned()).collect()
}

/// `Shop > Mail: order`
pub fn arrows(drawing: &Drawing) -> Vec<String> {
    let all = drawing.things().filter(|thing| thing.kind() == Kind::Arrow);
    let show = |arrow: &Thing| {
        let [from, to] = arrow.ends().map(|end| end.map_or("nothing", |end| drawing.words(end)));
        let words = drawing.words(arrow.id());
        format!("{from} > {to}{}{words}", if words.is_empty() { "" } else { ": " })
    };
    all.map(show).collect()
}

pub fn rect(drawing: &Drawing, id: &str) -> Rect {
    drawing.thing(id).unwrap_or_else(|| panic!("no {id} in {}", drawing.file())).rect()
}

/// Everything that has to be true of any board, whatever happened to it.
pub fn check(drawing: &Drawing, told: &str) {
    let all: Vec<_> = drawing.things().collect();
    let known: HashSet<_> = all.iter().map(|thing| thing.id()).collect();
    assert_eq!(known.len(), all.len(), "{told}");
    for thing in &all {
        let id = thing.id();
        let needs: Vec<_> = thing.ends().into_iter().flatten().chain(thing.holder()).collect();
        for need in &needs {
            let bound = drawing.thing(need).unwrap_or_else(|| panic!("{id} has lost {need}, {told}"));
            let knows = bound.get("boundElements").and_then(|all| all.as_array()).into_iter().flatten();
            assert_eq!(knows.filter(|bound| bound["id"] == id).count(), 1, "{need} and {id}, {told}");
        }
        for bound in thing.get("boundElements").and_then(|all| all.as_array()).into_iter().flatten() {
            let bound = drawing.thing(bound["id"].as_str().unwrap());
            let bound = bound.unwrap_or_else(|| panic!("{id} knows something that is gone, {told}"));
            assert!(bound.ends().contains(&Some(id)) || bound.holder() == Some(id), "{id} and {}, {told}", bound.id());
        }
        assert!(thing.group().is_none_or(|group| known.contains(group)), "{id} has lost its group, {told}");
        // A text is in the middle of its box, and both ends of an arrow are at its boxes.
        let holder = thing.holder().and_then(|holder| drawing.thing(holder));
        if let Some(holder) = holder.filter(|holder| holder.kind() != Kind::Arrow) {
            let [now, there] = [thing.rect().middle(), holder.rect().middle()];
            // Excalidraw rounds some of its numbers.
            assert!((now[0] - there[0]).hypot(now[1] - there[1]) < 0.6, "{id} isn't in {}, {told}", holder.id());
            let room = holder.rect().size()[1] - thing.rect().size()[1];
            assert!(room >= 0., "{id} is too high for {}, {told}", holder.id());
        }
        let points = thing.points();
        for (end, point) in thing.ends().into_iter().zip([points.first(), points.last()]) {
            if let Some((end, point)) = end.and_then(|end| drawing.thing(end)).zip(point) {
                let far = end.outline().distance_to(*point);
                let is_near = far < 25. || end.outline().holds(*point);
                assert!(is_near, "{id} is {far} away from {}, {told}\n{thing:?}\n{end:?}", end.id());
            }
        }
    }
}
