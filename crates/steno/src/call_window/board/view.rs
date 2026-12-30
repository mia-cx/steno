//! Which part of a board shows, and how large.
use steno_board::{Point, Rect};

/// Around everything when all of it shows.
const MARGIN: f64 = 48.;
const SCALES: [f64; 2] = [0.1, 8.];
/// Texts are still easy to read at this one.
const READABLE: f64 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// What is in the top left corner.
    pub corner: Point,
    pub scale: f64,
}

impl View {
    /// Shows everything, and nothing larger than it is.
    pub fn all(whole: Option<Rect>, room: Point) -> Self {
        let whole = whole.unwrap_or_default();
        let fits = |way: usize| (room[way] - 2. * MARGIN).max(1.) / whole.size()[way].max(1.);
        let scale = fits(0).min(fits(1)).min(1.);
        Self { corner: [0, 1].map(|way| whole.middle()[way] - room[way] / 2. / scale), scale }
    }

    /// Everything when that can be read, and otherwise as much as there is room for, from the top left corner.
    pub fn first(whole: Option<Rect>, room: Point) -> Self {
        let scale = Self::all(whole, room).scale.max(READABLE);
        let whole = whole.unwrap_or_default();
        let corner = [0, 1].map(|way| {
            let fits = whole.size()[way] * scale + 2. * MARGIN <= room[way];
            let middle = whole.middle()[way] - room[way] / 2. / scale;
            if fits { middle } else { [whole.x, whole.y][way] - MARGIN / scale }
        });
        Self { corner, scale }
    }

    pub fn to_screen(self, spot: Point) -> Point {
        [0, 1].map(|way| (spot[way] - self.corner[way]) * self.scale)
    }

    pub fn to_board(self, spot: Point) -> Point {
        [0, 1].map(|way| spot[way] / self.scale + self.corner[way])
    }

    /// The part of the board that shows.
    pub fn shows(self, room: Point) -> Rect {
        Rect::new(self.corner, room.map(|side| side / self.scale))
    }

    pub fn moved(self, by: Point) -> Self {
        Self { corner: [0, 1].map(|way| self.corner[way] - by[way] / self.scale), ..self }
    }

    /// Zooms this many times, and what is at `spot` on the screen stays there.
    pub fn zoomed(self, times: f64, spot: Point) -> Self {
        // All of a huge board can be smaller than that already.
        let least = self.scale.min(SCALES[0]);
        let (there, scale) = (self.to_board(spot), (self.scale * times).clamp(least, SCALES[1]));
        Self { corner: [0, 1].map(|way| there[way] - spot[way] / scale), scale }
    }

    /// Moves just so far that all of this is in sight.
    pub fn showing(self, rect: Rect, room: Point) -> Self {
        let mut corner = self.corner;
        let sides = [[rect.x, rect.right], [rect.y, rect.bottom]];
        for (way, [start, end]) in sides.into_iter().enumerate() {
            let margin = MARGIN / self.scale;
            corner[way] = corner[way].max(end + margin - room[way] / self.scale).min(start - margin);
        }
        Self { corner, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_of_the_board_shows_at_once_and_zooming_keeps_the_place() {
        let whole = Rect::new([-500., 100.], [3_000., 900.]);
        let huge = Rect::new([-9_000., 0.], [60_000., 90_000.]);
        let cases = [([640., 300.], whole), ([300., 900.], whole), ([4_000., 4_000.], whole), ([300., 900.], huge)];
        for (room, whole) in cases {
            let view = View::all(Some(whole), room);
            assert!(view.zoomed(1.1, [0., 0.]).scale > view.scale, "it can go on from there");
            let (start, end) = (view.to_screen([whole.x, whole.y]), view.to_screen([whole.right, whole.bottom]));
            assert!((0..2).all(|way| start[way] >= 0. && end[way] <= room[way]), "{start:?} {end:?}");
            assert!(view.scale <= 1.);
            // At first it can be read, from the beginning.
            let view = View::first(Some(whole), room);
            let start = view.to_screen([whole.x, whole.y]);
            assert!(view.scale >= READABLE && start.iter().all(|at| *at >= MARGIN - 0.01), "{start:?}");
        }
        let view = View { corner: [10., 20.], scale: 0.5 };
        let there = view.to_board([100., 100.]);
        let now = view.zoomed(1.7, [100., 100.]).to_screen(there);
        assert!(now.iter().all(|at| (at - 100.).abs() < 0.01), "{now:?}");
        let shown = view.showing(Rect::new([900., 20.], [100., 100.]), [200., 200.]);
        assert!(shown.to_screen([900., 20.])[0] >= 0. && shown.to_screen([1_000., 120.])[0] <= 200.);
    }
}
