//! The shape of a stroke that somebody drew by hand: thinner where the hand was fast, and smoother than the hand was.
//!
//! This is [perfect-freehand](https://github.com/steveruizok/perfect-freehand) 1.2.0 in Rust, with the numbers of Excalidraw,
//! so that a stroke looks the same there. perfect-freehand is MIT, Copyright (c) 2021 Stephen Ruiz Ltd. The notice is in
//! `LICENSE-perfect-freehand`.

use std::f64::consts::{FRAC_PI_2, PI};

use crate::shape::{Point, along, distance, turn};

/// How fast the pressure follows the hand, when nobody measured it.
const PRESSURE: f64 = 0.275;
const THINNING: f64 = 0.6;
const SMOOTHING: f64 = 0.5;
/// A bit more than half a circle, so that a round end closes.
const HALF: f64 = PI + 1e-4;
/// How much of the way to the hand a stroke stays behind, for whoever doesn't say.
pub(crate) const BEHIND: f64 = 0.5;

/// How to draw a stroke.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Nib {
    pub size: f64,
    pub behind: f64,
    /// Whether it gets thinner and thicker.
    pub varies: bool,
}

struct Spot {
    point: Point,
    pressure: f64,
    /// Back to the spot before it.
    back: Point,
    far: f64,
    /// From the start.
    length: f64,
}

/// The edge of a stroke through these points. Without pressures, they come from how fast the hand was.
pub(crate) fn edge(points: &[Point], pressures: &[f64], nib: Nib) -> Vec<Point> {
    let spots = spots(points, pressures, nib);
    let (Some(first), Some(last)) = (spots.first(), spots.last()) else { return Vec::new() };
    let is_measured = !pressures.is_empty();
    let size = nib.size;
    let radius = |pressure: f64| match nib.varies {
        true => size * ((0.5 - THINNING * (0.5 - pressure)) * FRAC_PI_2).sin(),
        false => size / 2.,
    };
    let eased = |before: f64, far: f64| {
        let fast = f64::min(1., far / size);
        f64::min(1., before + (f64::min(1., 1. - fast) - before) * (fast * PRESSURE))
    };
    let mut before = spots.iter().take(10).fold(first.pressure, |before, spot| {
        (before + if is_measured { spot.pressure } else { eased(before, spot.far) }) / 2.
    });
    let mut wide = radius(last.pressure);
    let least = (size * SMOOTHING).powi(2);
    let is_far = |a: Point, b: Point| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) > least;

    let (mut left, mut right) = (Vec::new(), Vec::new());
    let (mut last_left, mut last_right) = (first.point, first.point);
    let (mut back, mut is_turning, mut start_width) = (first.back, false, None);
    for (at, spot) in spots.iter().enumerate() {
        let next = spots.get(at + 1);
        // The last bit is only the hand that stops.
        if next.is_some() && last.length - spot.length < 3. {
            continue;
        }
        let pressure = if is_measured { spot.pressure } else { eased(before, spot.far) };
        wide = radius(pressure).max(0.01);
        start_width.get_or_insert(wide);
        let ahead = next.map_or(spot.back, |next| next.back);
        let same_way = next.map_or(1., |next| dot(spot.back, next.back));
        let turns_next = same_way < 0.;
        if turns_next || dot(spot.back, back) < 0. && !is_turning {
            // A sharp corner gets a round end on both sides.
            let side = times(across(back), wide);
            for part in thirteenths(0.) {
                last_left = turn(minus(spot.point, side), HALF * part, spot.point);
                left.push(last_left);
                last_right = turn(plus(spot.point, side), HALF * -part, spot.point);
                right.push(last_right);
            }
            is_turning |= turns_next;
            continue;
        }
        is_turning = false;
        if next.is_none() {
            let side = times(across(spot.back), wide);
            left.push(minus(spot.point, side));
            right.push(plus(spot.point, side));
            continue;
        }
        let side = times(across(along([ahead, spot.back], same_way)), wide);
        let (on_left, on_right) = (minus(spot.point, side), plus(spot.point, side));
        if at <= 1 || is_far(last_left, on_left) {
            left.push(on_left);
            last_left = on_left;
        }
        if at <= 1 || is_far(last_right, on_right) {
            right.push(on_right);
            last_right = on_right;
        }
        (before, back) = (pressure, spot.back);
    }

    if spots.len() == 1 {
        let away = unit(across([-1., -1.]));
        let start = plus(first.point, times(away, -start_width.unwrap_or(wide)));
        return thirteenths(1. / 13.).map(|part| turn(start, HALF * 2. * part, first.point)).collect();
    }
    let start = right.first().copied().unwrap_or(first.point);
    let start_cap: Vec<_> = thirteenths(1. / 13.).map(|part| turn(start, first_turn(part), first.point)).collect();
    let end = plus(last.point, times(across(times(last.back, -1.)), wide));
    let mut part = 1. / 29.;
    while part < 1. {
        left.push(turn(end, HALF * 3. * part, last.point));
        part += 1. / 29.;
    }
    left.extend(right.into_iter().rev());
    left.extend(start_cap);
    left
}

fn first_turn(part: f64) -> f64 {
    HALF * part
}

/// From this part to one, in steps of a thirteenth.
fn thirteenths(from: f64) -> impl Iterator<Item = f64> {
    std::iter::successors(Some(from), |part| Some(part + 1. / 13.)).take_while(|part| *part <= 1.)
}

/// The points of the hand, each a bit behind it.
fn spots(points: &[Point], pressures: &[f64], nib: Nib) -> Vec<Spot> {
    let follows = 0.15 + (1. - nib.behind) * 0.85;
    let pressure = |at: usize| pressures.get(at).copied().filter(|pressure| *pressure >= 0.);
    let mut all: Vec<(Point, Option<f64>)> =
        points.iter().enumerate().map(|(at, point)| (*point, pressure(at))).collect();
    if let [first, last] = all[..] {
        all = vec![first];
        all.extend((1..5).map(|step| (along([first.0, last.0], f64::from(step) / 4.), None)));
    }
    if let [only] = all[..] {
        all.push((plus(only.0, [1., 1.]), only.1));
    }
    let Some(first) = all.first() else { return Vec::new() };
    let mut spots =
        vec![Spot { point: first.0, pressure: first.1.unwrap_or(0.25), back: [1., 1.], far: 0., length: 0. }];
    let (mut has_begun, mut length, mut last) = (false, 0., first.0);
    for (at, (hand, pressure)) in all.iter().enumerate().skip(1) {
        let is_last = at == all.len() - 1;
        let point = if is_last { *hand } else { along([last, *hand], follows) };
        if point == last {
            continue;
        }
        let far = distance(point, last);
        length += far;
        // The hand trembles before it goes anywhere.
        if !is_last && !has_begun {
            if length < nib.size {
                continue;
            }
            has_begun = true;
        }
        spots.push(Spot { point, pressure: pressure.unwrap_or(0.5), back: unit(minus(last, point)), far, length });
        last = point;
    }
    let back = spots.get(1).map_or([0., 0.], |second| second.back);
    spots[0].back = back;
    spots
}

fn plus([a, b]: Point, [x, y]: Point) -> Point {
    [a + x, b + y]
}

fn minus([a, b]: Point, [x, y]: Point) -> Point {
    [a - x, b - y]
}

fn times([x, y]: Point, by: f64) -> Point {
    [x * by, y * by]
}

fn across([x, y]: Point) -> Point {
    [y, -x]
}

fn dot([a, b]: Point, [x, y]: Point) -> f64 {
    a * x + b * y
}

fn unit(point: Point) -> Point {
    let length = point[0].hypot(point[1]);
    [point[0] / length, point[1] / length]
}
