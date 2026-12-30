//! Lets things line up: while somebody moves one, and afterwards for what is selected.
//!
//! The rules for snapping are those of Markup in Wadjet. Whoever holds the key that turns it off just doesn't ask.

use std::collections::{HashMap, HashSet};

use crate::{
    drawing::Drawing,
    hand::{Grip, Keys, scale},
    shape::{Point, Rect},
    thing::{Kind, Thing},
};

/// Where something snapped to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snap {
    /// What the hand did, with a bit more or less so that it lines up.
    pub by: Point,
    /// The lines to show, each from one end to the other of all that lines up there. At most one that goes down and one across.
    pub lines: Vec<[Point; 2]>,
}

/// How to line things up. The first three are from left to right, and the others from top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
}

/// A side or a middle on one axis, with how far the thing there reaches on the other one.
#[derive(Clone, Copy)]
struct Edge {
    at: f64,
    reach: [f64; 2],
}

/// The sides of a box on one axis.
fn sides_of(rect: Rect, axis: usize) -> [f64; 2] {
    [[rect.x, rect.right], [rect.y, rect.bottom]][axis]
}

/// Both sides and the middle.
fn edges(rect: Rect, axis: usize) -> [Edge; 3] {
    let [low, high] = sides_of(rect, axis);
    [low, f64::midpoint(low, high), high].map(|at| Edge { at, reach: sides_of(rect, 1 - axis) })
}

/// The nearest edge on each axis, and how far it is.
type Found = [Option<(f64, Edge)>; 2];

/// The lines to show for these, along something that ended up here.
fn lines(found: Found, here: Rect) -> Vec<[Point; 2]> {
    let line = |(axis, found): (usize, Option<(f64, Edge)>)| {
        let (_, edge) = found?;
        let own = sides_of(here, 1 - axis);
        let ends = [own[0].min(edge.reach[0]), own[1].max(edge.reach[1])];
        Some(ends.map(|end| if axis == 0 { [edge.at, end] } else { [end, edge.at] }))
    };
    found.into_iter().enumerate().filter_map(line).collect()
}

fn moved(by: Point, found: Found) -> Point {
    [0, 1].map(|axis| by[axis] + found[axis].map_or(0., |(off, _)| off))
}

impl Drawing {
    /// Snaps a move of these to the sides and middles of what is `in_view`. `near` is how far that may be.
    pub fn snap_shift(&self, ids: &[String], by: Point, in_view: Rect, near: f64) -> Snap {
        let Some(rect) = self.moving_bounds(ids) else { return Snap { by, lines: Vec::new() } };
        let own = [0, 1].map(|axis| edges(rect.moved(by), axis).map(|edge| edge.at).to_vec());
        let found = self.nearest(own, &self.together(ids), in_view, near);
        let by = moved(by, found);
        Snap { by, lines: lines(found, rect.moved(by)) }
    }

    /// The same for a pull at a side or a corner of what is selected, with the keys that [`Self::pull`] gets. What keeps its
    /// shape snaps with one of its sides, the one that is nearest. A turn, and something that is turned, don't snap.
    pub fn snap_pull(&self, ids: &[String], grip: Grip, by: Point, keys: Keys, in_view: Rect, near: f64) -> Snap {
        let none = Snap { by, lines: Vec::new() };
        let is_upright = ids.iter().all(|id| self.thing(id).is_some_and(|thing| thing.angle() == 0.));
        let (Grip::Size(sides), Some(rect), true) = (grip, self.bounds(ids), is_upright) else { return none };
        let keys = self.keys_for(ids, sides, keys);
        let grip = rect.at(sides.map(|side| 0.5 + f64::from(side) / 2.));
        let size = |by: Point| scale(rect, sides, [[0., 0.], by], keys);
        let to = |(scale, anchor): (Point, Point), point: Point| {
            [0, 1].map(|axis| anchor[axis] + (point[axis] - anchor[axis]) * scale[axis])
        };
        let (scale, anchor) = size(by);
        let at = to((scale, anchor), grip);
        // A side that isn't pulled stays, and so does what has no width or no height.
        let is_pulled = |axis: usize| sides[axis] != 0 && grip[axis] != anchor[axis];
        let pulled = [0, 1].map(|axis| if is_pulled(axis) { vec![at[axis]] } else { Vec::new() });
        let mut found = self.nearest(pulled, ids, in_view, near);
        let by = if keys.keeps_shape {
            let far = |axis: usize| found[axis].map_or(f64::INFINITY, |(off, _)| off.abs());
            let axis = usize::from(far(1) < far(0));
            found[1 - axis] = None;
            let Some((_, edge)) = found[axis] else { return none };
            // The other side goes as far as the shape wants it.
            let same = (edge.at - anchor[axis]) / (grip[axis] - anchor[axis]);
            let part = |other: usize| if other == axis { same } else { same.abs().copysign(scale[other]) };
            [0, 1].map(|axis| (grip[axis] - anchor[axis]) * (part(axis) - 1.))
        } else {
            moved(by, found)
        };
        // Nothing gets so small that it is gone, so it can stop before it is there.
        let end = to(size(by), grip);
        if (0..2).any(|axis| found[axis].is_some_and(|(_, edge)| (edge.at - end[axis]).abs() > 1e-6)) {
            return none;
        }
        let corners = [[rect.x, rect.y], [rect.right, rect.bottom]].map(|corner| to(size(by), corner));
        Snap { by, lines: lines(found, Rect::around(corners).unwrap_or_default()) }
    }

    /// The same for a point, such as the corner of something new. `by` is that point.
    pub fn snap_point(&self, point: Point, in_view: Rect, near: f64) -> Snap {
        let found = self.nearest(point.map(|at| vec![at]), &[], in_view, near);
        let by = moved(point, found);
        Snap { by, lines: lines(found, Rect::new(by, [0., 0.])) }
    }

    /// Finds the nearest edge for any of these places. When two are as near, the lower one counts.
    fn nearest(&self, places: [Vec<f64>; 2], without: &[String], in_view: Rect, near: f64) -> Found {
        let counts =
            |thing: &&Thing| thing.holder().is_none() && !thing.kind().has_points() && thing.bounds().overlaps(in_view);
        let without: HashSet<_> = without.iter().map(String::as_str).collect();
        let is_moving = |thing: &Thing| without.contains(thing.id());
        let others: Vec<Rect> =
            self.things().filter(counts).filter(|thing| !is_moving(thing)).map(Thing::bounds).collect();
        [0, 1].map(|axis| {
            let mut best: Option<(f64, Edge)> = None;
            for edge in others.iter().flat_map(|rect| edges(*rect, axis)) {
                for place in &places[axis] {
                    let off = edge.at - place;
                    if off.abs() <= near && best.is_none_or(|(least, _)| off.abs() < least.abs()) {
                        best = Some((off, edge));
                    }
                }
            }
            best
        })
    }

    /// Lines up everything that is selected with the outermost of it, or in the middle. What goes together stays as it is.
    pub fn align(&mut self, ids: &[String], how: Align) {
        let units = self.units(ids);
        let Some(all) = units.iter().map(|(_, rect)| *rect).reduce(Rect::with) else { return };
        let way = |rect: Rect| match how {
            Align::Left => [all.x - rect.x, 0.],
            Align::Center => [all.middle()[0] - rect.middle()[0], 0.],
            Align::Right => [all.right - rect.right, 0.],
            Align::Top => [0., all.y - rect.y],
            Align::Middle => [0., all.middle()[1] - rect.middle()[1]],
            Align::Bottom => [0., all.bottom - rect.bottom],
        };
        self.shift_units(units.into_iter().map(|(ids, rect)| (ids, way(rect))));
    }

    fn shift_units(&mut self, units: impl Iterator<Item = (Vec<String>, Point)>) {
        self.shift_each(&units.filter(|(_, by)| *by != [0., 0.]).collect::<Vec<_>>());
    }

    /// Leaves as much between each of these and the next one, from left to right or from top to bottom. The outer two stay where
    /// they are. Without room for the others between them, nothing moves.
    pub fn spread(&mut self, ids: &[String], goes_down: bool) {
        let axis = usize::from(goes_down);
        let mut units = self.units(ids);
        units.sort_by(|(_, a), (_, b)| a.middle()[axis].total_cmp(&b.middle()[axis]));
        let [(_, first), inner @ .., (_, last)] = &units[..] else { return };
        let used: f64 = inner.iter().map(|(_, rect)| rect.size()[axis]).sum();
        let start = sides_of(*first, axis)[1];
        let between = (sides_of(*last, axis)[0] - start - used) / (inner.len() + 1) as f64;
        if between < 0. {
            return;
        }
        let mut at = start;
        let ways = inner.iter().map(|(ids, rect)| {
            let mut by = [0., 0.];
            by[axis] = at + between - sides_of(*rect, axis)[0];
            at += between + rect.size()[axis];
            (ids.clone(), by)
        });
        let ways: Vec<_> = ways.collect();
        self.shift_units(ways.into_iter());
    }

    /// What is selected, in parts that move as one. Attached arrows aren't a part, because they follow.
    fn units(&self, ids: &[String]) -> Vec<(Vec<String>, Rect)> {
        let chosen: HashSet<_> = ids.iter().map(String::as_str).collect();
        let mut bundles: HashMap<&str, Vec<&str>> = HashMap::new();
        for thing in self.things().filter(|thing| thing.holder().is_none()) {
            if let Some(bundle) = thing.bundles().last() {
                bundles.entry(bundle).or_default().push(thing.id());
            }
        }
        let mut units: Vec<(Vec<String>, Rect)> = Vec::new();
        let mut known = HashSet::new();
        for id in ids {
            let Some(thing) = self.thing(id) else { continue };
            let is_led = thing.kind() == Kind::Arrow && thing.needs().next().is_some();
            // One in a frame that is selected goes with that.
            let is_inside = thing.group().is_some_and(|group| chosen.contains(group));
            if is_led || is_inside || known.contains(id.as_str()) {
                continue;
            }
            let mates = thing.bundles().last().and_then(|bundle| bundles.get(bundle)).into_iter().flatten().copied();
            let unit: Vec<_> = [thing.id()].into_iter().chain(mates.filter(|mate| mate != id)).collect();
            known.extend(unit.iter().copied());
            let unit: Vec<_> = unit.into_iter().map(str::to_owned).collect();
            let Some(rect) = self.moving_bounds(&unit) else { continue };
            units.push((unit, rect));
        }
        units
    }
}
