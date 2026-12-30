//! The way of an arrow that only goes straight across and straight down.

use std::{cmp::Reverse, collections::BinaryHeap};

use crate::shape::{Point, Rect};

/// How far it goes from a box before it turns, if there is room.
const AWAY: f64 = 40.;
/// How near it comes to something that it goes around.
const NEAR: f64 = 20.;
/// A corner is as bad as this much more way.
const CORNER: f64 = 60.;

/// One of the four ways to go: right, down, left and up.
pub(crate) type Way = usize;
pub(crate) const WAYS: [Point; 4] = [[1., 0.], [0., 1.], [-1., 0.], [0., -1.]];

/// So many boxes are enough to go around. With more, it takes too long to find a way.
const MOST: usize = 16;

/// The corners from one point to another, both included. It starts and ends straight away from its `own` boxes, and goes around
/// those and `others`.
pub(crate) fn way(ends: [Point; 2], ways: [Way; 2], own: Vec<Rect>, mut others: Vec<Rect>) -> Vec<Point> {
    let mut boxes = own;
    let mut best = None;
    // Most of the others are never in the way. So it only looks again with those that it ran through.
    while let Some(points) = around(ends, ways, &boxes) {
        let runs_through =
            |rect: &mut Rect| points.windows(2).any(|part| line(part[0], part[1]).overlaps_strictly(*rect));
        let hit: Vec<_> = others.extract_if(.., runs_through).collect();
        best = Some(points);
        if hit.is_empty() || boxes.len() + hit.len() > MOST {
            break;
        }
        boxes.extend(hit);
    }
    // Without a way around everything, it runs through what is left.
    best.or_else(|| around(ends, ways, &[])).unwrap_or(ends.into())
}

fn around([from, to]: [Point; 2], [leaves, arrives]: [Way; 2], boxes: &[Rect]) -> Option<Vec<Point>> {
    // Both ends go straight for a bit, so that the tip of the arrow has room. In a narrow place there is less.
    [NEAR, NEAR / 2., 0.].into_iter().find_map(|room| {
        let off = |end: Point, way: Way| [end[0] + WAYS[way][0] * room, end[1] + WAYS[way][1] * room];
        let (start, stop) = (off(from, leaves), off(to, arrives));
        let is_free = |a, b| boxes.iter().all(|rect| !line(a, b).overlaps_strictly(rect.wider(1.)));
        if room > 0. && !(is_free(from, start) && is_free(stop, to)) {
            return None;
        }
        let between = find([start, stop], [leaves, arrives], boxes)?;
        Some(straightened([from].into_iter().chain(between).chain([to]).collect()))
    })
}

fn line(a: Point, b: Point) -> Rect {
    Rect::new(a, [0., 0.]).with(Rect::new(b, [0., 0.]))
}

fn find([from, to]: [Point; 2], [leaves, arrives]: [Way; 2], boxes: &[Rect]) -> Option<Vec<Point>> {
    // It turns in the middle if it can, so that comes first.
    let middle = [f64::midpoint(from[0], to[0]), f64::midpoint(from[1], to[1])];
    let lines = [0, 1].map(|axis| {
        let away = |end: Point, way: Way| {
            let room =
                if WAYS[way][axis] == 0. { AWAY } else { AWAY.min((to[axis] - from[axis]).abs() / 2.).max(NEAR) };
            end[axis] + WAYS[way][axis] * room
        };
        let around = boxes.iter().flat_map(|rect| {
            let [low, high] = if axis == 0 { [rect.x, rect.right] } else { [rect.y, rect.bottom] };
            [low - NEAR, high + NEAR]
        });
        let all = [middle[axis], from[axis], to[axis], away(from, leaves), away(to, arrives)];
        let mut all: Vec<f64> = all.into_iter().chain(around).collect();
        all.sort_by(f64::total_cmp);
        all.dedup_by(|a, b| (*a - *b).abs() < 1.);
        // Those two have to be exactly there.
        for end in [from[axis], to[axis]] {
            if let Some(near) = all.iter_mut().min_by(|a, b| (**a - end).abs().total_cmp(&(**b - end).abs())) {
                *near = end;
            }
        }
        all
    });
    let at = |point: Point| [0, 1].map(|axis| lines[axis].iter().position(|line| *line == point[axis]));
    let ([Some(x), Some(y)], [Some(end_x), Some(end_y)]) = (at(from), at(to)) else { return None };
    let count = lines[0].len() * lines[1].len() * 4;
    let index = |[x, y]: [usize; 2], way: Way| (y * lines[0].len() + x) * 4 + way;
    let is_free = |a: Point, b: Point| {
        // Its own ends are right beside its boxes.
        !boxes.iter().any(|rect| line(a, b).overlaps_strictly(rect.wider(1.)))
    };

    let mut best = vec![u64::MAX; count];
    let mut came_from = vec![usize::MAX; count];
    let mut next = BinaryHeap::new();
    let start = index([x, y], leaves);
    best[start] = 0;
    next.push(Reverse((0, start)));
    let goal = index([end_x, end_y], (arrives + 2) % 4);
    while let Some(Reverse((cost, here))) = next.pop() {
        if here == goal {
            let mut points = Vec::new();
            let mut at = here;
            while at != usize::MAX {
                let cell = at / 4;
                points.push([lines[0][cell % lines[0].len()], lines[1][cell / lines[0].len()]]);
                at = came_from[at];
            }
            points.reverse();
            return Some(straightened(points));
        }
        if cost > best[here] {
            continue;
        }
        let (cell, way) = (here / 4, here % 4);
        // The last corner can be right there, unless that is back to where it came from.
        if cell == goal / 4 && way != arrives {
            let cost = cost + ((CORNER + 1.) * 100.) as u64;
            if cost < best[goal] {
                best[goal] = cost;
                came_from[goal] = here;
                next.push(Reverse((cost, goal)));
            }
        }
        let [x, y] = [cell % lines[0].len(), cell / lines[0].len()];
        for turned in [way, (way + 1) % 4, (way + 3) % 4] {
            let step = WAYS[turned].map(|step| step as isize);
            let (Some(to_x), Some(to_y)) = (x.checked_add_signed(step[0]), y.checked_add_signed(step[1])) else {
                continue;
            };
            if to_x >= lines[0].len() || to_y >= lines[1].len() {
                continue;
            }
            let (a, b) = ([lines[0][x], lines[1][y]], [lines[0][to_x], lines[1][to_y]]);
            if !is_free(a, b) {
                continue;
            }
            let far = (a[0] - b[0]).abs() + (a[1] - b[1]).abs();
            let axis = usize::from(WAYS[way][0] == 0.);
            let is_in_the_middle = a[axis] == middle[axis];
            let corner = if turned == way { 0. } else { CORNER + if is_in_the_middle { 0. } else { 1. } };
            let (there, cost) = (index([to_x, to_y], turned), cost + ((far + corner) * 100.) as u64);
            if cost < best[there] {
                best[there] = cost;
                came_from[there] = here;
                next.push(Reverse((cost, there)));
            }
        }
    }
    None
}

/// Puts an end of a way somewhere else, and takes the corner next to it along, so that the piece between them stays straight.
pub(crate) fn put_end(points: &mut [Point], at: usize, to: Point) {
    let next = if at == 0 { 1 } else { at - 1 };
    let axis = usize::from((points[at][1] - points[next][1]).abs() < (points[at][0] - points[next][0]).abs());
    points[at] = to;
    points[next][axis] = to[axis];
}

/// Without the points that lie on a straight line.
pub(crate) fn straightened(points: Vec<Point>) -> Vec<Point> {
    let mut all: Vec<Point> = Vec::new();
    for point in points {
        if all.last() == Some(&point) {
            continue;
        }
        if let [.., a, b] = all[..]
            && (a[0] == b[0] && b[0] == point[0] || a[1] == b[1] && b[1] == point[1])
        {
            all.pop();
        }
        all.push(point);
    }
    all
}

/// The corners of a way, each with where its round part starts and ends. Excalidraw makes them this round.
pub fn corners(points: &[Point]) -> impl Iterator<Item = [Point; 3]> {
    const ROUND: f64 = 16.;
    points.windows(3).map(|part| {
        let toward = |end: Point| {
            let far = (end[0] - part[1][0]).hypot(end[1] - part[1][1]);
            let round = ROUND.min(far / 2.) / far.max(f64::MIN_POSITIVE);
            [part[1][0] + (end[0] - part[1][0]) * round, part[1][1] + (end[1] - part[1][1]) * round]
        };
        [toward(part[0]), part[1], toward(part[2])]
    })
}
