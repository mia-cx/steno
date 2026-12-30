//! What the owner does with the mouse and the keyboard. How things are pressed, selected, moved, resized and turned comes from
//! Markup in Wadjet, the owner's own app.

use std::{
    collections::{HashMap, HashSet},
    f64::consts::{FRAC_PI_4, TAU},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    corners,
    drawing::{Drawing, new_text},
    ink::{self, Nib},
    shape::{Point, Rect, turn},
    thing::{Kind, Thing, number},
    words::Font,
};

/// Nothing gets smaller than this. Pulled further, it turns inside out.
const LEAST: f64 = 1.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    #[default]
    Black,
    Grey,
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Violet,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fill {
    #[default]
    None,
    Solid,
    Lines,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Line {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Weight {
    Thin,
    #[default]
    Medium,
    Bold,
}

impl Thing {
    /// Forgets some of the texts and arrows that belong to it.
    pub(crate) fn unbind(&mut self, is_gone: impl Fn(&str) -> bool) {
        self.alter("boundElements", |bound| {
            if let Value::Array(bound) = bound {
                bound.retain(|bound| !bound["id"].as_str().is_some_and(&is_gone));
            }
        });
    }

    /// From now on, this arrow keeps to where somebody put it.
    fn stop_aiming(&mut self) {
        if Drawing::aims(self) {
            self.alter("customData", |data| data["steno"]["aims"] = false.into());
        }
    }

    /// Puts one of its points somewhere else. Where it has corners, the one next to an end goes along.
    fn put_end(&self, points: &mut [Point], at: usize, to: Point) {
        if self.has_corners() && points.len() > 3 {
            corners::put_end(points, at, to);
        } else {
            points[at] = to;
        }
    }

    /// Says in Excalidraw's way where the pieces are that somebody moved.
    pub(crate) fn keep_pieces(&mut self, points: &[Point]) {
        let start = points.first().copied().unwrap_or_default();
        let own =
            |at: usize| points.get(at).map(|point| json!([number(point[0] - start[0]), number(point[1] - start[1])]));
        self.alter("fixedSegments", |pieces| {
            for piece in pieces.as_array_mut().into_iter().flatten() {
                let at = piece["index"].as_u64().unwrap_or_default() as usize;
                if let (Some(from), Some(to)) = (at.checked_sub(1).and_then(own), own(at)) {
                    (piece["start"], piece["end"]) = (from, to);
                }
            }
        });
    }
}

impl Weight {
    pub fn width(self) -> f64 {
        [1., 2., 4.][self as usize]
    }
}

/// How something looks. What is `None` stays as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub color: Option<Color>,
    pub fill: Option<Fill>,
    pub line: Option<Line>,
    pub weight: Option<Weight>,
}

impl Color {
    pub const ALL: [Self; 8] =
        [Self::Black, Self::Grey, Self::Red, Self::Orange, Self::Yellow, Self::Green, Self::Blue, Self::Violet];

    /// For lines and texts, and for what is inside. They are in Excalidraw's own palette.
    pub fn shades(self) -> [&'static str; 2] {
        match self {
            Self::Black => ["#1e1e1e", "#ffffff"],
            Self::Grey => ["#868e96", "#e9ecef"],
            Self::Red => ["#e03131", "#ffc9c9"],
            Self::Orange => ["#e8590c", "#ffd8a8"],
            Self::Yellow => ["#f08c00", "#ffec99"],
            Self::Green => ["#2f9e44", "#b2f2bb"],
            Self::Blue => ["#1971c2", "#a5d8ff"],
            Self::Violet => ["#6741d9", "#d0bfff"],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Black => "black",
            Self::Grey => "grey",
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Violet => "violet",
        }
    }

    /// The color of something, when it is one of these.
    pub fn of(thing: &Thing) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.shades()[0] == thing.text_of("strokeColor"))
    }
}

/// Something at the edge of what is selected that can be pulled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    /// A side or a corner: -1 is left or top, 1 is right or bottom, and 0 is neither.
    Size([i8; 2]),
    Turn,
    /// A point of a line or an arrow.
    Point(usize),
    /// The middle of the piece after this point. Pulling it bends the line there, and an arrow with corners gets that piece moved.
    Between(usize),
}

/// A stroke that somebody draws by hand right now. It keeps every point of the hand, as Excalidraw does, and what makes it smooth
/// is only in how it is drawn. So nothing about it waits, and it looks the same there.
#[derive(Clone, Debug)]
pub struct Pen {
    points: Vec<Point>,
    pressures: Vec<f64>,
    weight: Weight,
}

impl Pen {
    /// `pressure` is between 0 and 1, from a pen that measures it.
    pub fn new(weight: Weight, at: Point, pressure: Option<f64>) -> Self {
        let mut pen = Self { points: Vec::new(), pressures: Vec::new(), weight };
        pen.points.push(at);
        pen.pressures.extend(pressure);
        pen
    }

    pub fn pull(&mut self, to: Point, pressure: Option<f64>) {
        if self.points.last() != Some(&to) {
            self.points.push(to);
            // Either all points have one or none.
            if !self.pressures.is_empty() {
                self.pressures.push(pressure.or(self.pressures.last().copied()).unwrap_or(0.5));
            }
        }
    }

    /// The edge of its ink so far, as from [`Thing::ink`].
    pub fn ink(&self) -> Vec<Point> {
        let nib = Nib { size: self.weight.width() * 4.25, behind: ink::BEHIND, varies: true };
        ink::edge(&self.points, &self.pressures, nib)
    }

    /// Puts it on the board. A single point becomes a dot.
    pub fn lift(mut self, drawing: &mut Drawing, id: &str) {
        if let [[x, y]] = self.points[..] {
            self.pull([x + 1e-4, y + 1e-4], None);
        }
        let mut thing = Thing::new(id, Kind::Stroke, Rect::default());
        thing.set_points(&self.points);
        thing.set("strokeWidth", self.weight.width());
        if !self.pressures.is_empty() {
            thing.set("simulatePressure", false);
            thing.set("pressures", self.pressures.iter().map(|pressure| number(*pressure)).collect::<Vec<_>>());
        }
        drawing.add(thing, None);
        drawing.join(id);
    }
}

/// The keys that somebody holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    /// Shift: the same proportions, or a turn in eighths.
    pub keeps_shape: bool,
    /// Option: from the middle and not from the other side.
    pub from_middle: bool,
}

impl Drawing {
    /// Adds a shape or a frame. The group that it lies in takes it.
    pub fn draw(&mut self, id: &str, kind: Kind, place: Rect) {
        self.add(Thing::new(id, kind, place), None);
        self.join(id);
    }

    /// Adds a text that stands by itself.
    pub fn draw_text(&mut self, id: &str, text: &str, [x, y]: Point) {
        let mut thing = new_text(id, text);
        thing.set_rect(Rect::new([x, y], [0., 0.]));
        self.add(thing, None);
        self.write(id, text);
        self.join(id);
    }

    /// Adds a line or an arrow between two points. An end on a shape stays attached to that.
    pub fn draw_line(&mut self, id: &str, kind: Kind, points: [Point; 2]) {
        let mut thing = Thing::new(id, kind, Rect::default());
        thing.set_points(&points);
        self.add(thing, None);
        if kind == Kind::Arrow {
            points.into_iter().enumerate().for_each(|(end, to)| self.pull_end(id, end, to));
        }
    }

    pub fn look(&mut self, ids: &[String], look: Look) {
        for id in ids {
            let label = self.label(id).map(|label| label.id().to_owned());
            let is_arrow = self.thing(id).is_some_and(|thing| thing.kind() == Kind::Arrow);
            // The text on an arrow has its color. In a box it stays easy to read.
            for id in [Some(id), label.as_ref().filter(|_| is_arrow)].into_iter().flatten() {
                self.change(id, |thing| {
                    let color = look.color.or(Color::of(thing)).unwrap_or_default();
                    let is_filled = look.fill.map_or(thing.is_filled(), |fill| fill != Fill::None);
                    if look.color.is_some() {
                        thing.set("strokeColor", color.shades()[0]);
                    }
                    if look.fill.is_some() || look.color.is_some() && is_filled {
                        thing.set("backgroundColor", if is_filled { color.shades()[1] } else { "transparent" });
                    }
                    if let Some(fill) = look.fill.filter(|fill| *fill != Fill::None) {
                        thing.set("fillStyle", if fill == Fill::Lines { "hachure" } else { "solid" });
                    }
                    if let Some(line) = look.line {
                        let line = [(Line::Solid, "solid"), (Line::Dashed, "dashed"), (Line::Dotted, "dotted")]
                            .into_iter()
                            .find(|(other, _)| *other == line);
                        thing.set("strokeStyle", line.expect("all are there").1);
                    }
                    if let Some(weight) = look.weight {
                        thing.set("strokeWidth", number(weight.width()));
                    }
                });
            }
        }
    }

    /// These, with everything that goes along: what is in a group, and what was grouped with one of them.
    pub fn together(&self, ids: &[String]) -> Vec<String> {
        self.gathered([ids]).into_iter().map(|(id, _)| id.to_owned()).collect()
    }

    /// The same for several selections. Each thing comes once, with the place of the first one that it goes along with.
    fn gathered<'a>(&'a self, units: impl IntoIterator<Item = &'a [String]>) -> Vec<(&'a str, usize)> {
        let (mut chosen, mut bundles) = (HashMap::new(), HashMap::new());
        for (at, unit) in units.into_iter().enumerate() {
            for id in unit {
                chosen.entry(id.as_str()).or_insert(at);
                if let Some(bundle) = self.thing(id).and_then(|thing| thing.bundles().last()) {
                    bundles.entry(bundle).or_insert(at);
                }
            }
        }
        let goes_along = |thing: &'a Thing| {
            let by_frame = thing.group().and_then(|group| chosen.get(group));
            let by_bundle = thing.bundles().last().and_then(|bundle| bundles.get(bundle));
            let first = [chosen.get(thing.id()), by_frame, by_bundle].into_iter().flatten().min()?;
            Some((thing.id(), *first))
        };
        self.things().filter(|thing| thing.holder().is_none()).filter_map(goes_along).collect()
    }

    /// Moves things. Their arrows stay attached, and only an arrow that is moved by itself comes loose.
    pub fn shift(&mut self, ids: &[String], by: Point) {
        self.shift_each(&[(ids.to_vec(), by)]);
    }

    /// Moves several things at once, each by its own way and only once, whatever they come to lie in.
    pub(crate) fn shift_each(&mut self, moves: &[(Vec<String>, Point)]) {
        // It is still what it was before, whatever changes here.
        let start = self.clone();
        let gathered = start.gathered(moves.iter().map(|(ids, _)| ids.as_slice()));
        let all: Vec<&str> = gathered.iter().map(|(id, _)| *id).collect();
        let ways: HashMap<&str, Point> = gathered.into_iter().map(|(id, at)| (id, moves[at].1)).collect();
        let is_alone = all.len() == 1;
        let (mut led, mut whole) = (Vec::new(), Vec::new());
        let mut seen = HashSet::new();
        for id in &all {
            let Some(thing) = start.thing(id) else { continue };
            for thing in [thing].into_iter().chain(start.arrows(id)).filter(|thing| seen.insert(thing.id())) {
                let own = ways.get(thing.id()).copied();
                let ends = thing.ends();
                let mut bound = ends.into_iter().flatten().map(|end| ways.get(end).copied().unwrap_or_default());
                // An arrow goes along whole when both of its boxes go the same way. An end that is attached to nothing goes
                // with the arrow.
                let first = bound.next().filter(|_| !is_alone || own.is_none());
                let by = first.or(own).unwrap_or_default();
                let is_loose = ends.contains(&None);
                let is_whole = bound.all(|other| other == by) && own.is_none_or(|own| own == by || !is_loose);
                if is_whole || is_alone && own.is_some() {
                    whole.push((thing.id(), by));
                } else {
                    led.push((thing.id(), own.unwrap_or_default()));
                }
            }
        }
        for (id, by) in &whole {
            self.change(id, |thing| {
                thing.shift(*by);
                if is_alone && all.contains(id) {
                    let is_bound = thing.ends().map(|end| end.is_some());
                    for (field, _) in ["startBinding", "endBinding"].into_iter().zip(is_bound).filter(|(_, is)| *is) {
                        thing.set(field, Value::Null);
                    }
                }
            });
            if is_alone {
                self.let_go(id);
            }
            if let Some(label) = start.label(id) {
                self.change(label.id(), |label| label.shift(*by));
            }
        }
        for (id, by) in &led {
            self.change(id, |arrow| {
                arrow.lay_flat();
                let mut points = arrow.points().to_vec();
                let last = points.len().saturating_sub(1);
                for (at, end) in [0, last].into_iter().zip(arrow.ends()) {
                    let Some(point) = points.get(at).copied().filter(|_| end.is_none()) else { continue };
                    arrow.put_end(&mut points, at, [point[0] + by[0], point[1] + by[1]]);
                }
                arrow.set_points(&points);
            });
        }
        self.lead_each(&led.into_iter().map(|(id, _)| id).collect::<Vec<_>>());
        let is_apart = |id: &&str| {
            let group = start.thing(id).and_then(Thing::group);
            group.is_none_or(|group| ways.get(group) != ways.get(id))
        };
        self.join_each(&all.into_iter().filter(is_apart).collect::<Vec<_>>());
    }

    /// The box around what goes one way. An arrow to something else doesn't count, because its other end stays.
    pub(crate) fn moving_bounds(&self, ids: &[String]) -> Option<Rect> {
        let things = || ids.iter().filter_map(|id| self.thing(id));
        if things().all(|thing| thing.ends() == [None, None]) {
            return self.bounds(ids);
        }
        let all: HashSet<_> = self.gathered([ids]).into_iter().map(|(id, _)| id).collect();
        let is_rigid =
            |thing: &&Thing| all.len() == 1 || thing.ends().into_iter().flatten().all(|end| all.contains(end));
        things().filter(is_rigid).map(Thing::bounds).reduce(Rect::with)
    }

    /// Things forget an arrow that isn't attached to them any more.
    fn let_go(&mut self, id: &str) {
        let Some(arrow) = self.thing(id).filter(|thing| thing.kind() == Kind::Arrow) else { return };
        let has_let_go =
            |thing: &&Thing| thing.bound().any(|bound| bound == id) && !arrow.ends().contains(&Some(thing.id()));
        for holder in self.things().filter(has_let_go).map(|thing| thing.id().to_owned()).collect::<Vec<_>>() {
            self.change(&holder, |holder| holder.unbind(|other| other == id));
        }
    }

    /// The smallest group that something lies in takes it, and one that it left lets it go.
    pub(crate) fn join(&mut self, id: &str) {
        self.join_each(&[id]);
    }

    pub(crate) fn join_each(&mut self, ids: &[impl AsRef<str>]) {
        let frames = self.things().filter(|thing| thing.kind() == Kind::Group);
        let mut frames: Vec<_> = frames.map(|frame| (frame.id().to_owned(), frame.rect())).collect();
        let size = |rect: Rect| rect.size().iter().product::<f64>();
        frames.sort_by(|(_, a), (_, b)| size(*a).total_cmp(&size(*b)));
        for id in ids.iter().map(AsRef::as_ref) {
            let can_be_in_one = |thing: &&Thing| thing.kind() != Kind::Group && thing.needs().next().is_none();
            let Some(thing) = self.thing(id).filter(can_be_in_one) else { continue };
            let middle = thing.bounds().middle();
            let group = frames.iter().find(|(_, rect)| rect.has(middle)).map(|(id, _)| id.as_str());
            if thing.group() != group {
                self.set_group(id, group);
            }
        }
    }

    pub(crate) fn set_group(&mut self, id: &str, group: Option<&str>) {
        let label = self.label(id).map(|label| label.id().to_owned());
        for id in [Some(id.to_owned()), label].into_iter().flatten() {
            self.change(&id, |thing| thing.set("frameId", group.map_or(Value::Null, Value::from)));
        }
    }

    /// The box around these, as they are drawn.
    pub fn bounds(&self, ids: &[String]) -> Option<Rect> {
        ids.iter().filter_map(|id| Some(self.thing(id)?.bounds())).reduce(Rect::with)
    }

    /// Pulls at a grip of what is selected, from one point to another. Always from how it was before the pull, so a long one
    /// doesn't drift.
    pub fn pull(&mut self, ids: &[String], grip: Grip, [from, to]: [Point; 2], keys: Keys) {
        match (grip, ids) {
            (Grip::Turn, _) => {
                let Some(middle) = self.bounds(ids).map(Rect::middle) else { return };
                let angle = |[x, y]: Point| (y - middle[1]).atan2(x - middle[0]);
                let by = angle(to) - angle(from);
                self.turn(ids, if keys.keeps_shape { (by / FRAC_PI_4).round() * FRAC_PI_4 } else { by });
            }
            (Grip::Point(at), [id]) => self.pull_end(id, at, to),
            (Grip::Between(at), [id]) => self.bend(id, at, to),
            (Grip::Point(_) | Grip::Between(_), _) => {}
            (Grip::Size(sides), [id]) if self.thing(id).is_some_and(|thing| thing.kind() != Kind::Group) => {
                self.resize_one(id, sides, [from, to], keys);
            }
            (Grip::Size(sides), _) => {
                let all: Vec<_> = self.together(ids);
                let Some(bounds) = self.bounds(ids) else { return };
                let is_group = matches!(ids, [id] if self.thing(id).is_some_and(|thing| thing.kind() == Kind::Group));
                let (scale, anchor) = scale(bounds, sides, [from, to], keys);
                // The frame of a group is only a frame. What is in it keeps its size.
                let all = if is_group { ids.to_vec() } else { all };
                all.iter().for_each(|id| self.scale(id, scale, anchor));
                self.settle_each(&all);
            }
        }
    }

    /// Turns things around their middle, clockwise. The frame of a group stays upright.
    pub fn turn(&mut self, ids: &[String], angle: f64) {
        let Some(middle) = self.bounds(ids).map(Rect::middle).filter(|_| angle % TAU != 0.) else { return };
        let mut loose = Vec::new();
        for id in ids {
            let Some(thing) =
                self.thing(id).filter(|thing| thing.kind() != Kind::Group && thing.needs().next().is_none())
            else {
                continue;
            };
            let old = thing.rect().middle();
            let new = turn(old, angle, middle);
            let angle = thing.angle() + angle;
            self.change(id, |thing| {
                thing.shift([new[0] - old[0], new[1] - old[1]]);
                thing.set_angle(angle);
                // Its pieces go straight across and down again, between the same two ends.
                if thing.has_corners() {
                    thing.lay_flat();
                    thing.set("fixedSegments", Value::Null);
                }
            });
            loose.extend(Some(id).filter(|id| self.thing(id).is_some_and(Thing::has_corners)).cloned());
        }
        self.settle_each(ids);
        // Only now everything is where it has to go around.
        self.lead_each(&loose);
    }

    /// One thing gets another size along its own sides, also when it is turned. The other side stays where it is.
    /// These keys, and those that somebody never has to hold: a photo keeps its shape, and a text at its corners.
    pub(crate) fn keys_for(&self, ids: &[String], sides: [i8; 2], keys: Keys) -> Keys {
        let one = if let [id] = ids { self.thing(id) } else { None };
        let is_fixed =
            |thing: &Thing| thing.kind() == Kind::Picture || thing.kind() == Kind::Text && !sides.contains(&0);
        Keys { keeps_shape: keys.keeps_shape || one.is_some_and(is_fixed), ..keys }
    }

    fn resize_one(&mut self, id: &str, sides: [i8; 2], [from, to]: [Point; 2], keys: Keys) {
        let Some(thing) = self.thing(id).filter(|thing| thing.kind() != Kind::Arrow || thing.needs().next().is_none())
        else {
            return;
        };
        let (rect, angle) = (thing.rect(), thing.angle());
        let own = |point: Point| turn(point, -angle, rect.middle());
        let keys = self.keys_for(std::slice::from_ref(&id.to_owned()), sides, keys);
        let (by, anchor) = scale(rect, sides, [own(from), own(to)], keys);
        let was = turn(anchor, angle, rect.middle());
        // As if it was upright, because the pull is along its own sides.
        self.change(id, |thing| thing.set_angle(0.));
        self.scale(id, by, anchor);
        self.change(id, |thing| thing.set_angle(angle));
        let Some(thing) = self.thing(id) else { return };
        // It turns around another middle now.
        let is = turn(anchor, angle, thing.rect().middle());
        self.change(id, |thing| thing.shift([was[0] - is[0], was[1] - is[1]]));
        self.settle(id);
    }

    fn scale(&mut self, id: &str, [across, down]: Point, anchor: Point) {
        let Some(thing) = self.thing(id) else { return };
        let (kind, rect, angle) = (thing.kind(), thing.rect(), thing.angle());
        let to = |[x, y]: Point| [anchor[0] + (x - anchor[0]) * across, anchor[1] + (y - anchor[1]) * down];
        if kind.has_points() {
            let points: Vec<_> = thing.points().iter().copied().map(to).collect();
            return self.change(id, |thing| thing.set_points(&points));
        }
        // Something that is turned can't be skewed, so each of its sides grows by what the pull does along it.
        let (sin, cos) = angle.sin_cos();
        let along = [(across * cos).hypot(down * sin), (across * sin).hypot(down * cos)];
        let [width, height] = rect.size();
        let mut size = [(width * along[0]).max(LEAST), (height * along[1]).max(LEAST)];
        if kind == Kind::Text {
            let font = thing.font();
            // A side makes room for longer lines, and a corner makes the letters bigger.
            let is_side = along[0] == 1. || along[1] == 1.;
            let font = if is_side { font } else { Font { size: font.size * along[0].max(along[1]), ..font } };
            let is_wide = is_side || thing.get("autoResize") == Some(&json!(false));
            let words = thing.words().to_owned();
            let lines = if is_wide { font.wrap(&words, size[0].max(font.size)) } else { words };
            let least = font.size_of(&lines, thing.line());
            size = [if is_wide { size[0].max(font.size) } else { least[0] }, least[1]];
            self.change(id, |thing| {
                thing.set("fontSize", number(font.size));
                thing.set("text", lines);
                if is_wide {
                    thing.set("autoResize", false);
                }
            });
        }
        let middle = to(rect.middle());
        let place = Rect::new([middle[0] - size[0] / 2., middle[1] - size[1] / 2.], size);
        self.change(id, |thing| thing.set_rect(place));
        if kind == Kind::Picture && (across < 0. || down < 0.) {
            self.change(id, |thing| thing.flip([across < 0., down < 0.]));
        }
        if kind.is_shape() {
            // Its text has to stay in it. What it needs more goes down.
            let needed = self.label(id).map(|label| Self::needed_for(kind, size[0], label)).unwrap_or_default();
            if needed > size[1] {
                self.change(id, |thing| thing.set_rect(Rect { bottom: place.y + needed, ..place }));
            }
        }
    }

    /// Pulls a point of a line or an arrow. The end of an arrow attaches to the shape under it, or comes loose.
    pub fn pull_end(&mut self, id: &str, at: usize, to: Point) {
        let Some(thing) = self.thing(id).filter(|thing| thing.kind().has_points()) else { return };
        let mut points = thing.points().to_vec();
        let middle = thing.rect().middle();
        let (angle, last, is_arrow) = (thing.angle(), points.len().saturating_sub(1), thing.kind() == Kind::Arrow);
        if at > last {
            return;
        }
        // Of an arrow with corners, only the ends can go anywhere.
        if at != 0 && at != last && thing.has_corners() {
            return;
        }
        points.iter_mut().for_each(|point| *point = turn(*point, angle, middle));
        thing.put_end(&mut points, at, to);
        let field = [(0, "startBinding"), (last, "endBinding")].into_iter().find(|(end, _)| *end == at && is_arrow);
        let other = thing.ends()[usize::from(at == 0)].map(str::to_owned);
        let under = field.and_then(|_| self.shape_at(to)).filter(|under| Some(under.id()) != other.as_deref());
        let binding = under.map(|under| {
            let rect = under.rect();
            let own = turn(to, -under.angle(), rect.middle());
            let [width, height] = rect.size().map(|size| size.max(LEAST));
            let parts = [(own[0] - rect.x) / width, (own[1] - rect.y) / height];
            // Excalidraw doesn't want an exact half.
            let parts = parts.map(|part| if (part - 0.5).abs() < 1e-4 { 0.5001 } else { part });
            json!({ "elementId": under.id(), "mode": "orbit", "fixedPoint": parts })
        });
        self.change(id, |thing| {
            thing.set_angle(0.);
            thing.set_points(&points);
            if let Some((_, field)) = field {
                thing.set(field, binding.unwrap_or_default());
                // From now on it is where they put it.
                thing.stop_aiming();
            }
        });
        self.let_go(id);
        self.bind(id);
        self.lead(id);
    }

    /// Gives a line another point after this one, or moves that piece of an arrow with corners.
    fn bend(&mut self, id: &str, at: usize, to: Point) {
        let Some(thing) = self.thing(id).filter(|thing| matches!(thing.kind(), Kind::Arrow | Kind::Line)) else {
            return;
        };
        let (has_corners, middle, angle) = (thing.has_corners(), thing.rect().middle(), thing.angle());
        let mut points: Vec<_> = thing.points().iter().map(|point| turn(*point, angle, middle)).collect();
        if at + 1 >= points.len() || has_corners && (at == 0 || at + 2 >= points.len()) {
            return;
        }
        if has_corners {
            // Along the way that it goes, it doesn't matter.
            let axis =
                usize::from((points[at][1] - points[at + 1][1]).abs() < (points[at][0] - points[at + 1][0]).abs());
            (points[at][axis], points[at + 1][axis]) = (to[axis], to[axis]);
        } else {
            points.insert(at + 1, to);
        }
        self.change(id, |thing| {
            thing.set_angle(0.);
            thing.set_points(&points);
            thing.stop_aiming();
            if has_corners {
                thing.set("fixedSegments", json!([{ "index": at + 1 }]));
                thing.keep_pieces(&points);
            }
        });
        self.lead(id);
    }

    /// Lets arrows go only straight across and down, or straight to where they point again.
    pub fn corner(&mut self, ids: &[String], has_corners: bool) {
        let mut changed = Vec::new();
        for id in ids {
            let is_other = |thing: &&Thing| thing.kind() == Kind::Arrow && thing.has_corners() != has_corners;
            if self.thing(id).filter(is_other).is_none() {
                continue;
            }
            self.change(id, |arrow| {
                arrow.lay_flat();
                let ends = [arrow.points().first(), arrow.points().last()].map(|end| end.copied().unwrap_or_default());
                arrow.set("elbowed", has_corners);
                arrow.set_points(&ends);
                if has_corners {
                    arrow.set("roundness", Value::Null);
                    arrow.set("fixedSegments", Value::Null);
                    arrow.set("startIsSpecial", false);
                    arrow.set("endIsSpecial", false);
                } else {
                    arrow.set("roundness", json!({ "type": 2 }));
                    for field in ["fixedSegments", "startIsSpecial", "endIsSpecial"] {
                        arrow.remove(field);
                    }
                }
            });
            changed.push(id.clone());
        }
        self.lead_each(&changed);
    }

    /// The topmost thing that an arrow can attach to.
    pub fn shape_at(&self, point: Point) -> Option<&Thing> {
        let holds = |thing: &&Thing| {
            let kind = thing.kind();
            let takes_arrows = kind.is_shape() || matches!(kind, Kind::Text | Kind::Picture | Kind::Other);
            takes_arrows && thing.holder().is_none() && thing.outline().holds(point)
        };
        self.things().rev().find(holds)
    }
}

/// How much a pull at a side or a corner makes something wider and higher, and the point that stays where it is.
pub(crate) fn scale(rect: Rect, sides: [i8; 2], [from, to]: [Point; 2], keys: Keys) -> (Point, Point) {
    let parts = sides.map(f64::from);
    let grip = rect.at(parts.map(|part| 0.5 + part / 2.));
    let anchor = if keys.from_middle { rect.middle() } else { rect.at(parts.map(|part| 0.5 - part / 2.)) };
    let one = |axis: usize| {
        let length = grip[axis] - anchor[axis];
        if sides[axis] == 0 || length == 0. {
            return 1.;
        }
        let scale = (grip[axis] + to[axis] - from[axis] - anchor[axis]) / length;
        let least = LEAST / rect.size()[axis];
        if scale.abs() >= least { scale } else { least.copysign(scale) }
    };
    let mut by = [one(0), one(1)];
    if keys.keeps_shape {
        let most = match sides {
            [0, _] => by[1].abs(),
            [_, 0] => by[0].abs(),
            _ => by[0].abs().max(by[1].abs()),
        };
        by = by.map(|by| most.copysign(by));
    }
    (by, anchor)
}
