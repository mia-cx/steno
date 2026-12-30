//! The shapes of letters, for texts that are turned.
use super::paint::Piece;
use gpui_kit::{FontId, GlyphId, Window};
use objc2_app_kit::{NSBezierPath, NSBezierPathElement, NSFont, NSFontDescriptor};
use objc2_foundation::{NSPoint, NSString};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// The size at which macOS gives the shapes, which has more than enough places behind the point.
const SIZE: f64 = 1_000.;

type Shapes = HashMap<(FontId, GlyphId), Rc<[Piece]>>;

thread_local! {
    static SHAPES: RefCell<Shapes> = RefCell::default();
}

/// This letter in a font of size one, with its foot at zero.
pub fn shape(font: FontId, glyph: GlyphId, window: &Window) -> Rc<[Piece]> {
    if let Some(shape) = SHAPES.with_borrow(|shapes| shapes.get(&(font, glyph)).cloned()) {
        return shape;
    }
    let family = window.text_system().get_font_for_id(font).map(|font| font.family);
    let shape: Rc<[Piece]> = family.map(|family| draw(&family, glyph)).unwrap_or_default().into();
    SHAPES.with_borrow_mut(|shapes| shapes.insert((font, glyph), shape.clone()));
    shape
}

fn draw(family: &str, glyph: GlyphId) -> Vec<Piece> {
    let about = NSFontDescriptor::fontDescriptorWithName_size(&NSString::from_str(family), SIZE);
    let Some(font) = NSFont::fontWithDescriptor_size(&about, SIZE) else { return Vec::new() };
    let path = NSBezierPath::bezierPath();
    path.moveToPoint(NSPoint::ZERO);
    path.appendBezierPathWithCGGlyph_inFont(glyph.0 as u16, &font);
    let at = |point: NSPoint| [point.x / SIZE, -point.y / SIZE];
    let piece = |index: isize| {
        let mut points = [NSPoint::ZERO; 3];
        // SAFETY: no piece has more than three points.
        let kind = unsafe { path.elementAtIndex_associatedPoints(index, points.as_mut_ptr()) };
        let [a, b, c] = points.map(at);
        match kind {
            NSBezierPathElement::MoveTo => Piece::Move(a),
            NSBezierPathElement::LineTo => Piece::Line(a),
            NSBezierPathElement::CubicCurveTo => Piece::Curve(a, b, c),
            NSBezierPathElement::QuadraticCurveTo => Piece::Bend(a, b),
            _ => Piece::Close,
        }
    };
    (0..path.elementCount()).map(piece).collect()
}
