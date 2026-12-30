//! What is under the pointer, and what a press selects. These are the rules of Markup in Wadjet, which has them from
//! Illustrator.

use crate::{
    drawing::Drawing,
    hand::Grip,
    shape::{Point, Rect, distance},
    thing::{Kind, Thing},
};

/// What the drag after a press does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    /// It moves everything that is selected.
    Move,
    /// It draws a box around things to select them.
    Select,
    /// That press only took something out of the selection.
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Press {
    pub selected: Vec<String>,
    pub drag: Drag,
}

impl Drawing {
    /// Whether a point is on something: on its line, or inside when that is painted or has a text. The empty middle of a shape
    /// is empty board. `near` is how far next to a line still counts.
    pub fn is_on(&self, thing: &Thing, point: Point, near: f64) -> bool {
        let near = near + thing.number_of("strokeWidth") / 2.;
        let is_arrow = thing.kind() == Kind::Arrow;
        if is_arrow && self.label(thing.id()).is_some_and(|label| label.rect().has(point)) {
            return true;
        }
        if !thing.bounds().wider(near).has(point) {
            return false;
        }
        let outline = thing.outline();
        let is_whole = match thing.kind() {
            Kind::Text | Kind::Picture | Kind::Other => true,
            Kind::Group | Kind::Arrow => false,
            _ => thing.is_filled() || self.label(thing.id()).is_some(),
        };
        is_whole && outline.holds(point) || outline.distance_to(point) <= near
    }

    /// What can be selected, from the top. A text in something stands for that.
    fn choices(&self) -> impl DoubleEndedIterator<Item = &Thing> {
        self.things().filter(|thing| !thing.is_locked() && thing.holder().is_none())
    }

    /// The topmost thing under the pointer.
    pub fn hit(&self, point: Point, near: f64) -> Option<&Thing> {
        self.choices().rev().find(|thing| self.is_on(thing, point, near))
    }

    /// A press while these are selected. One on something selected keeps all of them, so the drag moves them all. With Shift, it
    /// takes the thing in or out.
    pub fn press(&self, point: Point, near: f64, selected: &[String], shift: bool) -> Press {
        let is_selected = |thing: &Thing| selected.iter().any(|id| id == thing.id());
        let mut under = self.choices().rev().filter(|thing| self.is_on(thing, point, near));
        let first = under.next();
        let top = if shift {
            first
        } else {
            first.filter(|thing| is_selected(thing)).or(under.find(|thing| is_selected(thing))).or(first)
        };
        let Some(hit) = top else {
            return Press { selected: if shift { selected.to_vec() } else { Vec::new() }, drag: Drag::Select };
        };
        let id = hit.id().to_owned();
        match (is_selected(hit), shift) {
            (true, false) => Press { selected: selected.to_vec(), drag: Drag::Move },
            (true, true) => Press {
                selected: selected.iter().filter(|other| **other != id).cloned().collect(),
                drag: Drag::Nothing,
            },
            (false, true) => Press { selected: selected.iter().cloned().chain([id]).collect(), drag: Drag::Move },
            (false, false) => Press { selected: vec![id], drag: Drag::Move },
        }
    }

    /// Everything that a box drawn from one point to another touches, from the bottom. With Shift, it comes to what is selected.
    pub fn select(&self, [from, to]: [Point; 2], selected: &[String], shift: bool) -> Vec<String> {
        let rect = Rect::new(from, [0., 0.]).with(Rect::new(to, [0., 0.]));
        let touches = |thing: &&Thing| {
            let outline = thing.outline();
            let is_whole = thing.is_filled() || matches!(thing.kind(), Kind::Text | Kind::Picture | Kind::Other);
            outline.touches(rect) || is_whole && outline.holds(rect.middle())
        };
        let touched = self.choices().filter(touches).map(|thing| thing.id().to_owned());
        let mut all = if shift { selected.to_vec() } else { Vec::new() };
        for id in touched {
            if !all.contains(&id) {
                all.push(id);
            }
        }
        all
    }

    /// The grips of what is selected, with where they are. The one to turn it is this far above.
    pub fn grips(&self, selected: &[String], above: f64) -> Vec<(Grip, Point)> {
        let one = if let [id] = selected { self.thing(id) } else { None };
        if let Some(line) = one.filter(|thing| matches!(thing.kind(), Kind::Arrow | Kind::Line)) {
            let turned = |point| crate::shape::turn(point, line.angle(), line.rect().middle());
            return line.points().into_iter().enumerate().map(|(at, point)| (Grip::Point(at), turned(point))).collect();
        }
        let angle = one.map_or(0., Thing::angle);
        let Some(rect) = one.map(Thing::rect).or_else(|| self.bounds(selected)) else { return Vec::new() };
        let sides = [[-1, -1], [1, -1], [1, 1], [-1, 1], [0, -1], [1, 0], [0, 1], [-1, 0]];
        let sized = sides.map(|side: [i8; 2]| (Grip::Size(side), rect.at(side.map(|side| 0.5 + f64::from(side) / 2.))));
        let is_group = one.is_some_and(|thing| thing.kind() == Kind::Group);
        let turns = (!is_group).then_some((Grip::Turn, [rect.middle()[0], rect.y - above]));
        let turned = |(grip, point)| (grip, crate::shape::turn(point, angle, rect.middle()));
        sized.into_iter().chain(turns).map(turned).collect()
    }

    /// The grip under the pointer, or the nearest one that is near enough.
    pub fn grip_at(&self, point: Point, near: f64, selected: &[String], above: f64) -> Option<Grip> {
        let grips = self.grips(selected, above).into_iter().map(|(grip, at)| (grip, distance(at, point)));
        grips.filter(|(_, far)| *far <= near).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(grip, _)| grip)
    }
}
