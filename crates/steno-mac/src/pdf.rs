//! A document as a PDF. macOS lays it out and writes it, on the paper that the owner's printers use.
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAttributedStringAppKitDocumentFormats, NSPrintInfo, NSPrintJobSavingURL, NSPrintOperation, NSPrintSaveJob,
    NSTextView,
};
use objc2_foundation::{NSAttributedString, NSCopying, NSData, NSPoint, NSRect, NSSize, NSString, NSURL};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

/// Around the text, in points. It leaves about 80 letters on a line.
const MARGIN: f64 = 72.;
/// Longer ones would stop every window for seconds, because AppKit only does this on the main thread.
const LONGEST: usize = 500_000;
/// The font of the window, because macOS takes Times when nobody says anything.
const STYLE: &str = "body { font-family: -apple-system; font-size: 12px; line-height: 1.4 }
    h1 { font-size: 20px } h2 { font-size: 16px } h3, h4, h5, h6 { font-size: 13px }
    code, pre { font-family: Menlo; font-size: 11px } td, th { border: 1px solid #999; padding: 4px }";

/// Writes this HTML, without a head, to a file, over what is there. Says whether that worked. It lets the event loop go on
/// meanwhile, so don't call it while something is borrowed. The HTML may have nothing in it that has to be loaded.
pub fn save(html: &str, path: &Path, mtm: MainThreadMarker) -> bool {
    if html.len() > LONGEST {
        return false;
    }
    let html = format!("<meta charset='utf-8'><style>{STYLE}</style>{html}");
    let data = NSData::with_bytes(html.as_bytes());
    // SAFETY: nobody wants the attributes of the document.
    let text = unsafe { NSAttributedString::initWithHTML_documentAttributes(NSAttributedString::alloc(), &data, None) };
    let (Some(text), Some(path)) = (text, path.to_str()) else { return false };
    // A copy, so that nothing changes for the next time that somebody prints.
    let info = NSPrintInfo::sharedPrintInfo().copy();
    [NSPrintInfo::setLeftMargin, NSPrintInfo::setRightMargin, NSPrintInfo::setTopMargin, NSPrintInfo::setBottomMargin]
        .iter()
        .for_each(|set| set(&info, MARGIN));
    info.setVerticallyCentered(false);
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    // SAFETY: AppKit's own keys, each with the kind of value that it asks for.
    unsafe {
        info.setJobDisposition(NSPrintSaveJob);
        info.dictionary().insert(NSPrintJobSavingURL, &url);
    }
    let began = SystemTime::now();
    let size = NSSize::new(info.paperSize().width - 2. * MARGIN, 10.);
    let view = NSTextView::initWithFrame(NSTextView::alloc(mtm), NSRect::new(NSPoint::new(0., 0.), size));
    // SAFETY: only asking for this gives the older text engine. The newer one draws the marks of a list a second time.
    let _ = unsafe { view.layoutManager() };
    // SAFETY: the view has just been made, and it keeps its storage.
    unsafe { view.textStorage() }.expect("a new view has one").setAttributedString(&text);
    view.sizeToFit();
    let print = NSPrintOperation::printOperationWithView_printInfo(&view, &info);
    print.setShowsPrintPanel(false);
    print.setShowsProgressPanel(false);
    // It also says yes when there was no place for the file. Some disks only count in steps of two seconds.
    let is_new = |at: SystemTime| at + Duration::from_secs(2) >= began;
    print.runOperation() && fs::metadata(path).and_then(|file| file.modified()).is_ok_and(is_new)
}
