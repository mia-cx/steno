//! All things on a board, as in its file. The things at the bottom come first.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    Error, Result,
    corners::{self, WAYS},
    image::File,
    shape::{Outline, Point, Rect, along, distance, turn},
    thing::{Kind, SIDES, Thing, number},
    words::{Font, HELVETICA_ID, LINE, words},
};

/// How wide a new box is.
pub const WIDTH: f64 = 260.;
/// The least height of a new one.
pub const HEIGHT: f64 = 60.;
/// The font of new texts.
pub const FONT_SIZE: f64 = 16.;
/// Between a group and the boxes in it.
pub const PAD: f64 = 30.;
/// Between a box and the one below it, with room for the text of an arrow.
pub(crate) const BELOW: f64 = 80.;
/// Between a text and the box around it, as in Excalidraw.
const MARGIN: f64 = 5.;
/// How far an arrow stays away from the box that it points to, beside half of the line around that. As in Excalidraw.
const GAP: f64 = 5.;
/// How far an arrow goes around something in its way.
const AROUND: f64 = 40.;

/// A copy costs next to nothing, so the window can try something out on one.
#[derive(Clone, Debug, Default)]
pub struct Drawing {
    things: Vec<Arc<Thing>>,
    /// Where each one is in the list.
    places: Arc<HashMap<String, usize>>,
    /// The bytes of the images, by the ids that the file has for them. Nobody copies them.
    files: Arc<Vec<(String, File)>>,
    /// The rest of the file.
    rest: Arc<Map<String, Value>>,
}

impl PartialEq for Drawing {
    fn eq(&self, other: &Self) -> bool {
        self.things == other.things && self.files == other.files && self.rest() == other.rest()
    }
}

impl Serialize for Drawing {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(to)
    }
}

impl<'a> Deserialize<'a> for Drawing {
    fn deserialize<D: serde::Deserializer<'a>>(from: D) -> Result<Self, D::Error> {
        Self::from_value(Value::deserialize(from)?).map_err(serde::de::Error::custom)
    }
}

impl Drawing {
    /// Reads an `.excalidraw` file. An empty one is an empty board.
    pub fn open(file: &str) -> Result<Self> {
        if file.trim().is_empty() {
            return Ok(Self::default());
        }
        Self::from_value(serde_json::from_str(file).map_err(|_| Error::NotABoard)?)
    }

    /// The `.excalidraw` file.
    pub fn file(&self) -> String {
        serde_json::to_string_pretty(&self.to_value()).expect("it is always JSON")
    }

    pub(crate) fn from_value(file: Value) -> Result<Self> {
        let Value::Object(mut rest) = file else { return Err(Error::NotABoard) };
        let things = match rest.get_mut("elements").map(Value::take) {
            None => Vec::new(),
            Some(things) => serde_json::from_value::<Vec<Thing>>(things).map_err(|_| Error::NotABoard)?,
        };
        let files = match rest.get_mut("files").map(Value::take) {
            Some(Value::Object(files)) => files.into_iter().map(|(id, file)| (id, Arc::new(file))).collect(),
            _ => Vec::new(),
        };
        let things = things.into_iter().map(Arc::new).collect();
        let mut drawing = Self { things, files: Arc::new(files), rest: Arc::new(rest), ..Self::default() };
        drawing.find_places();
        // Every id is there once, or nobody knows which one is meant.
        if drawing.places.len() != drawing.things.len() || drawing.places.contains_key("") {
            return Err(Error::NotABoard);
        }
        Ok(drawing)
    }

    fn to_value(&self) -> Value {
        let mut file = self.rest();
        file.insert("elements".into(), {
            let copy =
                |thing: &Arc<Thing>| thing.all().map(|(field, value)| (field.to_owned(), value.clone())).collect();
            self.things.iter().map(|thing| Value::Object(copy(thing))).collect()
        });
        // Those of images that somebody deleted stay behind, as in Excalidraw.
        let used: HashSet<_> = self.things.iter().filter_map(|thing| thing.text_field("fileId")).collect();
        let files = self.files.iter().filter(|(id, _)| used.contains(id.as_str()));
        let files: Map<_, _> = files.map(|(id, file)| (id.clone(), Value::clone(file))).collect();
        if !files.is_empty() || file.contains_key("files") {
            file.insert("files".into(), files.into());
        }
        file.into()
    }

    /// The rest of the file. A new board doesn't have one yet.
    fn rest(&self) -> Map<String, Value> {
        if self.rest.is_empty() {
            let Value::Object(new) = json!({
                "type": "excalidraw", "version": 2, "source": "Steno", "elements": null,
                "appState": { "gridSize": null, "viewBackgroundColor": "#ffffff" }, "files": null,
            }) else {
                unreachable!()
            };
            return new;
        }
        Map::clone(&self.rest)
    }

    pub(crate) fn file_of(&self, id: &str) -> Option<&File> {
        self.files.iter().find(|(other, _)| other == id).map(|(_, file)| file)
    }

    pub(crate) fn add_file(&mut self, file: File) {
        let id = file["id"].as_str().unwrap_or_default().to_owned();
        if self.file_of(&id).is_none() {
            Arc::make_mut(&mut self.files).push((id, file));
        }
    }

    fn find_places(&mut self) {
        let places = self.things.iter().enumerate().map(|(at, thing)| (thing.id().to_owned(), at));
        self.places = Arc::new(places.collect());
    }

    /// Everything that is on the board, from the bottom to the top.
    pub fn things(&self) -> impl DoubleEndedIterator<Item = &Thing> {
        self.shared().map(Arc::as_ref)
    }

    pub(crate) fn shared(&self) -> impl DoubleEndedIterator<Item = &Arc<Thing>> {
        self.things.iter().filter(|thing| thing.is_there())
    }

    pub fn thing(&self, id: &str) -> Option<&Thing> {
        self.shared_thing(id).map(Arc::as_ref)
    }

    pub(crate) fn shared_thing(&self, id: &str) -> Option<&Arc<Thing>> {
        self.places.get(id).map(|at| &self.things[*at]).filter(|thing| thing.is_there())
    }

    /// Whether the file knows this id, also of something that was deleted.
    pub(crate) fn has_id(&self, id: &str) -> bool {
        self.places.contains_key(id)
    }

    /// Takes out all images, each by the id that the file has for it. Their places stay.
    pub fn take_files(&mut self) -> Vec<(String, File)> {
        Arc::unwrap_or_clone(std::mem::take(&mut self.files))
    }

    /// Puts them back in, such as for the file or the picture of the board.
    pub fn add_files(&mut self, files: impl IntoIterator<Item = File>) {
        files.into_iter().for_each(|file| self.add_file(file));
    }

    /// The ids of those that are only somewhere else, each once.
    pub fn missing_files(&self) -> BTreeSet<&str> {
        self.file_ids().filter(|id| self.file_of(id).is_none()).collect()
    }

    /// The ids of the images that are on the board, whether they are in here or somewhere else.
    pub fn file_ids(&self) -> impl Iterator<Item = &str> {
        self.things().filter_map(|thing| thing.text_field("fileId"))
    }

    pub fn is_empty(&self) -> bool {
        self.things().next().is_none()
    }

    /// How many things lie below this one.
    pub(crate) fn height_of(&self, id: &str) -> Option<usize> {
        self.places.get(id).copied()
    }

    /// The thing right below another one. It has no name for the one at the bottom.
    pub(crate) fn below(&self, id: &str) -> Option<&str> {
        let at = *self.places.get(id)?;
        Some(at.checked_sub(1).map_or("", |below| self.things[below].id()))
    }

    /// Adds a thing on top, or right above the one that is named. One with the same id goes.
    pub(crate) fn add(&mut self, thing: impl Into<Arc<Thing>>, above: Option<&str>) {
        let thing = thing.into();
        if let Some(at) = self.places.get(thing.id()) {
            self.things[*at] = thing;
            return;
        }
        let at = above.and_then(|id| if id.is_empty() { Some(0) } else { self.places.get(id).map(|at| at + 1) });
        if let Some(at) = at.filter(|at| *at < self.things.len()) {
            self.things.insert(at, thing);
            self.find_places();
        } else {
            Arc::make_mut(&mut self.places).insert(thing.id().to_owned(), self.things.len());
            self.things.push(thing);
        }
    }

    /// Puts things right above others, one after the other, or at the bottom where the other one has no name. This gives those
    /// that moved.
    pub(crate) fn stack(&mut self, moves: &[(String, String)]) -> Vec<String> {
        // Each with the one below and above it. The bottom is behind the last one, so they go round in a circle.
        let bottom = self.things.len();
        let mut below: Vec<_> = (0..=bottom).map(|at| at.checked_sub(1).unwrap_or(bottom)).collect();
        let mut above: Vec<_> = (0..=bottom).map(|at| if at == bottom { 0 } else { at + 1 }).collect();
        let mut moved = Vec::new();
        for (id, under) in moves {
            let under = if under.is_empty() { Some(bottom) } else { self.places.get(under).copied() };
            let Some((at, under)) = self.places.get(id).copied().zip(under) else { continue };
            if at == under || below[at] == under {
                continue;
            }
            (above[below[at]], below[above[at]]) = (above[at], below[at]);
            (below[at], above[at]) = (under, above[under]);
            (above[below[at]], below[above[at]]) = (at, at);
            moved.push(id.clone());
        }
        if !moved.is_empty() {
            let order = std::iter::successors(Some(above[bottom]), |at| Some(above[*at])).take(bottom);
            self.things = order.map(|at| self.things[at].clone()).collect();
            self.find_places();
        }
        moved
    }

    /// The same for what was on the board already. Excalidraw gives it a new index then.
    pub(crate) fn put_above(&mut self, moves: &[(String, String)]) {
        for id in self.stack(moves) {
            self.change(&id, |thing| thing.set("index", Value::Null));
        }
    }

    /// Takes a thing off the board. Whatever belongs to it stays, and waits for it to come back.
    pub(crate) fn lift(&mut self, id: &str) {
        self.things.retain(|thing| thing.id() != id);
        self.find_places();
    }

    pub(crate) fn change(&mut self, id: &str, change: impl FnOnce(&mut Thing)) {
        if let Some(at) = self.places.get(id) {
            change(Arc::make_mut(&mut self.things[*at]));
        }
    }

    /// Takes these away, with what can't be without them: texts, arrows and the texts of those. A group leaves its boxes.
    pub fn delete(&mut self, ids: &[String]) {
        let mut gone: Vec<String> = ids.iter().filter(|id| self.has_id(id)).cloned().collect();
        if gone.is_empty() {
            return;
        }
        let mut known: HashSet<String> = gone.iter().cloned().collect();
        let mut next = 0;
        while let Some(thing) = gone.get(next).and_then(|id| self.thing(id)) {
            let more = thing.bound().filter(|id| self.has_id(id) && known.insert((*id).to_owned()));
            let more: Vec<_> = more.map(str::to_owned).collect();
            gone.extend(more);
            next += 1;
        }
        self.things.retain(|thing| !known.contains(thing.id()));
        self.find_places();
        self.forget(&known);
    }

    /// Nothing knows these any more.
    fn forget(&mut self, gone: &HashSet<String>) {
        let is_gone = |id: &str| gone.contains(id);
        for thing in &mut self.things {
            if thing.bound().any(is_gone) {
                Arc::make_mut(thing).unbind(is_gone);
            }
            if thing.group().is_some_and(is_gone) {
                Arc::make_mut(thing).set("frameId", Value::Null);
            }
        }
    }

    /// Tells the box or boxes of a text or an arrow about it. Excalidraw wants both to know each other.
    pub(crate) fn bind(&mut self, id: &str) {
        let Some(thing) = self.thing(id) else { return };
        let kind = if thing.kind() == Kind::Text { "text" } else { "arrow" };
        for holder in thing.needs().map(str::to_owned).collect::<Vec<_>>() {
            if self.thing(&holder).is_some_and(|holder| holder.bound().all(|bound| bound != id)) {
                let entry = json!({ "id": id, "type": kind });
                self.change(&holder, |holder| {
                    holder.alter("boundElements", |bound| match bound {
                        Value::Array(bound) => bound.push(entry),
                        _ => *bound = vec![entry].into(),
                    });
                });
            }
        }
    }

    /// The text in a box or on an arrow.
    pub fn label(&self, id: &str) -> Option<&Thing> {
        let mut bound = self.thing(id)?.bound().filter_map(|bound| self.thing(bound));
        bound.find(|bound| bound.holder() == Some(id))
    }

    /// The text of something: in a box, on an arrow, the name of a group, or the text itself.
    pub fn words(&self, id: &str) -> &str {
        let thing = self.label(id).or_else(|| self.thing(id).filter(|thing| !thing.kind().has_points()));
        thing.map_or("", Thing::words)
    }

    /// The arrows at a box.
    pub fn arrows(&self, id: &str) -> impl Iterator<Item = &Thing> {
        let bound = self.thing(id).into_iter().flat_map(Thing::bound).filter_map(|bound| self.thing(bound));
        bound.filter(move |bound| bound.ends().contains(&Some(id)))
    }

    /// The arrow from one box to another.
    pub fn arrow(&self, [from, to]: [&str; 2]) -> Option<&Thing> {
        self.arrows(from).find(|arrow| arrow.ends() == [Some(from), Some(to)])
    }

    /// What is in a group.
    pub fn members(&self, group: &str) -> impl Iterator<Item = &Thing> {
        self.things().filter(move |thing| thing.group() == Some(group))
    }

    /// How high a box of this kind and width has to be for a text.
    pub fn height(kind: Kind, width: f64, text: &str) -> f64 {
        let [part, _] = room(kind);
        let font = Font { family: HELVETICA_ID, size: FONT_SIZE };
        let height = font.size_of(&font.wrap(text, width * part - 2. * MARGIN), LINE)[1];
        ((height + 2. * MARGIN) / part).ceil().max(HEIGHT)
    }

    /// Writes in a box, on an arrow or in a text, or gives a group another name. A box grows with its text, and its group grows
    /// with the box.
    pub fn write(&mut self, id: &str, text: &str) {
        let Some(thing) = self.thing(id) else { return };
        let (kind, rect) = (thing.kind(), thing.rect());
        match kind {
            Kind::Group => {
                let name = if text.is_empty() { Value::Null } else { text.into() };
                self.change(id, |group| group.set("name", name));
            }
            Kind::Picture => self.change(id, |picture| picture.set_name(text)),
            Kind::Text => {
                self.change(id, |thing| thing.set("originalText", text));
                self.lay_text(id);
            }
            _ if kind.is_shape() || kind == Kind::Arrow => {
                let label = self.label(id).map(|label| label.id().to_owned());
                match label {
                    Some(label) if text.is_empty() => {
                        self.things.retain(|thing| thing.id() != label);
                        self.find_places();
                        self.forget(&HashSet::from([label]));
                    }
                    Some(label) => self.change(&label, |label| label.set("originalText", text)),
                    None if text.is_empty() => {}
                    None => self.add_label(id, text),
                }
                if kind.is_shape() {
                    self.grow(id, self.needed(id).max(rect.size()[1]));
                }
                self.settle(id);
            }
            _ => {}
        }
    }

    /// How high a box has to be for what is in it.
    pub(crate) fn needed(&self, id: &str) -> f64 {
        let Some((thing, label)) = self.thing(id).zip(self.label(id)) else { return 0. };
        Self::needed_for(thing.kind(), thing.rect().size()[0], label)
    }

    pub(crate) fn needed_for(kind: Kind, width: f64, label: &Thing) -> f64 {
        let ([part, _], font) = (room(kind), label.font());
        let lines = font.wrap(label.words(), width * part - 2. * MARGIN);
        ((font.size_of(&lines, label.line())[1] + 2. * MARGIN) / part).ceil()
    }

    /// Makes a box this high, and its group as high as it needs to be then.
    pub(crate) fn grow(&mut self, id: &str, height: f64) {
        let Some(thing) = self.thing(id) else { return };
        let (old, group) = (thing.rect(), thing.group().map(str::to_owned));
        if old.size()[1] == height {
            return;
        }
        let new = Rect::new([old.x, old.y], [old.size()[0], height]);
        self.change(id, |thing| thing.set_rect(new));
        let group = group.and_then(|group| self.thing(&group));
        let Some((group, around)) = group.map(|group| (group.id().to_owned(), group.rect())) else { return };
        // One that was too tight already only has to hold the box.
        let room = PAD.min(around.bottom - old.bottom).max(0.);
        let around = Rect { bottom: around.bottom.max(new.bottom + room), ..around };
        self.change(&group, |group| group.set_rect(around));
    }

    fn add_label(&mut self, id: &str, text: &str) {
        let Some(holder) = self.thing(id) else { return };
        let mut label = new_text(&self.free_id(&format!("{id}-text")), text);
        label.set("containerId", id);
        label.set("textAlign", "center");
        label.set("verticalAlign", "middle");
        for field in ["frameId", "groupIds"] {
            label.set(field, holder.get(field).cloned().unwrap_or_default());
        }
        let label_id = label.id().to_owned();
        self.add(label, Some(id));
        self.bind(&label_id);
    }

    /// This id, or one like it that is free.
    pub(crate) fn free_id(&self, wanted: &str) -> String {
        let more = (2..).map(|number| format!("{wanted}-{number}"));
        let mut all = std::iter::once(wanted.to_owned()).chain(more);
        all.find(|id| !self.has_id(id)).expect("there is always another number")
    }

    /// Puts the text and the arrows of something where they belong, after it changed or moved.
    pub(crate) fn settle(&mut self, id: &str) {
        self.settle_each(&[id.to_owned()]);
    }

    pub(crate) fn settle_each(&mut self, ids: &[String]) {
        let mut arrows = Vec::new();
        let mut seen = HashSet::new();
        for id in ids {
            self.lay_label(id);
            let new = self.arrows(id).map(Thing::id).filter(|id| seen.insert((*id).to_owned()));
            arrows.extend(new.map(str::to_owned));
        }
        self.lead_each(&arrows);
    }

    /// Works out where a text or an arrow is, from what it belongs to.
    pub(crate) fn lay(&mut self, id: &str) {
        let Some(thing) = self.thing(id) else { return };
        match (thing.kind(), thing.holder().map(str::to_owned)) {
            (Kind::Arrow, _) => self.lead(id),
            (_, Some(holder)) => self.lay_label(&holder),
            (Kind::Text, None) => self.lay_text(id),
            _ => {}
        }
    }

    /// Breaks the lines of a text that stands by itself.
    fn lay_text(&mut self, id: &str) {
        self.change(id, |thing| {
            let (font, words) = (thing.font(), thing.words().to_owned());
            let [width, _] = thing.rect().size();
            let is_as_wide = thing.get("autoResize").and_then(Value::as_bool).unwrap_or(true);
            let lines = if is_as_wide { words } else { font.wrap(&words, width) };
            let [widest, height] = font.size_of(&lines, thing.line());
            let width = if is_as_wide { widest } else { width };
            thing.set_rect(Rect::new([thing.rect().x, thing.rect().y], [width, height]));
            thing.set("text", lines);
        });
    }

    fn lay_label(&mut self, holder: &str) {
        let Some((thing, label)) = self.thing(holder).zip(self.label(holder)) else { return };
        let (font, rect, kind) = (label.font(), thing.rect(), thing.kind());
        let (most, middle) = if kind == Kind::Arrow {
            (f64::max(rect.size()[0] * 0.7, font.size * 11.), halfway(thing.points()))
        } else {
            (rect.size()[0] * room(kind)[0] - 2. * MARGIN, rect.middle())
        };
        let lines = font.wrap(label.words(), most);
        let [width, height] = font.size_of(&lines, label.line());
        let inside = Rect::new(middle, [0., 0.]).with(rect);
        let mut place = [middle[0] - width / 2., middle[1] - height / 2.];
        if kind != Kind::Arrow {
            let [across, down] = rect.size().map(|size| size * (1. - room(kind)[0]) / 2. + MARGIN);
            match label.text_of("textAlign") {
                "left" => place[0] = inside.x + across,
                "right" => place[0] = inside.right - across - width,
                _ => {}
            }
            match label.text_of("verticalAlign") {
                "top" => place[1] = inside.y + down,
                "bottom" => place[1] = inside.bottom - down - height,
                _ => {}
            }
        }
        let (angle, id) = (thing.angle(), label.id().to_owned());
        self.change(&id, |label| {
            label.set_rect(Rect::new(place, [width, height]));
            label.set("text", lines);
            if kind != Kind::Arrow {
                label.set_angle(angle);
            }
        });
    }

    /// Adds an arrow between two things. It finds its own sides, and goes on doing that when one of them moves.
    pub fn connect(&mut self, id: &str, [from, to]: [&str; 2]) {
        if from == to || self.thing(from).is_none() || self.thing(to).is_none() {
            return;
        }
        let mut arrow = Thing::new(id, Kind::Arrow, Rect::default());
        for (field, end) in [("startBinding", from), ("endBinding", to)] {
            arrow.set(field, json!({ "elementId": end, "mode": "orbit", "fixedPoint": [0.5001, 0.5001] }));
        }
        arrow.set("customData", json!({ "steno": { "aims": true } }));
        self.add(arrow, None);
        self.bind(id);
        self.lead(id);
    }

    /// Whether an arrow finds its own sides. One of which somebody put the end somewhere doesn't.
    pub(crate) fn aims(arrow: &Thing) -> bool {
        arrow.get("customData").is_some_and(|data| data["steno"]["aims"] == true)
    }

    /// Leads an arrow to the things at its ends, and puts its text on it.
    pub(crate) fn lead(&mut self, id: &str) {
        self.lead_each(&[id]);
    }

    /// The same for many. What can be in their way is the same for all of them.
    pub(crate) fn lead_each(&mut self, ids: &[impl AsRef<str>]) {
        let is_in_the_way = |thing: &&Arc<Thing>| {
            let kind = thing.kind();
            !kind.has_points() && kind != Kind::Group && thing.holder().is_none()
        };
        let mut others: Option<Vec<(Rect, Arc<Thing>)>> = None;
        for id in ids.iter().map(AsRef::as_ref) {
            let Some(arrow) = self.shared_thing(id).cloned() else { continue };
            let find = || self.shared().filter(is_in_the_way).map(|thing| (thing.bounds(), thing.clone())).collect();
            if arrow.has_corners() {
                let others = others.get_or_insert_with(find);
                self.lead_with_corners(id, others);
                self.lay_label(id);
                continue;
            }
            let ends = arrow.ends().map(|end| end.and_then(|end| self.thing(end)));
            if let ([Some(from), Some(to)], true) = (ends, Self::aims(&arrow)) {
                let (sides, points) = self.way(&arrow, [from, to], others.get_or_insert_with(find));
                self.change(id, |arrow| {
                    for (field, side) in ["startBinding", "endBinding"].into_iter().zip(sides) {
                        arrow.alter(field, |end| end["fixedPoint"] = json!(side));
                    }
                    arrow.set_points(&points);
                });
            }
            self.meet(id);
            self.lay_label(id);
        }
    }

    /// The sides that face each other.
    fn sides(&self, from: &Thing, to: &Thing) -> [Point; 2] {
        let (a, b) = (from.bounds(), to.bounds());
        let sides = if b.y >= a.bottom {
            ["bottom", "top"]
        } else if b.bottom <= a.y {
            ["top", "bottom"]
        } else if b.x >= a.right {
            ["right", "left"]
        } else {
            ["left", "right"]
        };
        sides.map(side)
    }

    /// Those sides, and a point beside whatever is between them.
    fn way(&self, arrow: &Thing, [from, to]: [&Thing; 2], others: &[(Rect, Arc<Thing>)]) -> ([Point; 2], Vec<Point>) {
        let sides = self.sides(from, to);
        let line = [from.spot(sides[0]), to.spot(sides[1])];
        let is_hit = |(bounds, thing): &&(Rect, Arc<Thing>)| {
            bounds.can_be_on(line)
                && ![from.id(), to.id()].contains(&thing.id())
                && thing.outline().crossings(line).next().is_some()
        };
        let in_the_way: Vec<_> = others.iter().filter(is_hit).map(|(bounds, _)| *bounds).collect();
        // The one back goes another way.
        let is_there_and_back = self.arrow([to.id(), from.id()]).is_some_and(|back| back.id() < arrow.id());
        if in_the_way.is_empty() && !is_there_and_back {
            return (sides, line.into());
        }
        let all = in_the_way.into_iter().fold(from.bounds().with(to.bounds()), Rect::with);
        let is_down = [side("bottom"), side("top")].contains(&sides[0]);
        let sides = if is_down { [side("right"); 2] } else { [side("bottom"); 2] };
        let line = [from.spot(sides[0]), to.spot(sides[1])];
        let middle = along(line, 0.5);
        let beside = if is_down { [all.right + AROUND, middle[1]] } else { [middle[0], all.bottom + AROUND] };
        (sides, vec![line[0], beside, line[1]])
    }

    /// The same for an arrow with corners. A piece that somebody put somewhere stays there.
    fn lead_with_corners(&mut self, id: &str, others: &[(Rect, Arc<Thing>)]) {
        let Some(arrow) = self.thing(id) else { return };
        let old = arrow.points().to_vec();
        let (Some(first), Some(last)) = (old.first().copied(), old.last().copied()) else { return };
        let bound = arrow.ends().map(|end| end.and_then(|end| self.thing(end)));
        let mut parts = ["startBinding", "endBinding"].map(|end| {
            let part = |at: usize| arrow.get(end)?["fixedPoint"][at].as_f64();
            Some([part(0)?, part(1)?])
        });
        if let ([Some(from), Some(to)], true) = (bound, Self::aims(arrow)) {
            parts = self.sides(from, to).map(Some);
        }
        // Right before the nearest side of its box, and straight away from that.
        let end = |at: usize, loose: Point, other: Point| {
            let Some((thing, part)) = bound[at].zip(parts[at]) else {
                let far = [other[0] - loose[0], other[1] - loose[1]];
                let way = if far[0].abs() >= far[1].abs() {
                    usize::from(far[0] < 0.) * 2
                } else {
                    1 + usize::from(far[1] < 0.) * 2
                };
                return (loose, loose, way, None);
            };
            let (rect, spot) = (thing.rect(), thing.spot(part));
            let bounds = thing.bounds();
            let far = [bounds.right - spot[0], bounds.bottom - spot[1], spot[0] - bounds.x, spot[1] - bounds.y];
            let way = (0..4).min_by(|a, b| far[*a].total_cmp(&far[*b])).unwrap_or_default();
            let gap = GAP + thing.number_of("strokeWidth") / 2.;
            let step = far[way] + gap;
            let away = [spot[0] + WAYS[way][0] * step, spot[1] + WAYS[way][1] * step];
            let mut out = away;
            // The side of an ellipse or a diamond is further in, but in its middle.
            let back = [
                out[0] - WAYS[way][0] * (step + rect.size()[0].max(rect.size()[1])),
                out[1] - WAYS[way][1] * (step + rect.size()[0].max(rect.size()[1])),
            ];
            if let Some(hit) = thing.outline().crossings([out, back]).reduce(f64::min) {
                let on = along([out, back], hit);
                out = [on[0] + WAYS[way][0] * gap, on[1] + WAYS[way][1] * gap];
            }
            let own = turn(out, -thing.angle(), rect.middle());
            let part = [(own[0] - rect.x) / rect.size()[0].max(1.), (own[1] - rect.y) / rect.size()[1].max(1.)];
            (out, away, way, Some(part.map(|part| if (part - 0.5).abs() < 1e-4 { 0.5001 } else { part })))
        };
        // Where it starts, where that is outside of the box around its shape, and which way it goes to there.
        let (start, out, leaves, start_part) = end(0, first, last);
        let (stop, back, arrives, stop_part) = end(1, last, first);
        let is_put = arrow.get("fixedSegments").and_then(Value::as_array).is_some_and(|all| !all.is_empty());
        let points = if is_put && old.len() >= 4 {
            let mut points = old.clone();
            let last = points.len() - 1;
            corners::put_end(&mut points, 0, start);
            corners::put_end(&mut points, last, stop);
            points
        } else {
            let own = bound.into_iter().flatten().map(Thing::bounds);
            // Nobody gets around a box from the inside.
            let is_around = |rect: Rect| rect.wider(1.).has(out) || rect.wider(1.).has(back);
            let ends = arrow.ends();
            let others = others.iter().filter(|(bounds, thing)| {
                let kind = thing.kind();
                (kind.is_shape() || kind == Kind::Picture) && !is_around(*bounds) && !ends.contains(&Some(thing.id()))
            });
            let others = others.map(|(bounds, _)| *bounds).collect();
            let way = corners::way([out, back], [leaves, arrives], own.collect(), others);
            corners::straightened([start].into_iter().chain(way).chain([stop]).collect())
        };
        self.change(id, |arrow| {
            for (field, part) in ["startBinding", "endBinding"].into_iter().zip([start_part, stop_part]) {
                if let Some(part) = part {
                    arrow.alter(field, |end| end["fixedPoint"] = json!(part));
                }
            }
            if is_put {
                arrow.keep_pieces(&points);
            }
            arrow.set_points(&points);
        });
    }

    /// Lets both ends of an arrow stop right before the things that they belong to.
    fn meet(&mut self, id: &str) {
        let Some(arrow) = self.thing(id) else { return };
        let mut points = arrow.points().to_vec();
        if points.len() < 2 {
            return;
        }
        let ends = ["startBinding", "endBinding"].map(|end| {
            let binding = arrow.get(end)?;
            let thing = self.thing(binding.get("elementId")?.as_str()?)?;
            let part = |at: usize| binding["fixedPoint"][at].as_f64().unwrap_or(0.5);
            Some((thing, thing.spot([part(0), part(1)]), binding["mode"] == "inside"))
        });
        let last = points.len() - 1;
        for (end, at) in ends.iter().zip([0, last]) {
            if let Some((_, spot, _)) = end {
                points[at] = *spot;
            }
        }
        let aimed = points.clone();
        for (end, [at, next]) in ends.iter().zip([[0, 1], [last, last - 1]]) {
            let Some((thing, spot, is_inside)) = end else { continue };
            let gap = GAP + thing.number_of("strokeWidth") / 2.;
            let line = [*spot, aimed[next]];
            let last = |outline: &Outline| outline.crossings(line).reduce(f64::max);
            // The corners of a diamond are sharp, and a line around it would be far away there.
            let part = if thing.kind() == Kind::Diamond {
                Some(last(thing.outline()).unwrap_or_default() + gap / distance(line[0], line[1]).max(gap))
            } else {
                last(&thing.outline_with(gap))
            };
            if let Some(part) = part.filter(|_| !is_inside) {
                points[at] = along(line, part);
            }
        }
        // Two that nearly touch leave no room for an arrow outside of them.
        let is_turned_around = points.len() == 2 && {
            let [was, is] = [&aimed, &points].map(|points| [points[1][0] - points[0][0], points[1][1] - points[0][1]]);
            was[0] * is[0] + was[1] * is[1] <= 0. || distance(points[0], points[1]) < 2. * GAP
        };
        let points = if is_turned_around { aimed } else { points };
        self.change(id, |arrow| arrow.set_points(&points));
    }
}

fn side(name: &str) -> Point {
    SIDES.iter().find(|(side, _)| *side == name).expect("there are four").1
}

/// How much of a shape its text can use, across and down.
fn room(kind: Kind) -> [f64; 2] {
    match kind {
        Kind::Ellipse => [std::f64::consts::FRAC_1_SQRT_2; 2],
        Kind::Diamond => [0.5; 2],
        _ => [1.; 2],
    }
}

/// Where the text of an arrow is: on its middle point, or in the middle of its middle piece. As in Excalidraw.
fn halfway(points: &[Point]) -> Point {
    let middle = points.len() / 2;
    match points {
        [] => Point::default(),
        _ if points.len() % 2 == 1 => points[middle],
        _ => along([points[middle - 1], points[middle]], 0.5),
    }
}

pub(crate) fn new_text(id: &str, text: &str) -> Thing {
    let mut thing = Thing::new(id, Kind::Text, Rect::default());
    let Value::Object(fields) = json!({
        "text": text, "originalText": text, "fontSize": number(FONT_SIZE), "fontFamily": HELVETICA_ID, "textAlign": "left",
        "verticalAlign": "top", "containerId": null, "autoResize": true, "lineHeight": LINE,
    }) else {
        unreachable!()
    };
    fields.into_iter().for_each(|(field, value)| thing.put(field.into(), value));
    thing
}

impl Drawing {
    /// The first box with these words, for whoever only knows its text.
    pub fn find(&self, text: &str) -> Option<&Thing> {
        self.things().find(|thing| thing.holder().is_none() && words(self.words(thing.id())) == words(text))
    }
}
