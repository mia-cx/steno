//! Points, boxes and outlines. `y` goes down, and angles go clockwise, as in the file.

use std::f64::consts::TAU;

/// From the left and from the top.
pub type Point = [f64; 2];

/// Left, top, right and bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub right: f64,
    pub bottom: f64,
}

/// The edge of something. A closed one has an inside.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub points: Vec<Point>,
    pub is_closed: bool,
}

/// An ellipse counts as this many short lines.
const ROUND: usize = 64;

impl Rect {
    pub fn new([x, y]: Point, [width, height]: Point) -> Self {
        Self { x, y, right: x + width, bottom: y + height }
    }

    /// The smallest one around these points.
    pub fn around(points: impl IntoIterator<Item = Point>) -> Option<Self> {
        points.into_iter().map(|point| Self::new(point, [0., 0.])).reduce(Self::with)
    }

    pub fn size(self) -> Point {
        [self.right - self.x, self.bottom - self.y]
    }

    pub fn middle(self) -> Point {
        [f64::midpoint(self.x, self.right), f64::midpoint(self.y, self.bottom)]
    }

    pub fn wider(self, by: f64) -> Self {
        Self { x: self.x - by, y: self.y - by, right: self.right + by, bottom: self.bottom + by }
    }

    pub fn moved(self, [x, y]: Point) -> Self {
        Self { x: self.x + x, y: self.y + y, right: self.right + x, bottom: self.bottom + y }
    }

    pub fn with(self, other: Self) -> Self {
        Self {
            x: self.x.min(other.x),
            y: self.y.min(other.y),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn contains(self, other: Self) -> bool {
        self.with(other) == self
    }

    pub fn has(self, [x, y]: Point) -> bool {
        (self.x..=self.right).contains(&x) && (self.y..=self.bottom).contains(&y)
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.x < other.right && other.x < self.right && self.y < other.bottom && other.y < self.bottom
    }

    /// The point at these parts of its width and height.
    pub fn at(self, [across, down]: Point) -> Point {
        let [width, height] = self.size();
        [self.x + across * width, self.y + down * height]
    }

    pub fn corners(self) -> [Point; 4] {
        [[self.x, self.y], [self.right, self.y], [self.right, self.bottom], [self.x, self.bottom]]
    }

    /// The box itself, a diamond in it, or an ellipse in it.
    pub fn box_outline(self) -> Outline {
        Outline { points: self.corners().into(), is_closed: true }
    }

    pub fn diamond(self) -> Outline {
        let points = [[0.5, 0.], [1., 0.5], [0.5, 1.], [0., 0.5]].map(|part| self.at(part));
        Outline { points: points.into(), is_closed: true }
    }

    pub fn ellipse(self) -> Outline {
        let point = |step: usize| {
            let (down, across) = (step as f64 / ROUND as f64 * TAU).sin_cos();
            self.at([0.5 + across / 2., 0.5 + down / 2.])
        };
        Outline { points: (0..ROUND).map(point).collect(), is_closed: true }
    }
}

impl Outline {
    pub fn turned(mut self, angle: f64, around: Point) -> Self {
        if angle != 0. {
            self.points.iter_mut().for_each(|point| *point = turn(*point, angle, around));
        }
        self
    }

    /// Its straight pieces.
    pub fn lines(&self) -> impl Iterator<Item = [Point; 2]> {
        let last = self.points.last().filter(|_| self.is_closed && self.points.len() > 1);
        let back = last.map(|last| [*last, self.points[0]]);
        self.points.windows(2).map(|pair| [pair[0], pair[1]]).chain(back)
    }

    pub fn holds(&self, [x, y]: Point) -> bool {
        let crosses =
            |[a, b]: &[Point; 2]| (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0];
        self.is_closed && self.lines().filter(crosses).count() % 2 == 1
    }

    pub fn distance_to(&self, point: Point) -> f64 {
        let to = |[a, b]: [Point; 2]| distance(point, nearest(point, [a, b]));
        let least = self.lines().map(to).fold(f64::INFINITY, f64::min);
        // Something of one point has no lines.
        self.points.first().map_or(least, |first| least.min(distance(point, *first)))
    }

    /// Where a straight line goes through it, as parts of the way.
    pub fn crossings(&self, line: [Point; 2]) -> impl Iterator<Item = f64> {
        self.lines().filter_map(move |other| crossing(line, other))
    }

    /// Whether some of its edge is in a box.
    pub fn touches(&self, rect: Rect) -> bool {
        self.points.iter().any(|point| rect.has(*point))
            || rect.box_outline().lines().any(|line| self.crossings(line).next().is_some())
    }
}

pub fn turn([x, y]: Point, angle: f64, [left, top]: Point) -> Point {
    let (sin, cos) = angle.sin_cos();
    let (x, y) = (x - left, y - top);
    [left + x * cos - y * sin, top + x * sin + y * cos]
}

pub fn distance([a, b]: Point, [x, y]: Point) -> f64 {
    (a - x).hypot(b - y)
}

/// The nearest point on a straight line.
fn nearest(point: Point, [a, b]: [Point; 2]) -> Point {
    let (across, down) = (b[0] - a[0], b[1] - a[1]);
    let length = across * across + down * down;
    let part = if length == 0. { 0. } else { ((point[0] - a[0]) * across + (point[1] - a[1]) * down) / length };
    along([a, b], part.clamp(0., 1.))
}

pub fn along([a, b]: [Point; 2], part: f64) -> Point {
    [a[0] + (b[0] - a[0]) * part, a[1] + (b[1] - a[1]) * part]
}

/// Where the first line meets the second, as a part of its way.
fn crossing([a, b]: [Point; 2], [c, d]: [Point; 2]) -> Option<f64> {
    let (first, second) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]]);
    let cross = first[0] * second[1] - first[1] * second[0];
    let from = [c[0] - a[0], c[1] - a[1]];
    let part = (from[0] * second[1] - from[1] * second[0]) / cross;
    let other = (from[0] * first[1] - from[1] * first[0]) / cross;
    (cross != 0. && (0. ..=1.).contains(&part) && (0. ..=1.).contains(&other)).then_some(part)
}

/// The curve that Excalidraw draws through these points, in short lines.
pub fn curved(points: &[Point]) -> Vec<Point> {
    const PIECES: usize = 12;
    if points.len() < 3 {
        return points.to_vec();
    }
    let curves = bends(points).flat_map(|[from, a, b, to]| {
        (1..=PIECES).map(move |step| {
            let part = step as f64 / PIECES as f64;
            let [first, middle, last] = [along([from, a], part), along([a, b], part), along([b, to], part)];
            along([along([first, middle], part), along([middle, last], part)], part)
        })
    });
    points.first().copied().into_iter().chain(curves).collect()
}

/// The same curve as pieces with two handles each. It is a Catmull-Rom curve, as in Rough.js.
pub fn bends(points: &[Point]) -> impl Iterator<Item = [Point; 4]> {
    let at = |index: usize| points[index.min(points.len() - 1)];
    (0..points.len().saturating_sub(1)).map(move |index| {
        let [before, from, to, after] = [at(index.saturating_sub(1)), at(index), at(index + 1), at(index + 2)];
        let handle = |from: Point, a: Point, b: Point| [from[0] + (b[0] - a[0]) / 6., from[1] + (b[1] - a[1]) / 6.];
        [from, handle(from, before, to), handle(to, after, from), to]
    })
}
