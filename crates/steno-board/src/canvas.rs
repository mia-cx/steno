//! A whiteboard from before, as a [JSON Canvas](https://jsoncanvas.org) file, becomes a board.

use serde_json::{Value, json};

use crate::{
    Error, Result,
    drawing::Drawing,
    shape::Rect,
    thing::{Kind, SIDES, Thing},
};

impl Drawing {
    /// Takes over boxes, groups and arrows with their ids, places and texts. The colors are those of the old numbers.
    pub fn from_canvas(file: &str) -> Result<Self> {
        let file: Value = serde_json::from_str(file).map_err(|_| Error::NotABoard)?;
        // One that only opens in part would be stored that way.
        let list = |what: &str| match file.get(what) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(all)) if all.iter().all(|thing| thing["id"].is_string()) => Ok(all.clone()),
            _ => Err(Error::NotABoard),
        };
        if !file.is_object() {
            return Err(Error::NotABoard);
        }
        let text = |thing: &Value, field: &str| thing[field].as_str().unwrap_or_default().to_owned();
        let mut drawing = Self::default();
        let (groups, boxes): (Vec<_>, Vec<_>) = list("nodes")?.into_iter().partition(|node| node["type"] == "group");
        // Frames come after what is in them, but every box looks for its group.
        for node in groups.iter().chain(&boxes) {
            let [x, y, width, height] =
                ["x", "y", "width", "height"].map(|field| node[field].as_f64().unwrap_or_default());
            let is_group = node["type"] == "group";
            let id = text(node, "id");
            drawing.draw(&id, if is_group { Kind::Group } else { Kind::Box }, Rect::new([x, y], [width, height]));
            let words = ["text", "label", "file", "url"].map(|field| text(node, field));
            drawing.write(&id, words.iter().find(|words| !words.is_empty()).map_or("", String::as_str));
            drawing.change(&id, |thing| paint(thing, &text(node, "color")));
        }
        for edge in list("edges")? {
            let [id, from, to] = ["id", "fromNode", "toNode"].map(|field| text(&edge, field));
            drawing.connect(&id, [&from, &to]);
            let sides = ["fromSide", "toSide"].map(|side| SIDES.iter().find(|(name, _)| edge[side] == **name));
            drawing.change(&id, |arrow| {
                paint(arrow, &text(&edge, "color"));
                if edge["toEnd"] == "none" {
                    arrow.set("endArrowhead", Value::Null);
                }
                for (field, side) in ["startBinding", "endBinding"].into_iter().zip(sides) {
                    if let Some((_, parts)) = side {
                        arrow.alter(field, |end| end["fixedPoint"] = json!(parts));
                    }
                }
            });
            drawing.write(&id, &text(&edge, "label"));
        }
        for group in &groups {
            drawing.raise(&text(group, "id"));
        }
        Ok(drawing)
    }

    /// Puts a thing on top.
    fn raise(&mut self, id: &str) {
        if let Some(thing) = self.shared_thing(id).cloned() {
            self.lift(id);
            self.add(thing, None);
        }
    }
}

fn paint(thing: &mut Thing, color: &str) {
    use crate::hand::Color::*;
    let named = match color {
        "1" => Red,
        "2" => Orange,
        "3" => Yellow,
        "4" => Green,
        "5" => Blue,
        "6" => Violet,
        _ if color.starts_with('#') => return thing.set("strokeColor", color),
        _ => return,
    };
    let [line, inside] = named.shades();
    thing.set("strokeColor", line);
    if thing.kind().is_shape() {
        thing.set("backgroundColor", inside);
    }
}
