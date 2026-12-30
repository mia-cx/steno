//! What a suggestion looks like: the same letters as in the field, but grey, on the same line.
use crate::field::{Caret, Writing};
use objc2::{AnyThread, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSColor, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
    NSKernAttributeName, NSLayoutManager,
};
use objc2_foundation::{NSAttributedString, NSDictionary, NSNumber, NSPoint, NSRect, NSSize, NSString};

/// A line is about this much taller than the size of its font.
const LINE: f64 = 1.13;
const SIZES: std::ops::RangeInclusive<f64> = 6. ..=144.;

/// The font by name, or the system's own when the app didn't tell or has a font of its own.
fn font(name: Option<&str>, size: f64) -> Retained<NSFont> {
    let named = name.and_then(|name| NSFont::fontWithName_size(&NSString::from_str(name), size));
    named.unwrap_or_else(|| NSFont::systemFontOfSize(size))
}

fn styled(text: &str, font: &NSFont, spacing: f64, color: &NSColor) -> Retained<NSAttributedString> {
    // SAFETY: constants of AppKit, each with a value of the type that it asks for.
    unsafe {
        let kerning = NSNumber::new_f64(spacing);
        let names = [NSFontAttributeName, NSForegroundColorAttributeName, NSKernAttributeName];
        let values: [&AnyObject; 3] = [font.as_ref(), color.as_ref(), kerning.as_ref()];
        // A spacing of zero isn't the same as none. It turns off what the font itself does between two letters.
        let count = if spacing == 0. { 2 } else { 3 };
        let style = NSDictionary::from_slices(&names[..count], &values[..count]);
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &NSString::from_str(text),
            Some(&style),
        )
    }
}

fn width(text: &str, font: &NSFont, spacing: f64) -> f64 {
    // SAFETY: measuring needs no drawing, and AppKit allows it on any thread.
    styled(text, font, spacing, &NSColor::blackColor()).size().width
}

/// The size and the spacing that make our letters as tall and as wide as those in the field. `word` is a piece of the
/// line and how wide it is there.
pub fn fit(name: Option<&str>, size: Option<f64>, line: f64, word: Option<(String, f64)>) -> (f64, f64) {
    /// Smaller differences come from rounding.
    const SAME: f64 = 0.03;
    /// A font that is more different than this is more likely a wrong measure.
    const MOST_SPACING: f64 = 0.15;
    let word = word.filter(|(text, width)| *width > 1. && !text.contains('\n') && text.trim().chars().count() > 1);
    let is_known = |name: &str| NSFont::fontWithName_size(&NSString::from_str(name), 12.).is_some();
    if let (Some(name), Some(size)) = (name.filter(|name| is_known(name)), size) {
        // The same font can only be wider because the page or the document is zoomed.
        let zoom = word.map_or(1., |(text, there)| there / width(&text, &font(Some(name), size), 0.));
        let zoom = if (zoom - 1.).abs() > SAME && (0.25..8.).contains(&zoom) { zoom } else { 1. };
        return ((size * zoom).clamp(*SIZES.start(), *SIZES.end()), 0.);
    }
    // Browsers give the size before zooming, but the height of the line is as it is on the screen.
    let by_line = line / LINE;
    let size = size.filter(|size| (0.8..1.25).contains(&(by_line / size))).unwrap_or(by_line);
    let size = size.clamp(*SIZES.start(), *SIZES.end());
    let spacing = word.map_or(0., |(text, there)| {
        let letters = text.encode_utf16().count() as f64;
        ((there - width(&text, &font(None, size), 0.)) / letters).clamp(-MOST_SPACING * size, MOST_SPACING * size)
    });
    (size, spacing)
}

/// A suggestion that is ready to be drawn.
pub struct Drawing {
    pub text: Retained<NSAttributedString>,
    /// Where its window goes, in points from the bottom left of the main screen, as AppKit counts. Windows only stand on
    /// whole points.
    pub frame: NSRect,
    /// Where the first letter stands in that window.
    pub start: NSPoint,
}

/// `None` when there is no room for even one word. `top` is the height of the main screen.
pub fn draw(text: &str, caret: Caret, writing: &Writing, top: f64) -> Option<Drawing> {
    /// Shows on light and on dark. The colour of the field's own text is no help, because an app that is light on a dark
    /// Mac says that its letters are white.
    const GREY: f64 = 0.54;
    let font = font(writing.font.as_deref(), writing.size);
    let color = NSColor::colorWithSRGBRed_green_blue_alpha(GREY, GREY, GREY, 1.);
    let text = in_room(text.lines().next()?, writing.room, |text| width(text, &font, writing.spacing))?;
    let width = width(&text, &font, writing.spacing).ceil();
    // AppKit makes the lines of a few old fonts taller than the fonts say, such as Helvetica.
    let layout = NSLayoutManager::new();
    let (line, above) = (layout.defaultLineHeightForFont(&font), layout.defaultBaselineOffsetForFont(&font));
    let is_native = (line - caret.height).abs() < 1.;
    let (above, below) = if is_native { (above, line - above) } else { (font.ascender(), -font.descender()) };
    let height = (above + below).max(caret.height).ceil();
    let left = if writing.is_right_to_left { caret.x - width } else { caret.x };
    let bottom = top - (caret.y + caret.height) - (height - caret.height) / 2.;
    // On a line between two pixels, letters get blurred. A screen has one or two pixels in a point.
    let baseline = ((bottom + (height - above - below) / 2. + below) * 2.).round() / 2.;
    let corner = NSPoint::new(left.floor(), bottom.floor());
    Some(Drawing {
        text: styled(&text, &font, writing.spacing, &color),
        frame: NSRect::new(corner, NSSize::new(width + 1., height + 1.)),
        start: NSPoint::new(left - corner.x, baseline - corner.y),
    })
}

/// As many whole words as fit, with "…" when some don't. Pressing the key still takes all of them.
fn in_room(text: &str, room: f64, width: impl Fn(&str) -> f64) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    if width(text) <= room {
        return Some(text.into());
    }
    let ends = text.char_indices().filter(|(at, c)| c.is_whitespace() && !text[..*at].trim().is_empty());
    let cut = |at: usize| format!("{}…", text[..at].trim_end());
    ends.map(|(at, _)| cut(at)).collect::<Vec<_>>().into_iter().rev().find(|cut| width(cut) <= room)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writing(room: f64) -> Writing {
        Writing { font: Some("Helvetica".into()), size: 16., spacing: 0., is_right_to_left: false, room }
    }

    const CARET: Caret = Caret { x: 100., y: 200., height: 20. };

    #[test]
    fn it_starts_at_the_cursor_and_runs_with_the_text() {
        let right = draw(" het werkt", CARET, &writing(500.), 1_000.).unwrap();
        assert_eq!((right.frame.origin.x, right.start.x, right.frame.origin.y), (100., 0., 780.));
        let left = draw("שלום", CARET, &Writing { is_right_to_left: true, ..writing(500.) }, 1_000.).unwrap();
        assert!((99. ..=101.).contains(&(left.frame.origin.x + left.frame.size.width)));
        // Its window can't stand between two points, so the letters do.
        let between = draw(" het", Caret { x: 100.7, ..CARET }, &writing(500.), 1_000.).unwrap();
        assert!(between.frame.origin.x == 100. && (between.start.x - 0.7).abs() < 0.001);
    }

    #[test]
    fn it_stops_at_the_edge_with_whole_words() {
        let shown = |room| draw(" een twee drie", CARET, &writing(room), 1_000.).map(|it| it.text.string().to_string());
        assert_eq!(shown(500.).as_deref(), Some(" een twee drie"));
        assert_eq!(shown(90.).as_deref(), Some(" een twee…"));
        assert_eq!(shown(50.).as_deref(), Some(" een…"));
        assert_eq!(shown(20.), None);
        assert_eq!(draw("eerst\ndan", CARET, &writing(500.), 1_000.).unwrap().text.string().to_string(), "eerst");
        assert!(draw("  ", CARET, &writing(500.), 1_000.).is_none());
    }

    #[test]
    fn it_gets_as_tall_and_as_wide_as_the_field() {
        let there = |name: &str, size: f64, text: &str| (text.to_string(), width(text, &font(Some(name), size), 0.));
        // A known font, as it is and zoomed.
        assert_eq!(fit(Some("Helvetica"), Some(16.), 18., Some(there("Helvetica", 16., "een twee"))), (16., 0.));
        let (zoomed, spacing) = fit(Some("Helvetica"), Some(16.), 27., Some(there("Helvetica", 24., "een twee")));
        assert!((zoomed - 24.).abs() < 0.2 && spacing == 0., "{zoomed}");
        // A hidden font, also when the size is the one before zooming.
        for (name, size, told) in [("Georgia", 20., 20.), ("Menlo", 14., 14.), ("Georgia", 30., 20.)] {
            let real = font(Some(name), size);
            let (fitted, spacing) =
                fit(None, Some(told), real.ascender() - real.descender(), Some(there(name, size, "een twee drie")));
            assert!((fitted / size - 1.).abs() < 0.12, "{name} {size}: {fitted}");
            let (ours, theirs) = (width(" en vier", &font(None, fitted), spacing), there(name, size, " en vier").1);
            assert!((ours - theirs).abs() < size * 0.5, "{name} {size}: {ours} next to {theirs}");
        }
        // Without anything to go by, the line alone decides.
        assert_eq!(fit(None, None, 20. * LINE, None).0.round(), 20.);
    }
}
