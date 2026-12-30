//! What is under the pointer, and what a press selects. These are the rules of Markup in Wadjet, which has them from
//! Illustrator.

use std::collections::HashSet;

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
        self.is_touched(thing, [point, point], near)
    }

    /// Whether a straight pull comes this near to a thing or to its text.
    fn is_touched(&self, thing: &Thing, line: [Point; 2], near: f64) -> bool {
        // The text in a box is inside of that anyway.
        let label = Some(thing).filter(|thing| thing.kind() == Kind::Arrow).and_then(|thing| self.label(thing.id()));
        if label.is_some_and(|label| label.is_touched(line, near, || true)) {
            return true;
        }
        let is_whole = || match thing.kind() {
            Kind::Text | Kind::Picture | Kind::Other => true,
            Kind::Group | Kind::Arrow => false,
            _ => thing.is_filled() || self.label(thing.id()).is_some(),
        };
        thing.is_touched(line, near, is_whole)
    }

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
        // What goes together is selected together.
        let mates = self.mates(&[hit.id().to_owned()]);
        let is_mate = |id: &String| mates.contains(id);
        match (is_selected(hit), shift) {
            (true, false) => Press { selected: selected.to_vec(), drag: Drag::Move },
            (true, true) => Press {
                selected: selected.iter().filter(|other| !is_mate(other)).cloned().collect(),
                drag: Drag::Nothing,
            },
            (false, true) => {
                let others = selected.iter().filter(|other| !is_mate(other)).cloned();
                Press { selected: others.chain(mates.iter().cloned()).collect(), drag: Drag::Move }
            }
            (false, false) => Press { selected: mates, drag: Drag::Move },
        }
    }

    /// Everything that a box drawn from one point to another touches, from the bottom. With Shift, it comes to what is selected.
    pub fn select(&self, [from, to]: [Point; 2], selected: &[String], shift: bool) -> Vec<String> {
        let rect = Rect::new(from, [0., 0.]).with(Rect::new(to, [0., 0.]));
        let touches = |thing: &&Thing| {
            let edge = thing.edge();
            let is_whole = thing.is_filled() || matches!(thing.kind(), Kind::Text | Kind::Picture | Kind::Other);
            let is_ink = thing.kind() == Kind::Stroke && edge.covers(rect.middle());
            edge.touches(rect) || is_ink || is_whole && thing.outline().holds(rect.middle())
        };
        let mut all = if shift { selected.to_vec() } else { Vec::new() };
        let known: HashSet<_> = all.iter().cloned().collect();
        let touched = self.choices().filter(touches).map(Thing::id).filter(|id| !known.contains(*id));
        all.extend(touched.map(str::to_owned));
        self.mates(&all)
    }

    /// The grips of what is selected, with where they are. The one to turn it is this far above.
    pub fn grips(&self, selected: &[String], above: f64) -> Vec<(Grip, Point)> {
        let one = if let [id] = selected { self.thing(id) } else { None };
        if let Some(line) = one.filter(|thing| matches!(thing.kind(), Kind::Arrow | Kind::Line)) {
            let turned = |point| crate::shape::turn(point, line.angle(), line.rect().middle());
            let points: Vec<_> = line.points().iter().copied().map(turned).collect();
            let last = points.len().saturating_sub(1);
            let has_corners = line.has_corners();
            let is_free = |at: usize| !has_corners || at == 0 || at == last;
            let ends = points.iter().copied().enumerate().filter(|(at, _)| is_free(*at));
            let between = points.windows(2).enumerate().filter(|(at, _)| !has_corners || *at > 0 && at + 1 < last);
            let between = between.map(|(at, pair)| (Grip::Between(at), crate::shape::along([pair[0], pair[1]], 0.5)));
            return ends.map(|(at, point)| (Grip::Point(at), point)).chain(between).collect();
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

/// One pull of the eraser. It takes whole things, and all that it touched is one step in the end.
///
/// The window shows [`Self::touched`] in a paler color, and takes them away with [`Drawing::delete`] when the owner lets go. A
/// group only goes with a click on its frame. Whoever cleans up inside doesn't mean that.
#[derive(Clone, Debug)]
pub struct Eraser {
    size: f64,
    start: Point,
    last: Point,
    has_moved: bool,
    touched: Vec<String>,
    /// The same, to find one quickly.
    known: HashSet<String>,
}

/// A hand that trembles this much still clicks.
const TREMBLE: f64 = 2.;

impl Eraser {
    /// `size` is how far it reaches to every side.
    pub fn new(drawing: &Drawing, at: Point, size: f64) -> Self {
        let mut eraser =
            Self { size, start: at, last: at, has_moved: false, touched: Vec::new(), known: HashSet::new() };
        // A click only takes the topmost thing.
        let mut under = drawing.choices().rev().filter(|thing| drawing.is_touched(thing, [at, at], size));
        eraser.touched = under.next().map(|thing| thing.id().to_owned()).into_iter().collect();
        eraser.known.extend(eraser.touched.iter().cloned());
        eraser
    }

    pub fn pull(&mut self, drawing: &Drawing, to: Point) {
        if !self.has_moved && distance(self.start, to) < TREMBLE {
            return;
        }
        if !std::mem::replace(&mut self.has_moved, true) {
            let is_group = |id: &String| drawing.thing(id).is_some_and(|thing| thing.kind() == Kind::Group);
            self.touched.retain(|id| !is_group(id));
        }
        // All the way from the last place, so that a fast hand leaves nothing out.
        let line = [std::mem::replace(&mut self.last, to), to];
        for thing in drawing.choices().filter(|thing| thing.kind() != Kind::Group) {
            if !self.known.contains(thing.id()) && drawing.is_touched(thing, line, self.size) {
                self.known.insert(thing.id().to_owned());
                self.touched.push(thing.id().to_owned());
            }
        }
    }

    pub fn touched(&self) -> &[String] {
        &self.touched
    }
}
