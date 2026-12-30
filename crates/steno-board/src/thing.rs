//! One thing on the board, as it is in the file. What this code doesn't know stays in it.

use std::{
    borrow::Cow,
    f64::consts::{FRAC_PI_2, PI},
    sync::{Arc, OnceLock},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    hatch,
    ink::{self, Nib},
    shape::{Outline, Point, Rect, curved, distance, turn},
    words::{Font, LINE},
};

/// A box, a line, a text and so on, with every field that the file has for it.
#[derive(Debug, Default, Deserialize)]
#[serde(from = "Map<String, Value>")]
pub struct Thing {
    /// Shared with its copies, because most changes leave nearly all of it alone.
    fields: Arc<Map<String, Value>>,
    /// The few fields that are different from those by now.
    changed: Vec<(Cow<'static, str>, Value)>,
    /// Worked out when somebody asks for it, and kept until a field changes.
    drawn: Drawn,
}

/// With more changes than this, a thing gets fields of its own.
const FEW: usize = 12;

/// What it takes some time to read from the fields.
#[derive(Debug, Default)]
struct Drawn {
    kind: OnceLock<Kind>,
    points: OnceLock<Vec<Point>>,
    outline: OnceLock<Outline>,
    bounds: OnceLock<Rect>,
    ink: OnceLock<Outline>,
    hatching: OnceLock<Option<Vec<[Point; 2]>>>,
}

/// Whoever takes a copy wants to change something, so it starts without what was worked out.
impl Clone for Thing {
    fn clone(&self) -> Self {
        Self { fields: self.fields.clone(), changed: self.changed.clone(), drawn: Drawn::default() }
    }
}

impl PartialEq for Thing {
    fn eq(&self, other: &Self) -> bool {
        self.differing(other).next().is_none()
    }
}

impl From<Map<String, Value>> for Thing {
    fn from(fields: Map<String, Value>) -> Self {
        Self { fields: Arc::new(fields), ..Self::default() }
    }
}

impl Serialize for Thing {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_map(self.all())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Box,
    Ellipse,
    Diamond,
    Text,
    Arrow,
    Line,
    Stroke,
    Picture,
    /// The frame of a group.
    Group,
    /// Something that Steno doesn't know. It keeps its place and can be moved.
    Other,
}

/// A line of which the ends are this near is closed, as in Excalidraw.
const CLOSES: f64 = 8.;

/// The sides of a box where arrows start and end, as parts of its width and height. Excalidraw doesn't want an exact half.
pub(crate) const SIDES: [(&str, Point); 4] =
    [("top", [0.5001, 0.]), ("right", [1., 0.5001]), ("bottom", [0.5001, 1.]), ("left", [0., 0.5001])];

/// Whole numbers stay whole, and others get a few places, so a file is easy to read and to compare.
pub(crate) fn number(number: f64) -> Value {
    let number = (number * 10_000.).round() / 10_000.;
    if number.fract() == 0. && number.abs() < 1e15 { json!(number as i64) } else { json!(number) }
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Box => "rectangle",
            Self::Ellipse => "ellipse",
            Self::Diamond => "diamond",
            Self::Text => "text",
            Self::Arrow => "arrow",
            Self::Line => "line",
            Self::Stroke => "freedraw",
            Self::Picture => "image",
            Self::Group => "frame",
            Self::Other => "",
        }
    }

    /// Whether a text can be in it.
    pub fn is_shape(self) -> bool {
        matches!(self, Self::Box | Self::Ellipse | Self::Diamond)
    }

    /// Whether it is made of points.
    pub fn has_points(self) -> bool {
        matches!(self, Self::Arrow | Self::Line | Self::Stroke)
    }
}

impl Thing {
    /// Something new that looks as everything new does in Steno: straight lines and Helvetica, so that all programs draw it the
    /// same way.
    pub(crate) fn new(id: &str, kind: Kind, place: Rect) -> Self {
        // A number that is always the same for the same thing.
        let seed = id.bytes().fold(7_u32, |seed, byte| seed.wrapping_mul(31).wrapping_add(byte.into())) >> 1;
        let roundness = match kind {
            Kind::Box => json!({ "type": 3 }),
            Kind::Arrow | Kind::Line => json!({ "type": 2 }),
            _ => Value::Null,
        };
        let Value::Object(mut fields) = json!({
            "id": id, "type": kind.name(), "x": 0, "y": 0, "width": 0, "height": 0, "angle": 0,
            "strokeColor": if kind == Kind::Group { "#bbb" } else { "#1e1e1e" }, "backgroundColor": "transparent",
            "fillStyle": "solid", "strokeWidth": 2, "strokeStyle": "solid", "roughness": 0, "opacity": 100,
            "groupIds": [], "frameId": null, "roundness": roundness, "seed": seed, "version": 1, "versionNonce": seed,
            "isDeleted": false, "boundElements": [], "updated": 1, "link": null, "locked": false,
        }) else {
            unreachable!()
        };
        let more = match kind {
            Kind::Arrow | Kind::Line => json!({
                "points": [], "startBinding": null, "endBinding": null, "startArrowhead": null,
                "endArrowhead": if kind == Kind::Arrow { json!("arrow") } else { Value::Null },
            }),
            Kind::Stroke => json!({
                "points": [], "pressures": [], "simulatePressure": true,
                "strokeOptions": { "variability": "variable", "streamline": ink::BEHIND },
            }),
            Kind::Group => json!({ "name": null }),
            _ => json!({}),
        };
        fields.extend(more.as_object().cloned().unwrap_or_default());
        if kind == Kind::Arrow {
            fields.insert("elbowed".into(), false.into());
        }
        let mut thing = Self::from(fields);
        thing.set_rect(place);
        thing
    }

    pub fn id(&self) -> &str {
        self.text_of("id")
    }

    pub fn kind(&self) -> Kind {
        *self.drawn.kind.get_or_init(|| match self.text_of("type") {
            "rectangle" | "stickynote" => Kind::Box,
            "ellipse" => Kind::Ellipse,
            "diamond" => Kind::Diamond,
            "text" => Kind::Text,
            "arrow" => Kind::Arrow,
            "line" => Kind::Line,
            "freedraw" => Kind::Stroke,
            "image" => Kind::Picture,
            "frame" | "magicframe" => Kind::Group,
            _ => Kind::Other,
        })
    }

    /// A field of the file.
    pub fn get(&self, field: &str) -> Option<&Value> {
        let changed = self.changed.iter().find(|(other, _)| other == field);
        changed.map(|(_, value)| value).or_else(|| self.fields.get(field))
    }

    /// All fields, in the order of the file.
    pub(crate) fn all(&self) -> impl Iterator<Item = (&str, &Value)> {
        let new = self.changed.iter().map(|(field, value)| (field.as_ref(), value));
        let new = new.filter(|(field, _)| !self.fields.contains_key(*field));
        self.fields.iter().map(|(field, value)| (field.as_str(), self.get(field).unwrap_or(value))).chain(new)
    }

    /// The fields that are not the same in both. One can come twice.
    pub(crate) fn differing<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = &'a str> {
        let shared = (!Arc::ptr_eq(&self.fields, &other.fields)).then_some([self, other]);
        let fields = shared.into_iter().flatten().flat_map(|thing| thing.fields.keys().map(String::as_str));
        let changed = [self, other].into_iter().flat_map(|thing| thing.changed.iter().map(|(field, _)| field.as_ref()));
        fields.chain(changed).filter(|field| self.get(field) != other.get(field))
    }

    fn fields_mut(&mut self) -> &mut Map<String, Value> {
        self.drawn = Drawn::default();
        let fields = Arc::make_mut(&mut self.fields);
        fields.extend(self.changed.drain(..).map(|(field, value)| (field.into_owned(), value)));
        fields
    }

    pub(crate) fn set(&mut self, field: &'static str, value: impl Into<Value>) {
        self.put(field.into(), value.into());
    }

    /// The same for a field that only the file knows.
    pub(crate) fn put(&mut self, field: Cow<'static, str>, value: Value) {
        self.drawn = Drawn::default();
        if let Some((_, old)) = self.changed.iter_mut().find(|(other, _)| *other == field) {
            *old = value;
        } else if self.changed.len() < FEW && Arc::get_mut(&mut self.fields).is_none() {
            self.changed.push((field, value));
        } else {
            self.fields_mut().insert(field.into_owned(), value);
        }
    }

    /// Changes something inside of a field.
    pub(crate) fn alter(&mut self, field: &'static str, change: impl FnOnce(&mut Value)) {
        let mut value = self.get(field).cloned().unwrap_or_default();
        change(&mut value);
        self.set(field, value);
    }

    /// Leaves a field empty that the file has.
    pub(crate) fn clear(&mut self, field: &'static str) {
        if self.get(field).is_some_and(|value| !value.is_null()) {
            self.set(field, Value::Null);
        }
    }

    pub(crate) fn remove(&mut self, field: &str) {
        if self.get(field).is_some() {
            self.fields_mut().shift_remove(field);
        }
    }

    pub fn text_of(&self, field: &str) -> &str {
        self.get(field).and_then(Value::as_str).unwrap_or_default()
    }

    pub fn number_of(&self, field: &str) -> f64 {
        self.get(field).and_then(Value::as_f64).filter(|number| number.is_finite()).unwrap_or_default()
    }

    /// Whether it is on the board at all. Excalidraw keeps what somebody deleted for a while.
    pub fn is_there(&self) -> bool {
        !self.is("isDeleted")
    }

    pub fn is_locked(&self) -> bool {
        self.is("locked")
    }

    fn is(&self, field: &str) -> bool {
        self.get(field).and_then(Value::as_bool).unwrap_or_default()
    }

    /// What it was typed as. A text also has a field with its lines as they are drawn.
    pub(crate) fn words(&self) -> &str {
        match self.kind() {
            Kind::Group => self.text_of("name"),
            // All that anybody reads of an image is its name.
            Kind::Picture => {
                let data = self.get("customData").and_then(|data| data["steno"]["name"].as_str());
                data.unwrap_or_default()
            }
            _ if self.get("originalText").is_some() => self.text_of("originalText"),
            _ => self.text_of("text"),
        }
    }

    pub(crate) fn font(&self) -> Font {
        Font { family: self.number_of("fontFamily") as u64, size: self.number_of("fontSize") }
    }

    /// From one line of a text to the next, as a part of its size.
    pub(crate) fn line(&self) -> f64 {
        Some(self.number_of("lineHeight")).filter(|line| *line > 0.).unwrap_or(LINE)
    }

    /// The box or arrow that this is the text of.
    pub fn holder(&self) -> Option<&str> {
        self.get("containerId").and_then(Value::as_str)
    }

    /// The frame that it is in.
    pub fn group(&self) -> Option<&str> {
        self.get("frameId").and_then(Value::as_str)
    }

    /// The things at the ends of an arrow.
    pub fn ends(&self) -> [Option<&str>; 2] {
        ["startBinding", "endBinding"].map(|end| self.get(end)?.get("elementId")?.as_str())
    }

    pub(crate) fn text_field(&self, field: &str) -> Option<&str> {
        self.get(field).and_then(Value::as_str)
    }

    /// What it goes together with, from the smallest to the biggest.
    pub(crate) fn bundles(&self) -> impl Iterator<Item = &str> {
        self.get("groupIds").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str)
    }

    /// Whether it is an arrow that only goes straight across and down.
    pub fn has_corners(&self) -> bool {
        self.is("elbowed")
    }

    /// Everything that it can't be without.
    pub(crate) fn needs(&self) -> impl Iterator<Item = &str> {
        self.holder().into_iter().chain(self.ends().into_iter().flatten())
    }

    /// The ids of the arrows and the text that belong to it.
    pub(crate) fn bound(&self) -> impl Iterator<Item = &str> {
        let all = self.get("boundElements").and_then(Value::as_array).into_iter().flatten();
        all.filter_map(|bound| bound.get("id")?.as_str())
    }

    /// Where it is before it is turned.
    pub fn rect(&self) -> Rect {
        let [x, y, width, height] = ["x", "y", "width", "height"].map(|field| self.number_of(field));
        if self.kind().has_points() {
            let points = self.points().iter().copied();
            return Rect::around(points).unwrap_or(Rect::new([x, y], [0., 0.]));
        }
        Rect::new([x, y], [width, height])
    }

    /// Something with points gets their size, and goes along with its first one.
    pub(crate) fn set_rect(&mut self, rect: Rect) {
        let [width, height] = rect.size();
        for (field, value) in [("x", rect.x), ("y", rect.y), ("width", width), ("height", height)] {
            self.set(field, number(value));
        }
    }

    pub fn angle(&self) -> f64 {
        self.number_of("angle")
    }

    pub(crate) fn set_angle(&mut self, angle: f64) {
        let angle = angle.rem_euclid(2. * PI);
        self.set("angle", if angle == 0. { json!(0) } else { json!(angle) });
    }

    /// The points of a line, an arrow or a stroke, on the board and not yet turned.
    pub fn points(&self) -> &[Point] {
        self.drawn.points.get_or_init(|| {
            let (x, y) = (self.number_of("x"), self.number_of("y"));
            let points = self.get("points").and_then(Value::as_array).into_iter().flatten();
            points.filter_map(|point| Some([x + point.get(0)?.as_f64()?, y + point.get(1)?.as_f64()?])).collect()
        })
    }

    pub(crate) fn set_points(&mut self, points: &[Point]) {
        let Some((first, around)) = points.first().zip(Rect::around(points.iter().copied())) else { return };
        let [width, height] = around.size();
        self.set_rect(Rect::new(*first, [width, height]));
        let (x, y) = (self.number_of("x"), self.number_of("y"));
        let points = points.iter().map(|point| json!([number(point[0] - x), number(point[1] - y)]));
        self.set("points", points.collect::<Vec<_>>());
    }

    /// Whether it comes this near to a straight line. Its inside only counts where that `is_whole`, but ink always does.
    pub(crate) fn is_touched(&self, line: [Point; 2], near: f64, is_whole: impl Fn() -> bool) -> bool {
        let width = self.number_of("strokeWidth");
        let is_ink = self.kind() == Kind::Stroke;
        // The ink reaches at most this far from where the hand was, and only its own edge says where it is.
        let [most, near] = if is_ink { [near + width * 4.25 + 3., near] } else { [near + width / 2.; 2] };
        let way = Rect::new(line[0], [0., 0.]).with(Rect::new(line[1], [0., 0.]));
        way.wider(most + 0.5).overlaps(self.bounds())
            && (self.outline().holds(line[1]) && is_whole()
                || is_ink && self.edge().covers(line[1])
                || self.edge().is_near(line, near))
    }

    /// Has the angle in its points from now on, so that they are where they are seen.
    pub(crate) fn lay_flat(&mut self) {
        let (angle, middle) = (self.angle(), self.rect().middle());
        let points: Vec<_> = self.points().iter().map(|point| turn(*point, angle, middle)).collect();
        self.set_angle(0.);
        self.set_points(&points);
    }

    /// The lines that its inside is painted with, or `None` when it is painted plain or not at all.
    ///
    /// They have the color of the background and half the weight of the thing's own line, are never dashed, and lie under that
    /// line.
    pub fn hatching(&self) -> Option<&[[Point; 2]]> {
        let work_out = || {
            let is_crossed = match self.text_of("fillStyle") {
                "hachure" => false,
                "cross-hatch" => true,
                _ => return None,
            };
            if !self.is_painted() {
                return None;
            }
            let (rect, angle, gap) = (self.rect(), self.angle(), self.number_of("strokeWidth") * 4.);
            let is_rounded = self.kind() == Kind::Box && self.is_round();
            let rounded = is_rounded.then(|| rect.rounded(self.corner()).turned(angle, rect.middle()));
            let edge = rounded.as_ref().unwrap_or(self.outline());
            let mut lines = hatch::lines(edge, angle, gap);
            if is_crossed {
                lines.extend(hatch::lines(edge, angle - FRAC_PI_2, gap));
            }
            Some(lines)
        };
        self.drawn.hatching.get_or_init(work_out).as_deref()
    }

    /// Whether it has an inside with a color. A line only has an inside when it is closed.
    pub(crate) fn is_painted(&self) -> bool {
        let kind = self.kind();
        let has_inside = kind.is_shape() || matches!(kind, Kind::Line | Kind::Stroke) && self.outline().is_closed;
        has_inside && self.is_filled()
    }

    /// How wide the round corners of a box are.
    pub(crate) fn corner(&self) -> f64 {
        let [width, height] = self.rect().size();
        if self.is_round() { (width.min(height) / 4.).min(32.) } else { 0. }
    }

    /// Whether its corners are round.
    pub fn is_round(&self) -> bool {
        self.get("roundness").is_some_and(|roundness| !roundness.is_null())
    }

    /// Its edge as it is drawn.
    pub fn outline(&self) -> &Outline {
        self.drawn.outline.get_or_init(|| self.outline_with(0.))
    }

    /// The edge of the ink of a stroke, to be filled with its color. Its corners are meant to be round, see [`round`](crate::round).
    pub fn ink(&self) -> &[Point] {
        if self.kind() == Kind::Stroke { &self.edge().points } else { &[] }
    }

    /// The edge of what is painted, where a hand touches it. Of a stroke it is the ink, and that is not where the hand was.
    pub(crate) fn edge(&self) -> &Outline {
        if self.kind() != Kind::Stroke {
            return self.outline();
        }
        self.drawn.ink.get_or_init(|| {
            let numbers = |field: &str| self.get(field).and_then(Value::as_array).into_iter().flatten();
            let is_measured = self.get("simulatePressure") == Some(&Value::Bool(false));
            let pressures = numbers("pressures").filter(|_| is_measured).filter_map(Value::as_f64).collect::<Vec<_>>();
            let options = self.get("strokeOptions");
            let varies = options.is_none_or(|options| options["variability"] != "constant");
            // Excalidraw's own numbers.
            let size = self.number_of("strokeWidth") * if varies { 4.25 } else { 2.8 };
            let behind = options.and_then(|options| options["streamline"].as_f64()).unwrap_or(ink::BEHIND);
            let edge = ink::edge(self.points(), &pressures, Nib { size, behind, varies });
            Outline::new(edge, true).turned(self.angle(), self.rect().middle())
        })
    }

    /// The same with this much room around it.
    pub(crate) fn outline_with(&self, room: f64) -> Outline {
        let (kind, rect) = (self.kind(), self.rect());
        let outline = match kind {
            Kind::Ellipse => rect.wider(room).ellipse(),
            Kind::Diamond => rect.wider(room).diamond(),
            _ if kind.has_points() => {
                let points = self.points();
                let ends = points.first().zip(points.last()).filter(|_| kind != Kind::Arrow && points.len() > 2);
                let is_closed = ends.is_some_and(|(first, last)| distance(*first, *last) <= CLOSES);
                let is_curved = self.is_round() && !self.has_corners();
                Outline::new(if is_curved { curved(points) } else { points.to_vec() }, is_closed)
            }
            _ => rect.wider(room).box_outline(),
        };
        outline.turned(self.angle(), rect.middle())
    }

    /// The box around it as it is drawn.
    pub fn bounds(&self) -> Rect {
        *self.drawn.bounds.get_or_init(|| {
            let is_plain = self.angle() == 0. && !self.kind().has_points();
            if is_plain { self.rect() } else { Rect::around(self.outline().points.iter().copied()).unwrap_or_default() }
        })
    }

    /// Whether its inside is painted.
    pub fn is_filled(&self) -> bool {
        !matches!(self.text_of("backgroundColor"), "" | "transparent")
    }

    /// Moves it, with all of its points.
    pub(crate) fn shift(&mut self, by: Point) {
        for (field, by) in ["x", "y"].into_iter().zip(by) {
            self.set(field, number(self.number_of(field) + by));
        }
    }

    /// A point on it, from parts of its width and height. It turns along.
    pub(crate) fn spot(&self, parts: Point) -> Point {
        turn(self.rect().at(parts), self.angle(), self.rect().middle())
    }
}
