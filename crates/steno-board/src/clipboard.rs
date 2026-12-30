//! Copy, cut and paste, in the text that Excalidraw has on the clipboard. So things go from one board to another, and to
//! Excalidraw and back.
//!
//! Anybody can have written what is on the clipboard. So it becomes a board of its own first, and only what makes sense there
//! goes on. It can't be bigger than a board can take, and it never brings an address that somebody would open.

use std::collections::{HashMap, HashSet};

use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Map, Value, json};

use crate::{
    Error, Result,
    drawing::Drawing,
    image::{self, File},
    shape::{Point, Rect},
    thing::{Kind, Thing},
};

/// The most letters that the clipboard can have, with a few large images in it.
const MOST: usize = 64 * 1024 * 1024;
/// The same without the images.
const MOST_OF_THINGS: usize = 8 * 1024 * 1024;
const MOST_THINGS: usize = 5_000;
/// The longest text that isn't a board.
const LONGEST: usize = 100_000;
/// Nothing is further away than this, or bigger.
const FAR: f64 = 1e6;
/// A longer line of a text breaks.
const WIDEST: f64 = 600.;

impl Drawing {
    /// What Excalidraw would put on the clipboard for these, with the images that belong to them. `None` when there is nothing.
    /// It fails when that is too much for [`Self::paste`].
    pub fn copy(&self, ids: &[String]) -> Result<Option<String>> {
        let taken = self.taken(ids);
        let known: HashSet<_> = taken.iter().map(|thing| thing.id()).collect();
        let things = taken.iter().map(|thing| {
            let mut thing = Thing::clone(thing);
            if thing.group().is_some_and(|group| !known.contains(group)) {
                thing.clear("frameId");
            }
            thing
        });
        let things: Vec<_> = things.collect();
        let file = |thing: &Thing| {
            let id = thing.text_field("fileId")?;
            Some((id.to_owned(), Value::clone(self.file_of(id)?)))
        };
        let files: Map<_, _> = things.iter().filter_map(file).collect();
        if things.is_empty() {
            return Ok(None);
        }
        let of_images = letters_of_images(&files);
        let text = json!({ "type": "excalidraw/clipboard", "elements": things, "files": files }).to_string();
        check_size(text.len(), of_images, things.len())?;
        Ok(Some(text))
    }

    /// The same, and takes away all that was copied. When [`Self::paste`] wouldn't bring all of that back, it fails and nothing
    /// changes.
    ///
    /// An arrow from there to a box that stays goes too, as it does when somebody deletes the box. It isn't on the clipboard, and
    /// undo brings it back.
    pub fn cut(&mut self, ids: &[String]) -> Result<Option<String>> {
        let Some(copied) = self.copy(ids)? else { return Ok(None) };
        let taken = self.taken(ids);
        // A board can have an image from a file that `paste` wouldn't take.
        for file in taken.iter().filter_map(|thing| thing.text_field("fileId")).filter(|id| self.file_of(id).is_some())
        {
            self.checked_file(file)?;
        }
        read(&copied)?.ok_or(Error::NotABoard)?.cleaned()?;
        self.delete(&taken.into_iter().map(|thing| thing.id().to_owned()).collect::<Vec<_>>());
        Ok(Some(copied))
    }

    /// Puts on the board what somebody copied here or in Excalidraw, with its middle at this point. Any other text becomes a
    /// text. `name` has to be new, and the new ids begin with it. This gives those that are selected then, and none for a blank
    /// text.
    ///
    /// An arrow lets go of what didn't come along. Where an image can't be on a board, an empty place shows that it is missing.
    /// When it fails, nothing changed.
    pub fn paste(&mut self, text: &str, at: Point, name: &str) -> Result<Vec<String>> {
        if text.len() > MOST {
            return Err(Error::TooBig);
        }
        let Some(from) = read(text)? else { return self.paste_text(text, at, name) };
        let (things, files) = from.cleaned()?;
        let bounds = things.iter().filter(|thing| thing.holder().is_none()).map(Thing::bounds).reduce(Rect::with);
        let Some(middle) = bounds.map(Rect::middle) else { return Ok(Vec::new()) };
        files.into_iter().for_each(|file| self.add_file(file));
        let new = self.add_copies(&things, [at[0] - middle[0], at[1] - middle[1]], name, None);
        // What is in a frame goes along with that.
        let is_chosen =
            |thing: &&Thing| thing.holder().is_none() && !thing.group().is_some_and(|group| new.contains_key(group));
        Ok(things.iter().filter(is_chosen).map(|thing| new[thing.id()].clone()).collect())
    }

    fn paste_text(&mut self, text: &str, at: Point, name: &str) -> Result<Vec<String>> {
        let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
        let text: String = text.chars().filter(|letter| *letter == '\n' || !letter.is_control()).collect();
        let text = text.trim_end().trim_start_matches('\n');
        if text.is_empty() {
            return Ok(Vec::new());
        }
        if text.len() > LONGEST {
            return Err(Error::TooBig);
        }
        let id = self.free_id(name);
        self.draw_text(&id, text, at);
        let size = |drawing: &Self| drawing.thing(&id).map(|thing| thing.rect().size()).unwrap_or_default();
        let [width, height] = size(self);
        if width > WIDEST {
            self.change(&id, |thing| {
                thing.set("autoResize", false);
                thing.set_rect(Rect::new(at, [WIDEST, height]));
            });
            self.lay(&id);
        }
        let [width, height] = size(self);
        self.shift(std::slice::from_ref(&id), [-width / 2., -height / 2.]);
        Ok(vec![id])
    }

    /// Everything on a board from the clipboard as it can be on another one, and its images.
    fn cleaned(&self) -> Result<(Vec<Thing>, Vec<File>)> {
        // Under the id that belongs to their bytes, so that nothing takes the place of another image.
        let used: HashSet<_> = self.things().filter_map(|thing| thing.text_field("fileId")).collect();
        let files: HashMap<_, _> = used.into_iter().map(|id| (id, self.checked_file(id))).collect();
        let mut has_text = HashSet::new();
        let mut things = Vec::new();
        for thing in self.things() {
            let mut thing = thing.clone();
            check_numbers(&thing)?;
            let kind = thing.kind();
            // A text is in a shape or on an arrow, and only one is.
            let holder = thing.holder().and_then(|holder| self.thing(holder)).filter(|holder| {
                kind == Kind::Text
                    && (holder.kind().is_shape() || holder.kind() == Kind::Arrow)
                    && has_text.insert(holder.id())
            });
            if holder.is_none() {
                thing.clear("containerId");
            }
            for (field, end) in ["startBinding", "endBinding"].into_iter().zip(thing.ends().map(|end| end.is_some())) {
                let takes_arrows = |end: &Thing| !end.kind().has_points() && end.holder().is_none();
                let spot = thing.get(field).and_then(|end| end.get("fixedPoint")).cloned();
                let is_spot = spot.is_none_or(|spot| spot.is_null() || is_point(&spot));
                let there = thing.get(field).and_then(|end| self.thing(end.get("elementId")?.as_str()?));
                if !(end && kind == Kind::Arrow && is_spot && there.is_some_and(takes_arrows)) {
                    thing.clear(field);
                }
            }
            let frame = thing.group().and_then(|group| self.thing(group));
            if kind == Kind::Group || frame.is_none_or(|frame| frame.kind() != Kind::Group) {
                thing.clear("frameId");
            }
            if let Some(file) = thing.text_field("fileId").and_then(|id| files.get(id)) {
                thing.set("fileId", file.as_ref().map_or(Value::Null, |file| file["id"].clone()));
            }
            let is_address = |link: &str| link.starts_with("https://") || link.starts_with("http://");
            if !thing.text_field("link").is_some_and(is_address) {
                thing.clear("link");
            }
            // Something that nobody can press would stay for ever.
            thing.set("locked", false);
            thing.set("version", 1);
            things.push(thing);
        }
        // An image alone that can't be here has nothing to show but why.
        let is_missing = |thing: &Thing| thing.kind() == Kind::Picture && thing.text_field("fileId").is_none();
        let failed = files.values().find_map(|file| file.as_ref().err());
        if let Some(error) = failed.filter(|_| things.iter().all(is_missing)) {
            return Err(*error);
        }
        Ok((things, files.into_values().flatten().collect()))
    }

    /// The bytes of an image, when a board can have them.
    fn checked_file(&self, id: &str) -> Result<File> {
        let data = self.file_of(id).and_then(|file| file.get("dataURL")?.as_str()).ok_or(Error::NotAnImage)?;
        let (_, data) = data.split_once(";base64,").ok_or(Error::NotAnImage)?;
        if data.len() / 4 * 3 > image::MOST_BYTES + 3 {
            return Err(Error::TooBig);
        }
        image::file(&BASE64_STANDARD.decode(data).map_err(|_| Error::NotAnImage)?)
    }
}

/// The board on the clipboard, or `None` for any other text.
fn read(text: &str) -> Result<Option<Drawing>> {
    // Most texts aren't one, and that is quick to see.
    if !text.trim_start().starts_with('{') || !text.contains("\"excalidraw") {
        return Ok(None);
    }
    let Ok(Value::Object(mut all)) = serde_json::from_str(text) else { return Ok(None) };
    let kind = all.get("type").and_then(Value::as_str);
    let is_board = kind.is_some_and(|kind| ["excalidraw", "excalidraw/clipboard"].contains(&kind));
    let Some(count) = all.get("elements").and_then(Value::as_array).map(Vec::len).filter(|_| is_board) else {
        return Ok(None);
    };
    let of_images = all.get("files").and_then(Value::as_object).map(letters_of_images).unwrap_or_default();
    check_size(text.len(), of_images, count)?;
    all.retain(|field, _| field == "elements" || field == "files");
    Drawing::from_value(all.into()).map(Some)
}

fn letters_of_images(files: &Map<String, Value>) -> usize {
    files.values().filter_map(|file| file.get("dataURL")?.as_str()).map(str::len).sum()
}

/// Whether so much can go over the clipboard: letters, how many of those are images, and things.
fn check_size(letters: usize, of_images: usize, things: usize) -> Result<()> {
    let is_too_much = letters > MOST || letters.saturating_sub(of_images) > MOST_OF_THINGS || things > MOST_THINGS;
    if is_too_much { Err(Error::TooBig) } else { Ok(()) }
}

fn is_number(value: &Value) -> bool {
    value.as_f64().is_some_and(|number| number.abs() <= FAR)
}

fn is_point(value: &Value) -> bool {
    value.as_array().is_some_and(|point| point.len() >= 2 && point.iter().take(2).all(is_number))
}

fn check_numbers(thing: &Thing) -> Result<()> {
    let is_right = |field: &str, is_right: fn(&Value) -> bool| {
        thing.get(field).is_none_or(|value| value.is_null() || is_right(value))
    };
    let is_size = |value: &Value| is_number(value) && value.as_f64() >= Some(0.);
    let has_points = !thing.kind().has_points() || {
        let points = thing.get("points").and_then(Value::as_array);
        let least = if thing.kind() == Kind::Stroke { 1 } else { 2 };
        points.is_some_and(|points| points.len() >= least && points.iter().all(is_point))
    };
    let sizes = ["width", "height", "strokeWidth", "opacity", "fontSize", "lineHeight"];
    let is_whole = has_points
        && ["x", "y", "angle"].into_iter().all(|field| is_right(field, is_number))
        && sizes.into_iter().all(|field| is_right(field, is_size));
    if is_whole { Ok(()) } else { Err(Error::NotABoard) }
}
