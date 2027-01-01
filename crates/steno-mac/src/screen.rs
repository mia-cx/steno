//! The text in the window around a field, for Tab.
//!
//! macOS gives a picture of that one window, Apple's own text recognition reads it on this Mac, and then the picture is gone.
//! Nothing else on the screen is ever in it.
//!
//! The recognition has two ways. The accurate one runs on the Neural Engine, and macOS prepares it for 10 to 40 seconds after
//! every new version of Steno, and again after it cleared that. On a Mac with a full disk it then mostly failed. The fast one
//! needs none of that and reads a window in 30 milliseconds. It reads 98 of 100 words right, in the alphabets of its languages
//! (`docs/research/tab.md`).
use crate::{Destination, Refusal};
use block2::RcBlock;
use objc2::{AnyThread, rc::Retained};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGImage, CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowNumber};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSString};
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration, SCWindow,
};
use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequestTextRecognitionLevel};
use std::{
    ptr::NonNull,
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

/// macOS asks the owner about pictures once a month, and nothing comes before they answer.
const PATIENCE: Duration = Duration::from_secs(60);
/// The longer side of a picture, in pixels. Text in a window that is larger than this stays readable.
const LONGEST: f64 = 2_560.;
/// The lowest text that is read, as a part of the height of the window. It leaves out the smallest labels.
const LOWEST: f32 = 0.006;
/// Letters with fewer pixels than on a Retina screen are read badly, also when they are only blown up.
const SHARP: f64 = 2.;
/// All that the fast way knows. Without them it leaves out accents, also in a language that isn't here, such as Dutch.
const LANGUAGES: [&str; 6] = ["en-US", "de-DE", "fr-FR", "es-ES", "it-IT", "pt-BR"];
/// Two lines at most this far apart, as a part of the height of the window, stand beside each other.
const SAME_LINE: f64 = 0.012;

/// One line of text in a window. There is no `Debug`, so that none ends up in a log.
#[derive(Clone, PartialEq)]
pub struct Line {
    pub text: String,
    /// How far it is from the field in points, and 0 inside. What stands above or below the field is always nearer than what
    /// stands beside it, such as a list of other conversations.
    pub distance: f64,
}

impl Destination {
    /// The text in the window that this field is in, from top to bottom. It takes a moment, and longer while macOS asks the
    /// owner. The caller decides whether it may look, and looks again before it uses the text.
    pub fn read_window(&self) -> Result<Vec<Line>, Refusal> {
        let (window, field) = self.frames().ok_or(Refusal::NoField)?;
        // The last moment before the picture.
        self.check_app()?;
        let picture = picture(self.app.pid, window).ok_or(Refusal::NoField)?;
        self.check_app()?;
        Ok(lines(&read(&picture), window, field))
    }
}

/// Something that macOS made on a thread of its own.
struct Made<T>(T);

// SAFETY: these are only for pieces of ScreenCaptureKit and pictures, which don't change any more, and one thread has them at
// a time.
unsafe impl<T> Send for Made<T> {}

fn answer<T>(answers: &Receiver<Option<Made<T>>>) -> Option<T> {
    answers.recv_timeout(PATIENCE).ok().flatten().map(|made| made.0)
}

/// A picture of the window with this frame, without what is in front of it.
fn picture(pid: i32, frame: CGRect) -> Option<CFRetained<CGImage>> {
    let (tell, told) = channel();
    let hear = RcBlock::new(move |content: *mut SCShareableContent, _: *mut NSError| {
        // SAFETY: macOS gives one that is there, or null.
        let _ = tell.send(unsafe { Retained::retain(content) }.map(Made));
    });
    // SAFETY: macOS keeps a copy of the block, and calls it once.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, true, &hear,
        );
    }
    let windows: Vec<_> = {
        // SAFETY: these only read.
        let of_app = |window: &Retained<SCWindow>| unsafe {
            window.windowLayer() == 0 && window.owningApplication().is_some_and(|app| app.processID() == pid)
        };
        unsafe { answer(&told)?.windows() }.iter().filter(of_app).collect()
    };
    // SAFETY: as above.
    let frames: Vec<_> = windows.iter().map(|window| unsafe { (window.windowID(), window.frame()) }).collect();
    let window = &windows[own(&frames, &front_to_back(), frame)?];

    let (tell, told) = channel();
    let hear = RcBlock::new(move |image: *mut CGImage, _: *mut NSError| {
        // SAFETY: as above.
        let _ = tell.send(NonNull::new(image).map(|image| Made(unsafe { CFRetained::retain(image) })));
    });
    // SAFETY: all of these take plain values, and the block as above.
    unsafe {
        let filter = SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), window);
        let settings = SCStreamConfiguration::new();
        let scale = f64::from(filter.pointPixelScale()).max(SHARP);
        let scale = scale.min(LONGEST / frame.size.width.max(frame.size.height).max(1.));
        settings.setWidth((frame.size.width * scale) as usize);
        settings.setHeight((frame.size.height * scale) as usize);
        settings.setScalesToFit(true);
        // What floats above it is another window.
        settings.setIncludeChildWindows(false);
        settings.setShowsCursor(false);
        settings.setIgnoreShadowsSingleWindow(true);
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(&filter, &settings, Some(&hear));
    }
    answer(&told)
}

fn area(rect: CGRect) -> f64 {
    rect.size.width * rect.size.height
}

/// The numbers of the windows on the screen, the one in front first.
fn front_to_back() -> Vec<u32> {
    let options = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(windows) = CGWindowListCopyWindowInfo(options, 0) else { return Vec::new() };
    // SAFETY: macOS gives a list of dictionaries with texts as keys.
    let windows = unsafe { windows.cast_unchecked::<CFDictionary<CFString, CFType>>() };
    // SAFETY: a constant of Core Graphics.
    let number = |window: CFRetained<CFDictionary<CFString, CFType>>| window.get(unsafe { kCGWindowNumber });
    let number = |window| number(window)?.downcast::<CFNumber>().ok()?.as_i64()?.try_into().ok();
    windows.iter().filter_map(number).collect()
}

/// Which of these is the field's own window, by its number and its frame. An app can have more with the same frame, such as
/// browser windows that fill the screen. The one with the cursor is in front of those. `None` when that isn't certain,
/// because a picture of another window would show what Tab has no business with.
fn own(windows: &[(u32, CGRect)], front_to_back: &[u32], window: CGRect) -> Option<usize> {
    /// Apps and macOS can differ by a border.
    const LEAST: f64 = 0.8;
    /// Two that differ by less than this can both be it.
    const EVEN: f64 = 0.02;
    let likeness = |frame: &CGRect| {
        let both = area(crate::field::overlap(*frame, window));
        both / (area(*frame) + area(window) - both).max(1.)
    };
    let all: Vec<_> = windows.iter().map(|(_, frame)| likeness(frame)).collect();
    let best = all.iter().copied().max_by(f64::total_cmp).filter(|best| *best >= LEAST)?;
    let alike: Vec<_> = (0..all.len()).filter(|index| all[*index] >= best - EVEN).collect();
    if let [only] = alike[..] {
        return Some(only);
    }
    let place = |index: &usize| front_to_back.iter().position(|number| *number == windows[*index].0);
    let places: Option<Vec<_>> = alike.iter().map(|index| Some((place(index)?, *index))).collect();
    places?.into_iter().min().map(|(_, index)| index)
}

/// The text in a picture, and where it is as parts of its width and height, from the top left corner.
fn read(picture: &CGImage) -> Vec<(String, CGRect)> {
    objc2::rc::autoreleasepool(|_| {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Fast);
        request.setRecognitionLanguages(&NSArray::from_retained_slice(&LANGUAGES.map(NSString::from_str)));
        request.setUsesLanguageCorrection(true);
        request.setMinimumTextHeight(LOWEST);
        // SAFETY: there are no options.
        let reader = unsafe {
            VNImageRequestHandler::initWithCGImage_options(
                VNImageRequestHandler::alloc(),
                picture,
                &NSDictionary::new(),
            )
        };
        if reader.performRequests_error(&NSArray::from_slice(&[&***request])).is_err() {
            return Vec::new();
        }
        let found = request.results();
        let line = |line: Retained<objc2_vision::VNRecognizedTextObservation>| {
            let text = line.topCandidates(1).firstObject()?.string().to_string();
            // SAFETY: it only reads.
            let CGRect { origin, size } = unsafe { line.boundingBox() };
            Some((text, CGRect::new(CGPoint::new(origin.x, 1. - origin.y - size.height), size)))
        };
        found.into_iter().flatten().filter_map(line).collect()
    })
}

/// Puts them in the order in which somebody reads, and says how far each is from the field.
fn lines(found: &[(String, CGRect)], window: CGRect, field: CGRect) -> Vec<Line> {
    let on_screen = |rect: &CGRect| {
        let origin = CGPoint::new(
            window.origin.x + rect.origin.x * window.size.width,
            window.origin.y + rect.origin.y * window.size.height,
        );
        CGRect::new(origin, CGSize::new(rect.size.width * window.size.width, rect.size.height * window.size.height))
    };
    let mut found: Vec<_> = found.iter().collect();
    found.sort_by(|(_, a), (_, b)| {
        let row = |rect: &CGRect| ((rect.origin.y + rect.size.height / 2.) / SAME_LINE).round();
        row(a).total_cmp(&row(b)).then(a.origin.x.total_cmp(&b.origin.x))
    });
    found
        .into_iter()
        .map(|(text, rect)| Line { text: text.clone(), distance: distance(on_screen(rect), field) })
        .collect()
}

fn distance(line: CGRect, field: CGRect) -> f64 {
    /// Farther than any window is high.
    const BESIDE: f64 = 100_000.;
    let gap = |start: f64, length: f64, other: f64, other_length: f64| {
        (other - start - length).max(start - other - other_length).max(0.)
    };
    let across = gap(line.origin.x, line.size.width, field.origin.x, field.size.width);
    let down = gap(line.origin.y, line.size.height, field.origin.y, field.size.height);
    down + if across > 0. { BESIDE + across } else { 0. }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_app_kit::{
        NSBitmapImageRep, NSColor, NSDeviceRGBColorSpace, NSFont, NSFontAttributeName, NSGraphicsContext,
    };
    use objc2_app_kit::{NSRectFill, NSStringDrawing};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    fn rect(x: f64, y: f64, width: f64, height: f64) -> CGRect {
        CGRect::new(CGPoint::new(x, y), CGSize::new(width, height))
    }

    /// A window of 1,000 by 600 points, as macOS gives it for a sharp screen. It is only ever in memory.
    fn drawn(texts: &[(&str, f64, f64)]) -> Retained<NSBitmapImageRep> {
        // SAFETY: macOS makes room for the picture itself, and the drawing stays on this thread.
        unsafe {
            let picture = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(), std::ptr::null_mut(), 2_000, 1_200, 8, 4, true, false, NSDeviceRGBColorSpace, 0, 0,
            ).unwrap();
            picture.setSize(NSSize::new(1_000., 600.));
            NSGraphicsContext::saveGraphicsState_class();
            NSGraphicsContext::setCurrentContext(
                NSGraphicsContext::graphicsContextWithBitmapImageRep(&picture).as_deref(),
            );
            NSColor::whiteColor().set();
            NSRectFill(NSRect::new(NSPoint::new(0., 0.), NSSize::new(1_000., 600.)));
            let font = NSDictionary::from_slices(&[NSFontAttributeName], &[NSFont::systemFontOfSize(13.).as_ref()]);
            for (text, x, y) in texts {
                NSString::from_str(text).drawAtPoint_withAttributes(NSPoint::new(*x, 580. - y), Some(&font));
            }
            NSGraphicsContext::restoreGraphicsState_class();
            picture
        }
    }

    #[test]
    fn a_picture_is_read_from_top_to_bottom_with_the_field_as_the_middle() {
        let picture = drawn(&[
            ("Did the export for Vandersteen finish?", 300., 100.),
            ("Kun je Zoë morgen de blauwe schaal geven?", 300., 140.),
            ("Tobias Lindqvist", 20., 140.),
            ("Something in the field", 300., 500.),
        ]);
        let image = picture.CGImage().unwrap();
        let found = read(&image);
        let lines = lines(&found, rect(50., 40., 1_000., 600.), rect(340., 520., 600., 60.));
        // It can see a gap inside a word.
        let texts: Vec<_> = lines.iter().map(|line| line.text.replace(' ', "")).collect();
        assert_eq!(
            texts,
            [
                "DidtheexportforVandersteenfinish?",
                "TobiasLindqvist",
                "KunjeZoëmorgendeblauweschaalgeven?",
                "Somethinginthefield"
            ]
        );
        let far: Vec<_> = lines.iter().map(|line| line.distance).collect();
        assert!(far[3] == 0. && far[2] < far[0] && far[0] < far[1], "{far:?}");
    }

    #[test]
    fn only_the_own_window_of_a_field_is_read() {
        let window = rect(100., 100., 800., 600.);
        let [low, aside, full] =
            [rect(100., 100., 800., 300.), rect(300., 100., 800., 600.), rect(0., 0., 1_440., 900.)];
        let with_border = rect(99., 99., 802., 602.);
        assert_eq!(own(&[(1, low), (2, aside), (3, full)], &[1, 2, 3], window), None);
        assert_eq!(own(&[(1, low), (2, with_border), (3, full)], &[3, 1, 2], window), Some(1));
        assert_eq!(own(&[], &[], window), None);
    }

    /// Two browser windows that fill the screen. ScreenCaptureKit names them in any order.
    #[test]
    fn of_two_windows_with_one_frame_the_front_one_is_read_or_none() {
        let window = rect(0., 25., 1_440., 875.);
        let palette = (7, rect(600., 300., 240., 180.));
        for windows in [[(5, window), (6, window), palette], [palette, (6, window), (5, window)]] {
            let read = |order: &[u32]| own(&windows, order, window).map(|index| windows[index].0);
            assert_eq!((read(&[5, 6]), read(&[6, 5])), (Some(5), Some(6)));
            // A window of another app and a palette of this one are in front of both.
            assert_eq!(read(&[9, 7, 6, 5]), Some(6));
            assert_eq!(read(&[7, 5, 9, 6]), Some(5));
            // Nobody knows where both are.
            assert_eq!((read(&[5, 7]), read(&[])), (None, None));
        }
        // A cascade: the other one is in front, and is still not it.
        let behind = [(5, rect(22., 47., 1_418., 853.)), (6, window)];
        assert_eq!(own(&behind, &[5, 6], window), Some(1));
    }
}
