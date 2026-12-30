//! Lets things line up: while somebody moves one, and afterwards for what is selected.
//!
//! The rules for snapping are those of Markup in Wadjet. Whoever holds the key that turns it off just doesn't ask.

use crate::{
    drawing::Drawing,
    hand::Grip,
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

/// A place on one axis, with how far the thing there reaches on the other one.
#[derive(Clone, Copy)]
struct Edge {
    at: f64,
    reach: [f64; 2],
}

/// Both sides and the middle.
fn edges(rect: Rect, axis: usize) -> [Edge; 3] {
    let (sides, reach) = ([[rect.x, rect.right], [rect.y, rect.bottom]], [[rect.y, rect.bottom], [rect.x, rect.right]]);
    let [low, high] = sides[axis];
    [low, f64::midpoint(low, high), high].map(|at| Edge { at, reach: reach[axis] })
}

impl Drawing {
    /// Snaps a move of these to the sides and middles of what is `in_view`. `near` is how far that may be.
    pub fn snap_shift(&self, ids: &[String], by: Point, in_view: Rect, near: f64) -> Snap {
        let all = self.together(ids);
        let Some(rect) = self.bounds(ids).map(|rect| rect.moved(by)) else { return Snap { by, lines: Vec::new() } };
        self.snap([edges(rect, 0).to_vec(), edges(rect, 1).to_vec()], by, &all, in_view, near)
    }

    /// The same for a pull at a side or a corner of what is selected. A turn, and something that is turned, don't snap.
    pub fn snap_pull(&self, ids: &[String], grip: Grip, by: Point, in_view: Rect, near: f64) -> Snap {
        let upright =
            Some(ids).filter(|ids| ids.iter().all(|id| self.thing(id).is_some_and(|thing| thing.angle() == 0.)));
        let (Grip::Size(sides), Some(rect)) = (grip, upright.and_then(|ids| self.bounds(ids))) else {
            return Snap { by, lines: Vec::new() };
        };
        let rect = rect.moved(by);
        let pulled = [0, 1].map(|axis| {
            let edges = edges(rect, axis);
            match sides[axis] {
                -1 => vec![edges[0]],
                1 => vec![edges[2]],
                _ => Vec::new(),
            }
        });
        self.snap(pulled, by, ids, in_view, near)
    }

    /// The same for a point, such as the corner of something new. `by` is that point.
    pub fn snap_point(&self, point: Point, in_view: Rect, near: f64) -> Snap {
        let edges = [0, 1].map(|axis| vec![edges(Rect::new(point, [0., 0.]), axis)[0]]);
        self.snap(edges, point, &[], in_view, near)
    }

    fn snap(&self, moving: [Vec<Edge>; 2], by: Point, without: &[String], in_view: Rect, near: f64) -> Snap {
        let counts =
            |thing: &&Thing| thing.holder().is_none() && !thing.kind().has_points() && thing.bounds().overlaps(in_view);
        let is_moving = |thing: &Thing| without.iter().any(|id| id == thing.id());
        let others: Vec<Rect> =
            self.things().filter(counts).filter(|thing| !is_moving(thing)).map(Thing::bounds).collect();
        // The nearest one on each axis. When two are as near, the lower one counts.
        let found = [0, 1].map(|axis| {
            let mut best: Option<(f64, Edge, Edge)> = None;
            for other in others.iter().flat_map(|rect| edges(*rect, axis)) {
                for edge in &moving[axis] {
                    let off = other.at - edge.at;
                    if off.abs() <= near && best.is_none_or(|(least, ..)| off.abs() < least.abs()) {
                        best = Some((off, *edge, other));
                    }
                }
            }
            best
        });
        let off = found.map(|found| found.map_or(0., |(off, ..)| off));
        let lines = found.into_iter().enumerate().filter_map(|(axis, found)| {
            let (_, edge, other) = found?;
            // The other axis can have moved it too.
            let own = edge.reach.map(|end| end + off[1 - axis]);
            let ends = [own[0].min(other.reach[0]), own[1].max(other.reach[1])];
            Some(ends.map(|end| if axis == 0 { [other.at, end] } else { [end, other.at] }))
        });
        Snap { lines: lines.collect(), by: [by[0] + off[0], by[1] + off[1]] }
    }

    /// Lines up everything that is selected with the outermost of it, or in the middle. What goes together stays as it is.
    pub fn align(&mut self, ids: &[String], how: Align) {
        let units = self.units(ids);
        let Some(all) = units.iter().map(|(_, rect)| *rect).reduce(Rect::with) else { return };
        for (ids, rect) in units {
            let by = match how {
                Align::Left => [all.x - rect.x, 0.],
                Align::Center => [all.middle()[0] - rect.middle()[0], 0.],
                Align::Right => [all.right - rect.right, 0.],
                Align::Top => [0., all.y - rect.y],
                Align::Middle => [0., all.middle()[1] - rect.middle()[1]],
                Align::Bottom => [0., all.bottom - rect.bottom],
            };
            if by != [0., 0.] {
                self.shift(&ids, by);
            }
        }
    }

    /// Leaves as much between each of these and the next one, from left to right or from top to bottom. The outer ones stay
    /// where they are.
    pub fn spread(&mut self, ids: &[String], goes_down: bool) {
        let axis = usize::from(goes_down);
        let mut units = self.units(ids);
        units.sort_by(|(_, a), (_, b)| a.middle()[axis].total_cmp(&b.middle()[axis]));
        let Some(all) = units.iter().map(|(_, rect)| *rect).reduce(Rect::with).filter(|_| units.len() > 2) else {
            return;
        };
        let used: f64 = units.iter().map(|(_, rect)| rect.size()[axis]).sum();
        let between = (all.size()[axis] - used) / (units.len() - 1) as f64;
        let mut at = [all.x, all.y][axis];
        for (ids, rect) in units {
            let mut by = [0., 0.];
            by[axis] = at - [rect.x, rect.y][axis];
            at += rect.size()[axis] + between;
            if by != [0., 0.] {
                self.shift(&ids, by);
            }
        }
    }

    /// What is selected, in parts that move as one. Attached arrows aren't a part, because they follow.
    fn units(&self, ids: &[String]) -> Vec<(Vec<String>, Rect)> {
        let mut units: Vec<(Vec<String>, Rect)> = Vec::new();
        for id in ids {
            let is_led =
                self.thing(id).is_none_or(|thing| thing.kind() == Kind::Arrow && thing.needs().next().is_some());
            // One in a frame that is selected goes with that.
            let is_inside = self.thing(id).and_then(Thing::group).is_some_and(|group| ids.iter().any(|id| id == group));
            if is_led || is_inside || units.iter().any(|(unit, _)| unit.contains(id)) {
                continue;
            }
            let unit = self.mates(std::slice::from_ref(id));
            let rect = self.bounds(&unit).unwrap_or_default();
            units.push((unit, rect));
        }
        units
    }
}
