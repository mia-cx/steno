//! Where everything on a whiteboard goes, from its canvas file. It measures in the units of the board, which are points when
//! nothing is zoomed.
use crate::calls::step::{text, things};
use serde_json::{Map, Value};
use std::collections::HashSet;

pub type Spot = [f32; 2];

/// The text of a box.
pub const TEXT: f32 = 14.;
pub const LINE: f32 = 20.;
/// The names of groups and the words on arrows.
pub const SMALL: f32 = 12.;
const SMALL_LINE: f32 = 18.;
/// How wide a letter of that size is at most, on average.
const LETTER: f32 = 6.6;
/// Longer words on an arrow end in dots.
const LONGEST: f32 = 180.;
/// From the corner of a group to its name.
const NAME: Spot = [12., 6.];
/// Around everything when all of it shows.
const MARGIN: f32 = 32.;
const SCALES: [f32; 2] = [0.1, 2.];
/// Texts are still easy to read at this one.
const READABLE: f32 = 0.8;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub at: Spot,
    pub size: Spot,
}

impl Rect {
    pub fn middle(&self) -> Spot {
        [0, 1].map(|way| self.at[way] + self.size[way] / 2.)
    }

    pub fn holds(&self, spot: Spot) -> bool {
        [0, 1].iter().all(|way| (self.at[*way]..=self.at[*way] + self.size[*way]).contains(&spot[*way]))
    }

    fn contains(&self, other: &Self) -> bool {
        self.holds(other.at) && self.holds([0, 1].map(|way| other.at[way] + other.size[way]))
    }

    fn touches(&self, other: &Self) -> bool {
        let is_beside = |way: usize| {
            self.at[way] < other.at[way] + other.size[way] && other.at[way] < self.at[way] + self.size[way]
        };
        is_beside(0) && is_beside(1)
    }

    fn with(self, other: Self) -> Self {
        let at = [0, 1].map(|way| self.at[way].min(other.at[way]));
        let end = [0, 1].map(|way| (self.at[way] + self.size[way]).max(other.at[way] + other.size[way]));
        Self { at, size: [end[0] - at[0], end[1] - at[1]] }
    }

    /// The middle of a side, and the way out from there.
    pub fn side(&self, side: Side) -> (Spot, Spot) {
        let ([x, y], [middle, center]) = (self.at, self.middle());
        match side {
            Side::Top => ([middle, y], [0., -1.]),
            Side::Bottom => ([middle, y + self.size[1]], [0., 1.]),
            Side::Left => ([x, center], [-1., 0.]),
            Side::Right => ([x + self.size[0], center], [1., 0.]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    pub const ALL: [Self; 4] = [Self::Top, Self::Right, Self::Bottom, Self::Left];

    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::Left => "left",
        }
    }

    /// The side of a box that looks at this spot. Boxes are wide, so what is above or below counts first.
    pub fn towards(rect: &Rect, spot: Spot) -> Self {
        let [x, y] = [0, 1].map(|way| spot[way] - rect.middle()[way]);
        match () {
            () if y > rect.size[1] / 2. => Self::Bottom,
            () if y < -rect.size[1] / 2. => Self::Top,
            () if x > 0. => Self::Right,
            () => Self::Left,
        }
    }
}

/// A box or a group.
#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    pub id: String,
    pub text: String,
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arrow {
    pub id: String,
    pub ends: [String; 2],
    pub text: String,
    pub curve: Curve,
    pub label: Rect,
}

/// The start, two places that bend it, and the end with the head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve(pub [Spot; 4]);

impl Curve {
    pub fn between(from: (Spot, Spot), to: (Spot, Spot)) -> Self {
        let far = (from.0[0] - to.0[0]).hypot(from.0[1] - to.0[1]);
        let bend = |(at, out): (Spot, Spot)| [0, 1].map(|way| at[way] + out[way] * (far / 2.).clamp(24., 160.));
        Self([from.0, bend(from), bend(to), to.0])
    }

    pub fn at(&self, part: f32) -> Spot {
        let rest = 1. - part;
        let shares = [rest.powi(3), 3. * rest * rest * part, 3. * rest * part * part, part.powi(3)];
        [0, 1].map(|way| self.0.iter().zip(shares).map(|(spot, share)| spot[way] * share).sum())
    }

    /// The three corners of the head.
    pub fn head(&self, size: f32) -> [Spot; 3] {
        let [.., bend, end] = self.0;
        let far = (end[0] - bend[0]).hypot(end[1] - bend[1]).max(f32::EPSILON);
        let [x, y] = [0, 1].map(|way| (end[way] - bend[way]) / far * size);
        [end, [end[0] - x - y / 2., end[1] - y + x / 2.], [end[0] - x + y / 2., end[1] - y - x / 2.]]
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    pub groups: Vec<Thing>,
    pub boxes: Vec<Thing>,
    pub arrows: Vec<Arrow>,
}

fn number(thing: &Map<String, Value>, field: &str) -> f32 {
    thing.get(field).and_then(Value::as_f64).unwrap_or(0.) as f32
}

fn width(words: &str) -> f32 {
    let letters: usize = words.chars().map(|letter| if letter.is_ascii() { 1 } else { 2 }).sum();
    (letters as f32 * LETTER).min(LONGEST)
}

/// Where the name of a group stands.
pub fn name(group: &Thing) -> Rect {
    let at = [0, 1].map(|way| group.rect.at[way] + NAME[way]);
    let room = (group.rect.size[0] - 2. * NAME[0]).max(LETTER);
    Rect { at, size: [(width(&group.text) * 1.15 + 14.).min(room), SMALL_LINE] }
}

impl Drawing {
    pub fn of(file: &Value) -> Self {
        let mut this = Self::default();
        for node in things(file, "nodes") {
            let is_group = text(node, "type") == "group";
            let words = text(node, if is_group { "label" } else { "text" });
            let rect = Rect {
                at: ["x", "y"].map(|field| number(node, field)),
                size: ["width", "height"].map(|field| number(node, field)),
            };
            let thing = Thing { id: text(node, "id").into(), text: words.into(), rect };
            if is_group { this.groups.push(thing) } else { this.boxes.push(thing) }
        }
        for edge in things(file, "edges") {
            let ends = ["fromNode", "toNode"].map(|end| text(edge, end).to_owned());
            let [Some(from), Some(to)] = ends.each_ref().map(|id| this.find(id)) else { continue };
            let (from, to) = (from.rect, to.rect);
            let side = |field, rect: &Rect, other: &Rect| {
                let wanted = Side::ALL.into_iter().find(|side| side.name() == text(edge, field));
                rect.side(wanted.unwrap_or_else(|| Side::towards(rect, other.middle())))
            };
            let curve = Curve::between(side("fromSide", &from, &to), side("toSide", &to, &from));
            let words = text(edge, "label").to_owned();
            let label = this.place_label(&curve, &words, [&from, &to]);
            this.arrows.push(Arrow { id: text(edge, "id").into(), ends, text: words, curve, label });
        }
        this
    }

    pub fn find(&self, id: &str) -> Option<&Thing> {
        self.boxes.iter().chain(&self.groups).find(|thing| thing.id == id)
    }

    /// The words of an arrow stand on it, as near to its middle as they can without covering a name, a box or other words.
    fn place_label(&self, curve: &Curve, words: &str, ends: [&Rect; 2]) -> Rect {
        let size = if words.is_empty() { [SMALL_LINE; 2] } else { [width(words) + 12., SMALL_LINE] };
        let names: Vec<_> = self.groups.iter().map(name).collect();
        let others: Vec<_> =
            self.arrows.iter().filter(|arrow| !arrow.text.is_empty()).map(|arrow| arrow.label).collect();
        let place = |step: i32| {
            // 0, 1, -1, 2, -2 and so on.
            let away = if step % 2 == 0 { -step / 2 } else { (step + 1) / 2 };
            let middle = curve.at(0.5 + away as f32 * 0.04);
            Rect { at: [0, 1].map(|way| middle[way] - size[way] / 2.), size }
        };
        // Whoever reads a name has nothing else to find out which part this is, so that counts most.
        let cost = |label: &Rect| {
            let count = |all: &mut dyn Iterator<Item = &Rect>| all.filter(|there| there.touches(label)).count();
            let own = count(&mut ends.into_iter());
            let boxes = count(&mut self.boxes.iter().map(|thing| &thing.rect));
            count(&mut names.iter()) * 100 + (boxes + own + count(&mut others.iter())) * 10
        };
        (0..23).map(place).min_by_key(cost).expect("there are places")
    }

    /// Around everything there is.
    pub fn whole(&self) -> Option<Rect> {
        let things = self.groups.iter().chain(&self.boxes).map(|thing| thing.rect);
        things.chain(self.arrows.iter().map(|arrow| arrow.label)).reduce(Rect::with)
    }

    /// A group with all that is in it.
    pub fn with_inside(&self, id: &str) -> Vec<String> {
        let mut ids = HashSet::from([id.to_owned()]);
        if let Some(group) = self.groups.iter().find(|group| group.id == id) {
            let all = self.boxes.iter().chain(&self.groups);
            ids.extend(all.filter(|thing| group.rect.contains(&thing.rect)).map(|thing| thing.id.clone()));
        }
        let mut ids: Vec<_> = ids.into_iter().collect();
        ids.sort();
        ids
    }
}

/// Which part of the board shows, and how large.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// What is in the top left corner.
    pub corner: Spot,
    pub scale: f32,
}

impl View {
    /// Shows everything, and nothing larger than it is.
    pub fn all(whole: Option<Rect>, room: Spot) -> Self {
        let whole = whole.unwrap_or_default();
        let fits = |way: usize| (room[way] - 2. * MARGIN).max(1.) / whole.size[way].max(1.);
        let scale = fits(0).min(fits(1)).min(1.);
        Self { corner: [0, 1].map(|way| whole.middle()[way] - room[way] / 2. / scale), scale }
    }

    /// Everything when that can be read, and otherwise as much as there is room for, from the top left corner.
    pub fn first(whole: Option<Rect>, room: Spot) -> Self {
        let all = Self::all(whole, room);
        let scale = all.scale.max(READABLE);
        let whole = whole.unwrap_or_default();
        let corner = [0, 1].map(|way| {
            let fits = whole.size[way] * scale + 2. * MARGIN <= room[way];
            let middle = whole.middle()[way] - room[way] / 2. / scale;
            if fits { middle } else { whole.at[way] - MARGIN / scale }
        });
        Self { corner, scale }
    }

    pub fn to_screen(self, spot: Spot) -> Spot {
        [0, 1].map(|way| (spot[way] - self.corner[way]) * self.scale)
    }

    pub fn to_board(self, spot: Spot) -> Spot {
        [0, 1].map(|way| spot[way] / self.scale + self.corner[way])
    }

    pub fn moved(self, by: Spot) -> Self {
        Self { corner: [0, 1].map(|way| self.corner[way] - by[way] / self.scale), ..self }
    }

    /// Zooms this many times, and what is at `spot` on the screen stays there.
    pub fn zoomed(self, times: f32, spot: Spot) -> Self {
        // All of a huge board can be smaller than that already.
        let least = self.scale.min(SCALES[0]);
        let (there, scale) = (self.to_board(spot), (self.scale * times).clamp(least, SCALES[1]));
        Self { corner: [0, 1].map(|way| there[way] - spot[way] / scale), scale }
    }

    /// Moves just so far that all of this is in sight.
    pub fn showing(self, rect: Rect, room: Spot) -> Self {
        let mut corner = self.corner;
        for way in [0, 1] {
            let (start, end) = (rect.at[way] - MARGIN, rect.at[way] + rect.size[way] + MARGIN);
            corner[way] = corner[way].max(end - room[way] / self.scale).min(start);
        }
        Self { corner, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use serde_json::json;

    fn node(kind: &str, id: &str, text: &str, [x, y, width, height]: [i64; 4]) -> Value {
        let field = if kind == "group" { "label" } else { "text" };
        json!({ "id": id, "type": kind, field: text, "x": x, "y": y, "width": width, "height": height })
    }

    #[test]
    fn words_on_an_arrow_make_room_for_the_name_of_a_group() {
        // The arrow comes in from above, and its middle is right where the name stands.
        for x in -200..200 {
            let file = json!({
                "nodes": [
                    node("group", "g", "Everything in the garden", [0, 176, 320, 200]),
                    node("text", "a", "Tap", [x, 0, 260, 60]),
                    node("text", "b", "Beds", [30, 300, 260, 60]),
                ],
                "edges": [{ "id": "e", "fromNode": "a", "toNode": "b", "label": "when it is dry" }],
            });
            let drawing = Drawing::of(&file);
            let label = drawing.arrows[0].label;
            assert!(!label.touches(&name(&drawing.groups[0])), "{x}: {label:?}");
            assert!(drawing.boxes.iter().all(|there| !there.rect.touches(&label)), "{x}: {label:?}");
        }
    }

    #[test]
    fn an_arrow_leaves_on_the_side_of_the_other_box() {
        let rect = |x: f32, y: f32| Rect { at: [x, y], size: [260., 60.] };
        for (other, side) in [
            (rect(0., 200.), Side::Bottom),
            (rect(300., 200.), Side::Bottom),
            (rect(0., -200.), Side::Top),
            (rect(400., 10.), Side::Right),
            (rect(-400., 10.), Side::Left),
        ] {
            assert_eq!(Side::towards(&rect(0., 0.), other.middle()), side);
        }
        let line = Curve::between(rect(0., 0.).side(Side::Bottom), rect(0., 200.).side(Side::Top));
        assert_eq!((line.at(0.), line.at(1.)), ([130., 60.], [130., 200.]));
        let [tip, left, right] = line.head(8.);
        assert_eq!((tip, left[1], right[1]), ([130., 200.], 192., 192.));
    }

    #[test]
    fn all_of_the_board_shows_at_once_and_zooming_keeps_the_place() {
        let whole = Rect { at: [-500., 100.], size: [3_000., 900.] };
        let huge = Rect { at: [-9_000., 0.], size: [60_000., 90_000.] };
        for (room, whole) in
            [([640., 300.], whole), ([300., 900.], whole), ([4_000., 4_000.], whole), ([300., 900.], huge)]
        {
            let view = View::all(Some(whole), room);
            assert!(view.zoomed(1.1, [0., 0.]).scale > view.scale, "it can go on from there");
            let end = [0, 1].map(|way| whole.at[way] + whole.size[way]);
            let (start, end) = (view.to_screen(whole.at), view.to_screen(end));
            assert!([0, 1].iter().all(|way| start[*way] >= 0. && end[*way] <= room[*way]), "{start:?} {end:?}");
            assert!(view.scale <= 1.);
            // At first it can be read, from the beginning.
            let view = View::first(Some(whole), room);
            let start = view.to_screen(whole.at);
            assert!(view.scale >= READABLE && start.iter().all(|at| *at >= MARGIN - 0.01), "{start:?}");
        }
        let view = View { corner: [10., 20.], scale: 0.5 };
        let there = view.to_board([100., 100.]);
        let zoomed = view.zoomed(1.7, [100., 100.]);
        let now = zoomed.to_screen(there);
        assert!(now.iter().all(|at| (at - 100.).abs() < 0.01), "{now:?}");
        let rect = Rect { at: [900., 20.], size: [100., 100.] };
        let shown = view.showing(rect, [200., 200.]);
        assert!(shown.to_screen(rect.at)[0] >= 0. && shown.to_screen([1_000., 120.])[0] <= 200.);
    }
}
