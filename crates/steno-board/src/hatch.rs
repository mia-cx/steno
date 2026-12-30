//! The lines of a hatched fill. Excalidraw decides how far apart they are and how steep, but here they are always straight.

use crate::shape::{Outline, Point, turn};

/// So steep they go up to the right.
const STEEP: f64 = 49. / 180. * std::f64::consts::PI;
/// A shape gets at most so many rows of lines. A file can have one of any size.
const MOST: f64 = 2_000.;

/// The pieces of line inside of a closed edge, so far apart. `angle` is how far the shape was turned, and its lines with it.
pub(crate) fn lines(edge: &Outline, angle: f64, gap: f64) -> Vec<[Point; 2]> {
    // As if the lines went straight across.
    let slope = STEEP - angle;
    let flat = Outline::new(edge.points.iter().map(|point| turn(*point, slope, [0., 0.])).collect(), true);
    let heights = || flat.points.iter().map(|point| point[1]);
    let (top, bottom) = (heights().fold(f64::INFINITY, f64::min), heights().fold(f64::NEG_INFINITY, f64::max));
    let gap = gap.max((bottom - top) / MOST);
    // Something flat has no inside.
    if !gap.is_normal() || bottom <= top {
        return Vec::new();
    }
    // The first row at this height or below it. Where two sides meet, only one of them counts.
    let row = |height: f64| ((height - top) / gap).ceil() as usize;
    let mut rows = vec![Vec::new(); row(bottom)];
    for [a, b] in flat.lines() {
        let [a, b] = if a[1] < b[1] { [a, b] } else { [b, a] };
        let first = row(a[1]);
        for (at, row) in rows[..row(b[1])].iter_mut().enumerate().skip(first) {
            let part = (top + at as f64 * gap - a[1]) / (b[1] - a[1]);
            row.push(a[0] + (b[0] - a[0]) * part);
        }
    }
    let lines = rows.iter_mut().enumerate().flat_map(|(at, row)| {
        row.sort_by(f64::total_cmp);
        let back = move |x: f64| turn([x, top + at as f64 * gap], -slope, [0., 0.]);
        row.as_chunks().0.iter().filter(|[from, to]| from < to).map(move |[from, to]| [back(*from), back(*to)])
    });
    lines.collect()
}
