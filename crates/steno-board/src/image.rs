//! Images on the board. The file has their bytes beside the things, and one that is there twice is in it once.

use std::sync::Arc;

use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Value, json};

use crate::{
    Error, Result,
    drawing::Drawing,
    shape::{Point, Rect},
    thing::{Kind, Thing, number},
};

/// The most bytes that an image can have. Excalidraw takes no more either.
pub const MOST_BYTES: usize = 4 * 1024 * 1024;
/// A new one is at most this wide and high on the board.
const LARGEST: f64 = 480.;

impl Drawing {
    /// Puts an image on the board, with its middle at this point. `size` is how many pixels it has. It gets smaller when it is
    /// large, and never bigger. `name` is all that a model ever reads of it.
    pub fn draw_image(&mut self, id: &str, name: &str, bytes: &[u8], size: Point, middle: Point) -> Result<()> {
        let file = file(bytes)?;
        if !size.iter().all(|side| side.is_finite() && *side >= 1.) {
            return Err(Error::NotAnImage);
        }
        let smaller = f64::min(1., LARGEST / size[0].max(size[1]));
        let [width, height] = size.map(|side| side * smaller);
        let place = Rect::new([middle[0] - width / 2., middle[1] - height / 2.], [width, height]);
        let mut thing = Thing::new(id, Kind::Picture, place);
        thing.set("strokeColor", "transparent");
        for (field, value) in [
            ("fileId", file["id"].clone()),
            ("status", json!("saved")),
            ("scale", json!([1, 1])),
            ("crop", Value::Null),
        ] {
            thing.set(field, value);
        }
        thing.set_name(name);
        self.add_file(file);
        self.add(thing, None);
        self.join(id);
        Ok(())
    }

    /// The bytes of an image and what kind they are, such as `image/png`. `None` when the file doesn't have them.
    pub fn image(&self, id: &str) -> Option<(String, Vec<u8>)> {
        let (kind, data) = self.image_data(self.thing(id)?)?.strip_prefix("data:")?.split_once(";base64,")?;
        Some((kind.to_owned(), BASE64_STANDARD.decode(data).ok()?))
    }

    /// The same as the file has it. Only what is in the file itself, and never an address somewhere else.
    pub(crate) fn image_data(&self, thing: &Thing) -> Option<&str> {
        let data = self.file_of(thing.text_field("fileId")?)?.get("dataURL")?.as_str()?;
        Some(data).filter(|data| data.starts_with("data:image/"))
    }
}

impl Thing {
    /// The file has no field for the name of an image, so it is with what other programs leave alone.
    pub(crate) fn set_name(&mut self, name: &str) {
        let mut data = self.get("customData").cloned().filter(Value::is_object).unwrap_or(json!({}));
        if !data["steno"].is_object() {
            data["steno"] = json!({});
        }
        data["steno"]["name"] = name.into();
        self.set("customData", data);
    }

    /// Turns an image inside out, across or down.
    pub(crate) fn flip(&mut self, sides: [bool; 2]) {
        let old = [0, 1].map(|at| self.get("scale").and_then(|scale| scale.get(at)?.as_f64()).unwrap_or(1.));
        let new = [0, 1].map(|at| number(if sides[at] { -old[at] } else { old[at] }));
        self.set("scale", new.to_vec());
    }
}

/// An image as the file has it, when a board can have it.
pub(crate) fn file(bytes: &[u8]) -> Result<File> {
    if bytes.len() > MOST_BYTES {
        return Err(Error::TooBig);
    }
    let kind = kind_of(bytes).ok_or(Error::NotAnImage)?;
    let data = format!("data:{kind};base64,{}", BASE64_STANDARD.encode(bytes));
    let id = file_id(bytes);
    Ok(Arc::new(json!({ "id": id, "mimeType": kind, "dataURL": data, "created": 1, "lastRetrieved": 1 })))
}

/// What the first bytes say that it is. Every browser and Excalidraw know these.
fn kind_of(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// The same for the same bytes. It is FNV-1a with 128 bits.
fn file_id(bytes: &[u8]) -> String {
    let start = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    let hash =
        bytes.iter().fold(start, |hash, byte| (hash ^ u128::from(*byte)).wrapping_mul(0x0100_0000_0000_0000_0000_013b));
    format!("steno-{hash:032x}")
}

/// An image as the file has it, with its bytes. Whoever keeps it somewhere else stores it as JSON.
pub type File = Arc<Value>;
