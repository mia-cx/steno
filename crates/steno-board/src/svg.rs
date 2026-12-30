//! A picture of a board.

use std::fmt::Write;

use crate::{
    corners::corners,
    drawing::Drawing,
    shape::{Point, Rect, bends, round, turn},
    thing::{Kind, Thing},
};

/// Around the things in a picture.
const EDGE: f64 = 40.;

impl Drawing {
    /// These things as an SVG file, or all of them when there are none given.
    ///
    /// Never give this text to a model or an agent. It has the bytes of the images in it, and those would be millions of letters.
    /// Draw it first, and hand out that picture.
    pub fn picture(&self, ids: &[String]) -> String {
        let ids = self.together(ids);
        let has = |id: Option<&str>| ids.iter().any(|other| id == Some(other.as_str()));
        // An arrow is in it when both of its boxes are.
        let is_in = |thing: &Thing| ids.is_empty() || has(Some(thing.id())) || thing.ends().into_iter().all(has);
        let holder = |thing: &Thing| thing.holder().and_then(|holder| self.thing(holder));
        let things = self.things().filter(|thing| is_in(thing) || holder(thing).is_some_and(is_in));
        let things: Vec<_> = things.collect();
        let around = things.iter().map(|thing| thing.bounds()).reduce(Rect::with).unwrap_or_default().wider(EDGE);
        let [width, height] = around.size();
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:.1} {:.1} {width:.1} {height:.1}\" width=\"{width:.0}\" \
             height=\"{height:.0}\">\n<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{width:.1}\" height=\"{height:.1}\" fill=\"#fff\"/>\n",
            around.x, around.y, around.x, around.y
        );
        // Frames lie below what is in them here, so their names stay easy to read.
        let is_frame = |thing: &&&Thing| thing.kind() == Kind::Group;
        for thing in things.iter().filter(is_frame).chain(things.iter().filter(|thing| !is_frame(thing))) {
            self.draw_one(&mut svg, thing);
        }
        svg + "</svg>\n"
    }

    fn draw_one(&self, svg: &mut String, thing: &Thing) {
        let (rect, kind) = (thing.rect(), thing.kind());
        let ([width, height], middle) = (rect.size(), rect.middle());
        let mut plain =
            format!("stroke=\"{}\" fill=\"{}\"", escape(color(thing, "strokeColor")), escape(inside(thing)));
        let weight = thing.number_of("strokeWidth");
        _ = write!(plain, " stroke-width=\"{weight}\"");
        if clear(thing) < 1. {
            _ = write!(plain, " opacity=\"{}\"", clear(thing));
        }
        if thing.angle() != 0. {
            _ = write!(plain, " transform=\"rotate({} {} {})\"", thing.angle().to_degrees(), middle[0], middle[1]);
        }
        // The head of an arrow never has dashes.
        let look = match thing.text_of("strokeStyle") {
            "dashed" => format!("{plain} stroke-dasharray=\"8 {}\"", 8. + weight),
            "dotted" => format!("{plain} stroke-dasharray=\"1.5 {}\"", 6. + weight),
            _ => plain.clone(),
        };
        if let Some(lines) = thing.hatching() {
            let lines: String = lines.iter().map(|line| path(line)).collect();
            let color = escape(thing.text_of("backgroundColor"));
            let clear = clear(thing);
            _ = writeln!(
                svg,
                "<path d=\"{lines}\" stroke=\"{color}\" stroke-width=\"{}\" opacity=\"{clear}\"/>",
                weight / 2.
            );
        }
        let place = format!("x=\"{}\" y=\"{}\" width=\"{width}\" height=\"{height}\"", rect.x, rect.y);
        _ = match kind {
            Kind::Box => {
                writeln!(svg, "<rect {place} rx=\"{}\" {look}/>", thing.corner())
            }
            Kind::Ellipse => writeln!(
                svg,
                "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" {look}/>",
                middle[0],
                middle[1],
                width / 2.,
                height / 2.
            ),
            Kind::Diamond => writeln!(svg, "<path d=\"{} Z\" {look}/>", path(&rect.diamond().points)),
            Kind::Stroke => {
                let clear = clear(thing);
                if inside(thing) != "none" {
                    _ = writeln!(
                        svg,
                        "<path d=\"{}\" fill=\"{}\" opacity=\"{clear}\"/>",
                        path(&thing.outline().points),
                        escape(inside(thing))
                    );
                }
                let steps =
                    round(thing.ink()).map(|[a, to]| format!(" Q{:.1},{:.1} {:.1},{:.1}", a[0], a[1], to[0], to[1]));
                let steps: String = steps.collect();
                let start = path(thing.ink().get(..1).unwrap_or_default());
                let color = escape(color(thing, "strokeColor"));
                writeln!(svg, "<path d=\"{start}{steps} Z\" fill=\"{color}\" opacity=\"{clear}\"/>")
            }
            Kind::Arrow | Kind::Line => {
                let points = thing.points();
                let is_curved = thing.is_round() && points.len() > 2 && !thing.has_corners();
                let line = match (is_curved, thing.has_corners()) {
                    (true, _) => curve(points),
                    (_, true) => cornered(points),
                    _ => path(points),
                };
                let round = "stroke-linecap=\"round\" stroke-linejoin=\"round\"";
                _ = writeln!(svg, "<path d=\"{line}\" {look} {round}/>");
                self.draw_heads(svg, thing, points, &plain)
            }
            Kind::Text => self.draw_text_of(svg, thing, &plain),
            Kind::Group => {
                _ = writeln!(svg, "<rect {place} rx=\"8\" fill=\"none\" stroke=\"#bbb\" stroke-width=\"2\"/>");
                let name = escape(thing.words());
                let at = format!("x=\"{}\" y=\"{}\"", rect.x, rect.y - 6.);
                writeln!(
                    svg,
                    "<text {at} font-family=\"Helvetica, Arial, sans-serif\" font-size=\"14\" fill=\"#777\">{name}</text>"
                )
            }
            Kind::Picture if self.image_data(thing).is_some() => self.draw_image_of(svg, thing),
            Kind::Picture | Kind::Other => {
                writeln!(svg, "<rect {place} fill=\"#eee\" stroke=\"#999\" stroke-dasharray=\"4 4\"/>")
            }
        };
    }

    fn draw_image_of(&self, svg: &mut String, thing: &Thing) -> std::fmt::Result {
        let ([width, height], middle) = (thing.rect().size(), thing.rect().middle());
        let part = |field: &str, at: &str| thing.get(field).and_then(|value| value.get(at)?.as_f64());
        let flips = [0, 1].map(|at| thing.get("scale").and_then(|scale| scale.get(at)?.as_f64()).unwrap_or(1.));
        let turn = format!("translate({} {}) rotate({})", middle[0], middle[1], thing.angle().to_degrees());
        // Only a part of it can show.
        let crop = ["x", "y", "width", "height", "naturalWidth", "naturalHeight"].map(|field| part("crop", field));
        let [x, y, w, h, whole_width, whole_height] = match crop {
            [Some(x), Some(y), Some(w), Some(h), Some(whole_width), Some(whole_height)] => {
                [x, y, w, h, whole_width, whole_height]
            }
            _ => [0., 0., width, height, width, height],
        };
        let href = escape(self.image_data(thing).unwrap_or_default());
        writeln!(
            svg,
            "<g transform=\"{turn} scale({} {})\" opacity=\"{}\"><svg x=\"{}\" y=\"{}\" width=\"{width}\" height=\"{height}\" \
             viewBox=\"{x} {y} {w} {h}\" preserveAspectRatio=\"none\"><image width=\"{whole_width}\" height=\"{whole_height}\" \
             preserveAspectRatio=\"none\" href=\"{href}\"/></svg></g>",
            flips[0],
            flips[1],
            clear(thing),
            -width / 2.,
            -height / 2.,
        )
    }

    fn draw_heads(&self, svg: &mut String, thing: &Thing, points: &[Point], look: &str) -> std::fmt::Result {
        let outline = &thing.outline().points;
        let turned = turn([0., 0.], thing.angle(), [0., 0.]);
        debug_assert!(turned == [0., 0.]);
        let ends = [
            ("startArrowhead", points.first(), outline.get(1)),
            ("endArrowhead", points.last(), outline.iter().rev().nth(1)),
        ];
        for (field, tip, from) in ends {
            let (Some(tip), Some(from)) = (tip, from) else { continue };
            if thing.text_of(field).is_empty() {
                continue;
            }
            // As long and as wide as Excalidraw makes them, for which its last piece counts.
            let length = (tip[0] - from[0]).hypot(tip[1] - from[1]);
            let piece = if field == "startArrowhead" { points.first_chunk() } else { points.last_chunk() };
            let whole = piece.map_or(0., |[a, b]: &[Point; 2]| (a[0] - b[0]).hypot(a[1] - b[1]));
            let size = f64::min(25., whole / 2.);
            let back = [tip[0] - (tip[0] - from[0]) / length * size, tip[1] - (tip[1] - from[1]) / length * size];
            let sides = [-1., 1.].map(|side: f64| turn(back, side * 20_f64.to_radians(), *tip));
            writeln!(svg, "<path d=\"{}\" {look} stroke-linecap=\"round\"/>", path(&[sides[0], *tip, sides[1]]))?;
        }
        Ok(())
    }

    fn draw_text_of(&self, svg: &mut String, thing: &Thing, look: &str) -> std::fmt::Result {
        let (rect, size) = (thing.rect(), thing.number_of("fontSize"));
        let line = thing.line();
        let (x, anchor) = match thing.text_of("textAlign") {
            "center" => (rect.middle()[0], "middle"),
            "right" => (rect.right, "end"),
            _ => (rect.x, "start"),
        };
        let family = match thing.number_of("fontFamily") as u64 {
            1 | 5 => "Excalifont, Virgil, cursive",
            3 | 8 => "Cascadia, monospace",
            6 => "Nunito, sans-serif",
            _ => "Helvetica, Arial, sans-serif",
        };
        // A text on an arrow hides the line behind it.
        if thing.holder().and_then(|holder| self.thing(holder)).is_some_and(|holder| holder.kind() == Kind::Arrow) {
            let room = rect.wider(5.);
            let [width, height] = room.size();
            let place = format!("x=\"{}\" y=\"{}\" width=\"{width}\" height=\"{height}\"", room.x, room.y);
            writeln!(svg, "<rect {place} fill=\"#fff\"/>")?;
        }
        let rest = look.split_once("transform=").map_or(String::new(), |(_, turned)| format!(" transform={turned}"));
        for (at, text) in thing.text_of("text").split('\n').enumerate() {
            let y = rect.y + (at as f64 + 0.5) * size * line + size * 0.36;
            let fill = escape(color(thing, "strokeColor"));
            writeln!(
                svg,
                "<text x=\"{x}\" y=\"{y:.1}\" font-family=\"{family}\" font-size=\"{size}\" fill=\"{fill}\" \
                 text-anchor=\"{anchor}\"{rest}>{}</text>",
                escape(text)
            )?;
        }
        Ok(())
    }
}

fn color<'a>(thing: &'a Thing, field: &str) -> &'a str {
    Some(thing.text_of(field)).filter(|color| !color.is_empty()).unwrap_or("#1e1e1e")
}

fn clear(thing: &Thing) -> f64 {
    if thing.get("opacity").is_some() { thing.number_of("opacity") / 100. } else { 1. }
}

fn inside(thing: &Thing) -> &str {
    if thing.is_painted() && thing.hatching().is_none() { thing.text_of("backgroundColor") } else { "none" }
}

fn path(points: &[Point]) -> String {
    let steps = points.iter().enumerate();
    steps.map(|(at, [x, y])| format!("{}{x:.1},{y:.1}", if at == 0 { "M" } else { " L" })).collect()
}

fn cornered(points: &[Point]) -> String {
    let point = |[x, y]: Point| format!("{x:.1},{y:.1}");
    let turns = corners(points).map(|[from, at, to]| format!(" L{} Q{} {}", point(from), point(at), point(to)));
    let turns: String = turns.collect();
    let [start, end] = [points.first(), points.last()].map(|end| end.copied().map(point).unwrap_or_default());
    format!("M{start}{turns} L{end}")
}

fn curve(points: &[Point]) -> String {
    let start = points.first().map(|[x, y]| format!("M{x:.1},{y:.1}")).unwrap_or_default();
    let more = bends(points)
        .map(|[_, a, b, to]| format!(" C{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}", a[0], a[1], b[0], b[1], to[0], to[1]));
    start + &more.collect::<String>()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
