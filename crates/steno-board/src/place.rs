//! Free places for new boxes, for whoever has no opinion on them.

use crate::{
    drawing::{BELOW, Drawing, PAD, WIDTH},
    shape::{Point, Rect},
    thing::{Kind, Thing},
    words::words,
};

/// The least there is between two things that stand beside each other.
const GAP: f64 = 40.;
/// From one place to try to the next.
const STEP: Point = [(WIDTH + 60.) / 2., 70.];
/// How many places to try to each side, and further on.
const TRIES: i32 = 40;
/// A place further on is as good as one that is this many times as far to the side. So five fit side by side.
const FURTHER: f64 = 5.;

impl Drawing {
    /// The group with this name.
    pub(crate) fn groups(&self, name: &str) -> impl Iterator<Item = &Thing> {
        self.things().filter(move |thing| thing.kind() == Kind::Group && words(thing.words()) == words(name))
    }

    /// Adds a box at a free place, in the group with this name if there is one. It goes below the boxes that point to it, and
    /// above those that it points to. `group_id` is for a new group.
    pub(crate) fn place(&mut self, mut thing: Thing, group: &str, arrows: &[[String; 2]], group_id: String) {
        let (id, size) = (thing.id().to_owned(), thing.rect().size());
        let [sources, targets] = [1, 0].map(|this| -> Vec<Rect> {
            let mine = arrows.iter().filter(|ends| ends[this] == id);
            mine.filter_map(|ends| Some(self.thing(&ends[1 - this])?.bounds())).collect()
        });
        let middle = |rects: &[Rect]| rects.iter().map(|rect| rect.x).sum::<f64>() / rects.len() as f64;
        // Where the box would stand best, and the way to go when something is there.
        let near = if let Some(bottom) = sources.iter().map(|rect| rect.bottom).reduce(f64::max) {
            Some(([middle(&sources), bottom + BELOW], 1.))
        } else {
            let top = targets.iter().map(|rect| rect.y).reduce(f64::min);
            top.map(|top| ([middle(&targets), top - BELOW - size[1]], -1.))
        };

        let is_grouped = !words(group).is_empty();
        let inside = self.groups(group).filter(|_| is_grouped).find_map(|there| {
            let home = there.rect();
            let near = near.filter(|_| sources.iter().chain(&targets).any(|rect| home.contains(*rect)));
            let near = near.and_then(|best| self.free_place(best, size, true, Some(home), true));
            let corner = ([home.x + PAD, home.y + PAD], 1.);
            let place = near.or_else(|| self.free_place(corner, size, false, Some(home), true))?;
            Some((place, there.id().to_owned()))
        });
        let (place, home) = inside.map_or_else(
            || {
                let is_box = |thing: &&Thing| thing.kind() != Kind::Group && !thing.kind().has_points();
                let all = self.things().filter(is_box).map(Thing::bounds).reduce(Rect::with);
                let best = near.unwrap_or((all.map_or([0., 0.], |all| [all.x, all.y]), 1.));
                let place = self.free_place(best, size, near.is_some(), None, is_grouped);
                // Below everything is always free.
                let last = self.things().map(Thing::bounds).reduce(Rect::with);
                let last = last.map_or([0., 0.], |all| [all.x + PAD, all.bottom + BELOW]);
                (place.unwrap_or(Rect::new(last, size)), None)
            },
            |(place, home)| (place, Some(home)),
        );
        thing.set_rect(place);
        let around = place.wider(PAD);
        let home = home.or_else(|| {
            is_grouped.then(|| {
                let mut frame = Thing::new(&group_id, Kind::Group, around);
                frame.set("name", group);
                self.add(frame, None);
                group_id
            })
        });
        // The things in a frame lie below it, as Excalidraw wants it.
        let below = home.as_deref().and_then(|home| self.below(home)).map(str::to_owned);
        self.add(thing, below.as_deref().filter(|_| home.is_some()));
        if let Some(home) = home {
            self.change(&home, |home| home.set_rect(home.rect().with(around)));
            self.set_group(&id, Some(&home));
        }
    }

    /// The free place nearest to the best one. `goes_left` says whether that may be on both sides of it.
    fn free_place(
        &self,
        (best, way): (Point, f64),
        size: Point,
        goes_left: bool,
        home: Option<Rect>,
        is_grouped: bool,
    ) -> Option<Rect> {
        let sides = if goes_left { -TRIES } else { 0 }..=TRIES;
        let steps = (0..=TRIES).flat_map(|down| sides.clone().map(move |side| [f64::from(side), f64::from(down)]));
        let mut steps: Vec<_> = steps.collect();
        // To the right first when both sides are as good.
        let far = |[side, down]: &Point| side.abs() * STEP[0] + down * STEP[1] * FURTHER;
        steps.sort_by(|a, b| far(a).total_cmp(&far(b)).then(b[0].total_cmp(&a[0])));
        let place = |[side, down]: Point| Rect::new([best[0] + side * STEP[0], best[1] + way * down * STEP[1]], size);
        steps.into_iter().map(place).find(|place| {
            let around = if is_grouped { place.wider(PAD) } else { *place };
            self.is_free(*place, home.map_or(around, |home| home.with(around)), home)
        })
    }

    /// Whether nothing is in the way of a box at `place`, and of the space that it `claim`s with its group. `home` is that group
    /// as it is now. Arrows and lines are in nobody's way.
    fn is_free(&self, place: Rect, claim: Rect, home: Option<Rect>) -> bool {
        let counts = |thing: &&Thing| thing.holder().is_none() && !matches!(thing.kind(), Kind::Arrow | Kind::Line);
        self.things().filter(counts).map(Thing::bounds).all(|there| match home {
            Some(home) if there == home => true,
            Some(home) if home.contains(there) => !place.wider(GAP).overlaps(there),
            // A group around the group.
            Some(home) if there.contains(home) && there.contains(claim) => true,
            _ => !claim.wider(GAP).overlaps(there),
        })
    }
}
