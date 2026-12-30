//! Pictures that macOS draws in memory: a whole board as a PNG, and images of the owner in a form that a board can have.
use objc2::{AnyThread, rc::Retained};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSCompositingOperation, NSDeviceRGBColorSpace, NSGraphicsContext, NSImage,
};
use objc2_foundation::{NSData, NSDictionary, NSPoint, NSRect, NSSize};

/// The most pixels on the longest side of an image. Excalidraw makes them smaller too.
const LONGEST: f64 = 2_000.;
/// The most pixels on the longest side of a board, or one that is miles wide would take all memory.
const LONGEST_BOARD: f64 = 8_000.;

fn read(bytes: &[u8]) -> Option<(Retained<NSImage>, [f64; 2])> {
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))?;
    // A photo says how large it wants to be on paper, and only its pixels count here.
    let pixels = image.representations().iter().map(|part| [part.pixelsWide(), part.pixelsHigh()]).max();
    let size = pixels.filter(|size| size.iter().all(|side| *side > 0)).map(|size| size.map(|side| side as f64));
    let size = size.unwrap_or([image.size().width, image.size().height]);
    size.iter().all(|side| side.is_finite() && *side >= 1.).then_some((image, size))
}

fn draw(image: &NSImage, size: [f64; 2], kind: NSBitmapImageFileType) -> Option<Vec<u8>> {
    let [width, height] = size.map(|side| (side.round() as isize).max(1));
    // SAFETY: it makes its own room for the pixels, and nothing here outlives this function.
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), width, height, 8, 4, true, false, NSDeviceRGBColorSpace, 0, 0,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    let place = NSRect::new(NSPoint::ZERO, NSSize::new(width as f64, height as f64));
    image.drawInRect_fromRect_operation_fraction(place, NSRect::ZERO, NSCompositingOperation::SourceOver, 1.);
    NSGraphicsContext::restoreGraphicsState_class();
    // SAFETY: there are no properties that could be of a wrong type.
    unsafe { bitmap.representationUsingType_properties(kind, &NSDictionary::new()) }.map(|bytes| bytes.to_vec())
}

/// The picture of a board as a PNG, with this many pixels for a point on the board, or fewer when it is huge.
pub fn png(svg: &str, scale: f64) -> Option<Vec<u8>> {
    png_within(svg, scale, LONGEST_BOARD)
}

/// The same with at most this many pixels on its longest side.
pub fn png_within(svg: &str, scale: f64, most: f64) -> Option<Vec<u8>> {
    let (image, _) = read(svg.as_bytes())?;
    let size = [image.size().width, image.size().height];
    let scale = scale.min(most / size[0].max(size[1]));
    draw(&image, size.map(|side| side * scale), NSBitmapImageFileType::PNG)
}

/// An image that a board can have, with its size: the same bytes when it can have those, and otherwise drawn anew. That also
/// loses what a photo knows about where it was made. `None` when it is no image.
pub fn image(bytes: &[u8]) -> Option<(Vec<u8>, [f64; 2])> {
    let (image, size) = read(bytes)?;
    let scale = f64::min(1., LONGEST / size[0].max(size[1]));
    let is_known = [&b"\x89PNG"[..], b"GIF8"].iter().any(|start| bytes.starts_with(start));
    if is_known && scale == 1. && bytes.len() <= steno_board::MOST_BYTES {
        return Some((bytes.into(), size));
    }
    let size = size.map(|side| (side * scale).round().max(1.));
    let is_photo = bytes.starts_with(b"\xff\xd8");
    let kinds = [NSBitmapImageFileType::PNG, NSBitmapImageFileType::JPEG];
    let fits = |kind| draw(&image, size, kind).filter(|bytes| bytes.len() <= steno_board::MOST_BYTES);
    // A screenshot stays sharp as a PNG, and a photo would only get large.
    kinds.into_iter().skip(usize::from(is_photo)).find_map(fits).map(|bytes| (bytes, size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use steno_board::{Drawing, Fill, Kind, Line, Look, Rect};

    fn size_of(png: &[u8]) -> [u32; 2] {
        [16, 20].map(|at| u32::from_be_bytes(png[at..at + 4].try_into().unwrap()))
    }

    #[test]
    fn a_board_becomes_a_picture_with_all_that_is_on_it() {
        let mut drawing = Drawing::default();
        let shapes =
            [("a", Kind::Box, "Tap 🚰 in the kitchen"), ("b", Kind::Ellipse, "水桶"), ("c", Kind::Diamond, "Dry?")];
        for (at, (id, kind, text)) in shapes.into_iter().enumerate() {
            drawing.draw(id, kind, Rect::new([at as f64 * 300., 0.], [200., 90.]));
            drawing.write(id, text);
        }
        let look = Look {
            fill: Some(Fill::Solid),
            line: Some(Line::Dashed),
            color: Some(steno_board::Color::Blue),
            weight: None,
        };
        drawing.look(&["b".into()], look);
        drawing.connect("d", ["a", "b"]);
        drawing.write("d", "slowly");
        drawing.connect("e", ["b", "c"]);
        drawing.turn(&["c".into()], 0.3);
        let small = png(&drawing.picture(&[]), 1.).unwrap();
        // An image in an image.
        let [width, height] = size_of(&small).map(f64::from);
        drawing.draw_image("f", "itself", &small, [width, height], [400., 400.]).unwrap();
        drawing.turn(&["f".into()], -0.2);
        let large = png(&drawing.picture(&[]), 2.).unwrap();
        assert!(size_of(&large)[0] >= 2 * size_of(&small)[0], "{:?}", size_of(&large));
        if let Some(folder) = std::env::var_os("STENO_LOOK") {
            std::fs::write(std::path::Path::new(&folder).join("board.png"), &large).unwrap();
        }
    }

    #[test]
    fn an_image_gets_a_form_that_a_board_can_have() {
        let svg = |side: u32| {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{side}\" height=\"{side}\"><rect width=\"9\" height=\"9\"/></svg>"
            )
        };
        let small = png(&svg(40), 1.).unwrap();
        assert_eq!(image(&small), Some((small, [40., 40.])), "the same bytes");
        let large = png(&svg(5_000), 1.).unwrap();
        let (bytes, size) = image(&large).unwrap();
        assert_eq!((size, size_of(&bytes)), ([2_000.; 2], [2_000; 2]));
        for broken in [&b""[..], b"hello", b"\x89PNG", &large[..99]] {
            assert_eq!(image(broken), None);
        }
    }
}
