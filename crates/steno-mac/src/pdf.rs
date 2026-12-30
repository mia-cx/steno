//! A document as a PDF. TextKit lays it out and Core Graphics draws it into memory. This never uses anything of the system for
//! printing, because that can send a document to a real printer.
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSAttributedStringAppKitDocumentFormats, NSGraphicsContext, NSLayoutManager, NSTextContainer, NSTextStorage,
};
use objc2_core_foundation::{CFMutableData, CGRect};
use objc2_core_graphics::{
    CGContext, CGDataConsumer, CGPDFContextBeginPage, CGPDFContextClose, CGPDFContextCreate, CGPDFContextEndPage,
};
use objc2_foundation::{NSAttributedString, NSData, NSLocale, NSPoint, NSSize};
use std::{fs, path::Path};

/// Around the text, in points. It leaves about 80 letters on a line.
const MARGIN: f64 = 72.;
const A4: NSSize = NSSize::new(595., 842.);
const LETTER: NSSize = NSSize::new(612., 792.);
/// Where paper is Letter, as Unicode lists it.
const LETTER_REGIONS: &str = "BZ CA CL CO CR GT MX NI PA PH PR SV US VE";
/// Longer ones would stop every window for seconds, because AppKit only reads HTML on the main thread.
const LONGEST: usize = 500_000;
/// The font of the window, because macOS takes Times when nobody says anything.
const STYLE: &str = "body { font-family: -apple-system; font-size: 12px; line-height: 1.4 }
    h1 { font-size: 20px } h2 { font-size: 16px } h3, h4, h5, h6 { font-size: 13px }
    code, pre { font-family: Menlo; font-size: 11px } td, th { border: 1px solid #999; padding: 4px }";

/// Writes this HTML, without a head, to a file, over what is there. Says whether that worked. It lets the event loop go on
/// meanwhile, so don't call it while something is borrowed. The HTML may have nothing in it that has to be loaded.
pub fn save(html: &str, path: &Path, _: MainThreadMarker) -> bool {
    if html.len() > LONGEST {
        return false;
    }
    let html = format!("<meta charset='utf-8'><style>{STYLE}</style>{html}");
    let data = NSData::with_bytes(html.as_bytes());
    // SAFETY: nobody wants the attributes of the document.
    let text = unsafe { NSAttributedString::initWithHTML_documentAttributes(NSAttributedString::alloc(), &data, None) };
    let region = NSLocale::currentLocale().regionCode().map(|region| region.to_string());
    let pdf = text.and_then(|text| draw(&text, paper(&region.unwrap_or_default())));
    pdf.is_some_and(|pdf| fs::write(path, pdf).is_ok())
}

fn paper(region: &str) -> NSSize {
    if LETTER_REGIONS.split(' ').any(|letter| letter == region) { LETTER } else { A4 }
}

/// Nothing when a part of the text is too high for a page.
fn draw(text: &NSAttributedString, paper: NSSize) -> Option<Vec<u8>> {
    let storage = NSTextStorage::new();
    storage.setAttributedString(text);
    let layout = NSLayoutManager::new();
    storage.addLayoutManager(&layout);
    let file = CFMutableData::new(None, 0)?;
    let page = CGRect::new(NSPoint::ZERO, paper);
    // SAFETY: the page lives longer than this call, and there is nothing more to say about the file.
    let pdf = unsafe { CGPDFContextCreate(CGDataConsumer::with_cf_data(Some(&file)).as_deref(), &page, None) }?;
    let context = NSGraphicsContext::graphicsContextWithCGContext_flipped(&pdf, true);
    let room = NSSize::new(paper.width - 2. * MARGIN, paper.height - 2. * MARGIN);
    loop {
        let container = NSTextContainer::initWithSize(NSTextContainer::alloc(), room);
        container.setLineFragmentPadding(0.);
        layout.addTextContainer(&container);
        let part = layout.glyphRangeForTextContainer(&container);
        if part.length == 0 && layout.numberOfGlyphs() > 0 {
            return None;
        }
        // SAFETY: there is nothing more to say about the page.
        unsafe { CGPDFContextBeginPage(Some(&pdf), None) };
        // AppKit goes from top to bottom, and a PDF from bottom to top.
        CGContext::translate_ctm(Some(&pdf), 0., paper.height);
        CGContext::scale_ctm(Some(&pdf), 1., -1.);
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        layout.drawBackgroundForGlyphRange_atPoint(part, NSPoint::new(MARGIN, MARGIN));
        layout.drawGlyphsForGlyphRange_atPoint(part, NSPoint::new(MARGIN, MARGIN));
        NSGraphicsContext::restoreGraphicsState_class();
        CGPDFContextEndPage(Some(&pdf));
        if part.end() >= layout.numberOfGlyphs() {
            CGPDFContextClose(Some(&pdf));
            return Some(file.to_vec());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_is_a4_unless_the_region_uses_letter() {
        assert_eq!(["US", "CA", "NL", "GB", ""].map(paper), [LETTER, LETTER, A4, A4, A4]);
    }
}
