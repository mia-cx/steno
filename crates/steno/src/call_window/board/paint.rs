//! Draws a board in the window as the picture of `steno-board` does, in light and in dark.
use super::{
    images::{Images, Ready},
    letters,
    view::View,
};
use gpui_kit::{
    BorderStyle, Bounds, Corners, FillOptions, FillRule, Hsla, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, Rgba,
    StrokeOptions, TextRun, Window, fill, font, point, px, quad, size,
};
use steno_board::{Drawing, Kind, Point, Rect, Thing, bends, corners, round};

/// Where a letter is this small, a bar in its place looks the same.
const SMALLEST: f64 = 2.5;
/// How far a curve pulls to look like a quarter of a circle.
const BOW: f64 = 0.5523;
/// From one line of a text to the next in a file that doesn't say it.
const LINE: f64 = 1.15;

/// A piece of a path on the board.
#[derive(Clone, Copy)]
pub enum Piece {
    Move(Point),
    Line(Point),
    Bend(Point, Point),
    Curve(Point, Point, Point),
    Close,
}

use Piece::*;

/// How a line is drawn: how wide, and its dashes with what is between them.
#[derive(Clone, Copy)]
pub struct Stroke {
    pub width: f64,
    pub dashes: Option<[f64; 2]>,
}

pub struct Paint {
    pub view: View,
    pub origin: gpui_kit::Point<Pixels>,
    pub is_dark: bool,
    /// The color of the empty board.
    pub ground: Hsla,
}

impl Paint {
    fn at(&self, spot: Point) -> gpui_kit::Point<Pixels> {
        let [x, y] = self.view.to_screen(spot);
        self.origin + point(px(x as f32), px(y as f32))
    }

    fn length(&self, length: f64) -> Pixels {
        px((length * self.view.scale) as f32)
    }

    fn bounds(&self, rect: Rect) -> Bounds<Pixels> {
        Bounds::new(self.at([rect.x, rect.y]), size(self.length(rect.size()[0]), self.length(rect.size()[1])))
    }

    fn color(&self, text: &str) -> Option<Hsla> {
        color(text, self.is_dark, self.ground)
    }

    fn build(&self, mut path: PathBuilder, pieces: &[Piece], color: Hsla, window: &mut Window) {
        for piece in pieces {
            match *piece {
                Move(to) => path.move_to(self.at(to)),
                Line(to) => path.line_to(self.at(to)),
                Bend(by, to) => path.curve_to(self.at(to), self.at(by)),
                Curve(a, b, to) => path.cubic_bezier_to(self.at(to), self.at(a), self.at(b)),
                Close => path.close(),
            }
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }

    pub fn fill(&self, pieces: &[Piece], color: Hsla, window: &mut Window) {
        // As in an SVG, what goes around twice has no hole.
        let options = FillOptions { fill_rule: FillRule::NonZero, ..FillOptions::default() };
        let path = PathBuilder::fill().with_style(PathStyle::Fill(options));
        self.build(path, pieces, color, window);
    }

    pub fn stroke(&self, pieces: &[Piece], Stroke { width, dashes }: Stroke, color: Hsla, window: &mut Window) {
        // A line that is thinner than this only gets paler.
        let line_width = f32::from(self.length(width)).max(0.6);
        // Nobody sees round ends on a thin line, and on a board with thousands of them they take most of the time.
        let is_thin = line_width < 1.;
        let (line_cap, line_join) =
            if is_thin { (LineCap::Butt, LineJoin::Bevel) } else { (LineCap::Round, LineJoin::Round) };
        let options = StrokeOptions { line_width, line_cap, line_join, ..StrokeOptions::default() };
        let path = PathBuilder::stroke(px(line_width)).with_style(PathStyle::Stroke(options));
        let path = match dashes {
            Some(dashes) => path.dash_array(&dashes.map(|length| self.length(length))),
            None => path,
        };
        self.build(path, pieces, color, window);
    }

    /// Everything that is `in_view`. What the owner writes in now is drawn by the field for that, and `faded` goes away soon.
    pub fn drawing(
        &self,
        drawing: &Drawing,
        in_view: Rect,
        written: Option<&str>,
        faded: impl Fn(&str) -> bool,
        images: &mut Images,
        window: &mut Window,
    ) {
        // The name of a group stands above it.
        let shows = |thing: &&Thing| thing.bounds().wider(24.).overlaps(in_view);
        let is_frame = |thing: &&Thing| thing.kind() == Kind::Group;
        // Frames lie below what is in them.
        let frames = drawing.things().filter(is_frame).filter(shows);
        for thing in frames.chain(drawing.things().filter(|thing| !is_frame(thing)).filter(shows)) {
            if written != Some(thing.id()) {
                let clear = if faded(thing.holder().unwrap_or(thing.id())) { 0.25 } else { 1. };
                self.thing(drawing, thing, clear, images, window);
            }
        }
    }

    fn thing(&self, drawing: &Drawing, thing: &Thing, clear: f32, images: &mut Images, window: &mut Window) {
        let opacity = thing.get("opacity").map_or(1., |_| thing.number_of("opacity") as f32 / 100.) * clear;
        let line = self.color(some(thing.text_of("strokeColor"), "#1e1e1e")).unwrap_or_default().opacity(opacity);
        let width = thing.number_of("strokeWidth");
        let is_open = thing.kind().has_points() && !thing.outline().is_closed;
        let inside = self.color(thing.text_of("backgroundColor")).filter(|_| !is_open);
        let mut inside = inside.map(|color| color.opacity(opacity));
        if let Some(lines) = thing.hatching() {
            let pieces: Vec<_> = lines.iter().flat_map(|[from, to]| [Move(*from), Line(*to)]).collect();
            let stroke = Stroke { width: width / 2., dashes: None };
            inside.take().into_iter().for_each(|color| self.stroke(&pieces, stroke, color, window));
        }
        let stroke = Stroke {
            width,
            dashes: match thing.text_of("strokeStyle") {
                "dashed" => Some([8., 8. + width]),
                "dotted" => Some([1.5, 6. + width]),
                _ => None,
            },
        };
        let rect = thing.rect();
        match thing.kind() {
            Kind::Box if thing.angle() == 0. && stroke.dashes.is_none() => {
                let radius = self.length(radius_of(thing) + width / 2.);
                let bounds = self.bounds(rect.wider(width / 2.));
                let border = self.length(width).max(px(0.6));
                window.paint_quad(quad(
                    bounds,
                    radius,
                    inside.unwrap_or_default(),
                    border,
                    line,
                    BorderStyle::default(),
                ));
            }
            Kind::Box | Kind::Ellipse | Kind::Diamond => {
                let pieces = turned(shape(thing, 0.), thing);
                inside.into_iter().for_each(|color| self.fill(&pieces, color, window));
                self.stroke(&pieces, stroke, line, window);
            }
            Kind::Stroke => {
                if let Some(color) = inside {
                    self.fill(&straight(&thing.outline().points), color, window);
                }
                self.fill(&ink(&thinned(thing.ink(), 1. / self.view.scale)), line, window);
            }
            Kind::Arrow | Kind::Line => {
                let pieces = turned(way(thing), thing);
                inside.into_iter().for_each(|color| self.fill(&pieces, color, window));
                self.stroke(&pieces, stroke, line, window);
                // The head of a dashed one has no dashes, as in Excalidraw.
                let dashes = stroke.dashes.filter(|[length, _]| *length < 8.);
                let stroke = Stroke { dashes, ..stroke };
                for head in heads(thing) {
                    self.stroke(&straight(&head), stroke, line, window);
                }
            }
            Kind::Text => {
                let is_on_arrow = |holder: &Thing| holder.kind() == Kind::Arrow;
                if thing.holder().and_then(|holder| drawing.thing(holder)).is_some_and(is_on_arrow) {
                    // It hides the line behind it.
                    window.paint_quad(fill(self.bounds(rect.wider(5.)), self.ground));
                }
                self.text(thing, line, window);
            }
            Kind::Group => {
                let line = self.color("#bbb").unwrap_or_default().opacity(clear);
                self.stroke(&rounded(rect, 8.), Stroke { width: 2., dashes: None }, line, window);
                let name = self.color("#777").unwrap_or_default().opacity(clear);
                let place = Rect::new([rect.x, rect.y - 6.], [0., 0.]);
                self.letters(
                    drawing.words(thing.id()),
                    "Helvetica",
                    14.,
                    [place.x, place.y],
                    0.,
                    (0., place.middle()),
                    name,
                    window,
                );
            }
            Kind::Picture | Kind::Other => {
                if let Some(ready) = images.get(thing, self.view.scale) {
                    return self.image(thing, &ready, opacity, window);
                }
                let bounds = self.bounds(rect);
                window.paint_quad(fill(bounds, self.color("#eee").unwrap_or_default().opacity(clear)));
                let line = self.color("#999").unwrap_or_default().opacity(clear);
                self.stroke(&rounded(rect, 0.), Stroke { width: 1., dashes: Some([4., 4.]) }, line, window);
            }
        }
    }

    fn image(&self, thing: &Thing, Ready { image, crop, is_turned }: &Ready, clear: f32, window: &mut Window) {
        // A turned one comes with all of its box around it.
        let place = if *is_turned { thing.bounds() } else { thing.rect() };
        let [left, top, wide, high] = *crop;
        let [width, height] = [place.size()[0] / wide, place.size()[1] / high];
        let whole = Rect::new([place.x - left * width, place.y - top * height], [width, height]);
        let (place, whole) = (self.bounds(place), self.bounds(whole));
        let _ = window.paint_image(place, whole, Corners::default(), image.clone(), 0, false);
        // The kit paints no image half clear, and under a veil it looks the same.
        if clear < 1. {
            let veil = self.ground.opacity(1. - clear);
            self.fill(&turned(rounded(thing.rect(), 0.), thing), veil, window);
        }
    }

    fn text(&self, thing: &Thing, color: Hsla, window: &mut Window) {
        let (rect, size) = (thing.rect(), thing.number_of("fontSize"));
        let line = Some(thing.number_of("lineHeight")).filter(|line| *line > 0.).unwrap_or(LINE);
        let (x, share) = match thing.text_of("textAlign") {
            "center" => (rect.middle()[0], 0.5),
            "right" => (rect.right, 1.),
            _ => (rect.x, 0.),
        };
        for (at, text) in thing.text_of("text").split('\n').enumerate() {
            let y = rect.y + (at as f64 + 0.5) * size * line + size * 0.36;
            let turned = (thing.angle(), rect.middle());
            self.letters(text, family(thing), size, [x, y], share, turned, color, window);
        }
    }

    /// A line of letters with its foot at `at`, and this share of it left of there. They are always laid out at their own size,
    /// so no letter moves among the others while the owner zooms, and drawn at the size that they have on the screen.
    #[allow(clippy::too_many_arguments)]
    fn letters(
        &self,
        text: &str,
        family: &'static str,
        size: f64,
        at: Point,
        share: f64,
        (angle, middle): (f64, Point),
        color: Hsla,
        window: &mut Window,
    ) {
        if text.is_empty() {
            return;
        }
        let run = TextRun { len: text.len(), font: font(family), color, ..TextRun::default() };
        let layout = window.text_system().layout_line(text.to_owned(), px(size as f32), &[run], None);
        let width = f64::from(f32::from(layout.width));
        let left = at[0] - width * share;
        if size * self.view.scale < SMALLEST {
            let bar = Rect::new([left, at[1] - size * 0.45], [width, size * 0.3]);
            return window.paint_quad(fill(self.bounds(bar), color.opacity(0.35)));
        }
        for run in &layout.runs {
            for glyph in run.glyphs.iter() {
                let [x, y] = [glyph.position.x, glyph.position.y].map(|at| f64::from(f32::from(at)));
                let spot = turn([left + x, at[1] + y], angle, middle);
                // The kit only paints upright letters, so a turned one is a shape. An emoji stays upright.
                if angle != 0. && !glyph.is_emoji {
                    let shape = letters::shape(run.font_id, glyph.id, window);
                    let to = |point: Point| turn([0, 1].map(|way| spot[way] + point[way] * size), angle, spot);
                    self.fill(&moved(&shape, to), color, window);
                    continue;
                }
                let (at, size) = (self.at(spot), self.length(size));
                let _ = match glyph.is_emoji {
                    true => window.paint_emoji(at, run.font_id, glyph.id, size),
                    false => window.paint_glyph(at, run.font_id, glyph.id, size, color),
                };
            }
        }
    }
}

/// A color of the file. In the dark, everything turns around as in Excalidraw, so each color stays what it is there.
pub fn color(text: &str, is_dark: bool, ground: Hsla) -> Option<Hsla> {
    if text.is_empty() || text == "transparent" {
        return None;
    }
    if matches!(text, "#ffffff" | "#fff") {
        return Some(ground);
    }
    let text = match text.strip_prefix('#') {
        Some(short) if short.len() == 3 => short.chars().flat_map(|digit| [digit, digit]).collect(),
        _ => text.trim_start_matches('#').to_owned(),
    };
    let Rgba { r, g, b, a } = Rgba::try_from(format!("#{text}").as_str()).ok()?;
    if !is_dark {
        return Some(Rgba { r, g, b, a }.into());
    }
    let [r, g, b] = [r, g, b].map(|part| 0.93 - 0.86 * part);
    let turned =
        [-0.574 * r + 1.43 * g + 0.144 * b, 0.426 * r + 0.43 * g + 0.144 * b, 0.426 * r + 1.43 * g - 0.856 * b];
    let [r, g, b] = turned.map(|part| part.clamp(0., 1.));
    Some(Rgba { r, g, b, a }.into())
}

fn some<'a>(text: &'a str, other: &'a str) -> &'a str {
    if text.is_empty() { other } else { text }
}

/// What this Mac has for the fonts of Excalidraw.
pub fn family(thing: &Thing) -> &'static str {
    match thing.number_of("fontFamily") as u64 {
        1 | 5 => "Chalkboard SE",
        3 | 8 => "Menlo",
        6 => "Avenir Next",
        _ => "Helvetica",
    }
}

fn radius_of(thing: &Thing) -> f64 {
    let [width, height] = thing.rect().size();
    if thing.is_round() { (width.min(height) / 4.).min(32.) } else { 0. }
}

pub fn straight(points: &[Point]) -> Vec<Piece> {
    let line = |(at, point): (usize, &Point)| if at == 0 { Move(*point) } else { Line(*point) };
    points.iter().enumerate().map(line).collect()
}

pub fn rounded(rect: Rect, radius: f64) -> Vec<Piece> {
    let (Rect { x, y, right, bottom, .. }, pull) = (rect, radius * (1. - BOW));
    let radius = radius.max(0.);
    vec![
        Move([x + radius, y]),
        Line([right - radius, y]),
        Curve([right - pull, y], [right, y + pull], [right, y + radius]),
        Line([right, bottom - radius]),
        Curve([right, bottom - pull], [right - pull, bottom], [right - radius, bottom]),
        Line([x + radius, bottom]),
        Curve([x + pull, bottom], [x, bottom - pull], [x, bottom - radius]),
        Line([x, y + radius]),
        Curve([x, y + pull], [x + pull, y], [x + radius, y]),
        Close,
    ]
}

/// The line around something that is selected, this far outside of it. A line or an arrow only shows its grips.
pub fn around(thing: &Thing, room: f64) -> Option<Vec<Piece>> {
    Some(match thing.kind() {
        Kind::Arrow | Kind::Line => return None,
        Kind::Stroke => rounded(thing.bounds().wider(room), room),
        Kind::Group => rounded(thing.rect().wider(room), 8. + room),
        Kind::Text | Kind::Picture | Kind::Other => turned(rounded(thing.rect().wider(room), room), thing),
        Kind::Box | Kind::Ellipse | Kind::Diamond => turned(shape(thing, room), thing),
    })
}

/// A box, an ellipse or a diamond before it is turned, with this much room around it.
fn shape(thing: &Thing, room: f64) -> Vec<Piece> {
    let rect = thing.rect().wider(room);
    match thing.kind() {
        Kind::Ellipse => {
            let ([x, y], [a, b]) = (rect.middle(), rect.size().map(|side| side / 2.));
            let to = |across: f64, down: f64| [x + a * across, y + b * down];
            vec![
                Move(to(1., 0.)),
                Curve(to(1., BOW), to(BOW, 1.), to(0., 1.)),
                Curve(to(-BOW, 1.), to(-1., BOW), to(-1., 0.)),
                Curve(to(-1., -BOW), to(-BOW, -1.), to(0., -1.)),
                Curve(to(BOW, -1.), to(1., -BOW), to(1., 0.)),
                Close,
            ]
        }
        Kind::Diamond => straight(&rect.diamond().points).into_iter().chain([Close]).collect(),
        _ => rounded(rect, radius_of(thing) + room),
    }
}

/// The way of a line or an arrow before it is turned.
fn way(thing: &Thing) -> Vec<Piece> {
    let points = thing.points();
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return Vec::new() };
    if thing.has_corners() {
        let turns = corners(points).flat_map(|[from, at, to]| [Line(from), Bend(at, to)]);
        return [Move(*first)].into_iter().chain(turns).chain([Line(*last)]).collect();
    }
    if thing.is_round() && points.len() > 2 {
        return [Move(*first)].into_iter().chain(bends(points).map(|[_, a, b, to]| Curve(a, b, to))).collect();
    }
    straight(points)
}

/// Without the points that are nearer than this to the one before.
fn thinned(points: &[Point], near: f64) -> Vec<Point> {
    let mut kept: Vec<Point> = Vec::with_capacity(points.len());
    for point in points {
        if kept.last().is_none_or(|last| (last[0] - point[0]).hypot(last[1] - point[1]) >= near) {
            kept.push(*point);
        }
    }
    kept
}

pub fn ink(edge: &[Point]) -> Vec<Piece> {
    let start = edge.first().map(|start| Move(*start));
    start.into_iter().chain(round(edge).map(|[by, to]| Bend(by, to))).chain([Close]).collect()
}

/// The heads of an arrow as they are seen, as long and as wide as Excalidraw makes them.
fn heads(thing: &Thing) -> Vec<[Point; 3]> {
    let (points, outline) = (thing.points(), &thing.outline().points);
    let far = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
    let ends = [
        ("startArrowhead", points.first_chunk::<2>(), outline.first().zip(outline.get(1))),
        ("endArrowhead", points.last_chunk::<2>(), outline.last().zip(outline.iter().rev().nth(1))),
    ];
    let head = |(field, piece, end): (&str, Option<&[Point; 2]>, Option<(&Point, &Point)>)| {
        let (tip, from) = end.filter(|_| !thing.text_of(field).is_empty())?;
        let size = f64::min(25., piece.map_or(0., |[a, b]| far(*a, *b)) / 2.);
        let length = far(*tip, *from).max(f64::MIN_POSITIVE);
        let back = [0, 1].map(|way| tip[way] - (tip[way] - from[way]) / length * size);
        let [left, right] = [-1., 1.].map(|side: f64| turn(back, side * 20_f64.to_radians(), *tip));
        Some([left, *tip, right])
    };
    ends.into_iter().filter_map(head).collect()
}

fn turn([x, y]: Point, angle: f64, [left, top]: Point) -> Point {
    let (sin, cos) = angle.sin_cos();
    let (x, y) = (x - left, y - top);
    [left + x * cos - y * sin, top + x * sin + y * cos]
}

/// Turned as the thing is.
fn turned(pieces: Vec<Piece>, thing: &Thing) -> Vec<Piece> {
    let (angle, middle) = (thing.angle(), thing.rect().middle());
    if angle == 0. {
        return pieces;
    }
    moved(&pieces, |point| turn(point, angle, middle))
}

/// The same with every point somewhere else.
fn moved(pieces: &[Piece], to: impl Fn(Point) -> Point) -> Vec<Piece> {
    let piece = |piece: &Piece| match *piece {
        Move(point) => Move(to(point)),
        Line(point) => Line(to(point)),
        Bend(by, end) => Bend(to(by), to(end)),
        Curve(a, b, end) => Curve(to(a), to(b), to(end)),
        Close => Close,
    };
    pieces.iter().map(piece).collect()
}
