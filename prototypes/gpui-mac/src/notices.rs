//! Listens for an app's own change notices, the way Tab could follow typing without seeing any key.
use crate::ax;
use objc2_application_services::{AXError, AXObserver, AXUIElement};
use objc2_core_foundation::{CFRetained, CFRunLoop, CFString, kCFRunLoopDefaultMode};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
use std::{cell::RefCell, ffi::c_void, ptr::NonNull, time::{Duration, Instant}};

/// A later notice belongs to something else than the last key press.
const SLOWEST: f64 = 1.;
/// Notices about one key press arrive together. Only the first counts.
const SAME_PRESS: f64 = 0.002;

/// Delays in milliseconds between a key press and the first notice about it.
#[derive(Default)]
struct Heard {
    notices: usize,
    delays: Vec<f64>,
    press: Option<Instant>,
}

unsafe extern "C-unwind" fn heard(_: NonNull<AXObserver>, _: NonNull<AXUIElement>, _: NonNull<CFString>, heard: *mut c_void) {
    // SAFETY: `Watch` owns this value and outlives its observer. Both live on one thread.
    let mut heard = unsafe { &*heard.cast::<RefCell<Heard>>() }.borrow_mut();
    heard.notices += 1;
    let since = CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::CombinedSessionState, CGEventType::KeyDown);
    if !(0. ..SLOWEST).contains(&since) {
        return;
    }
    let Some(press) = Instant::now().checked_sub(Duration::from_secs_f64(since)) else { return };
    let is_same = heard.press.is_some_and(|last| press.saturating_duration_since(last).as_secs_f64() < SAME_PRESS);
    if !is_same {
        heard.press = Some(press);
        heard.delays.push(since * 1e3);
    }
}

/// Listens to one app for as long as it lives. Use it on a single thread, away from the main thread.
pub struct Watch {
    observer: CFRetained<AXObserver>,
    heard: Box<RefCell<Heard>>,
}

impl Watch {
    pub fn new(pid: i32) -> Result<Self, AXError> {
        let mut out = std::ptr::null_mut();
        let error = unsafe { AXObserver::create(pid, Some(heard), NonNull::from(&mut out)) };
        let observer = NonNull::new(out).filter(|_| error == AXError::Success).ok_or(error)?;
        let watch = Self { observer: unsafe { CFRetained::from_raw(observer) }, heard: Box::default() };
        let app = unsafe { AXUIElement::new_application(pid) };
        unsafe { app.set_messaging_timeout(0.5) };
        let ask = |name| {
            let heard = (&raw const *watch.heard).cast_mut().cast();
            unsafe { watch.observer.add_notification(&app, &CFString::from_static_str(name), heard) }
        };
        let answers = [ask("AXValueChanged"), ask("AXSelectedTextChanged")];
        if answers.iter().all(|answer| *answer != AXError::Success) {
            return Err(answers[0]);
        }
        let source = unsafe { watch.observer.run_loop_source() };
        CFRunLoop::current().ok_or(AXError::Failure)?.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
        Ok(watch)
    }

    /// Waits for notices, then returns how many came and the delays not reported before.
    pub fn listen(&self, time: Duration) -> (usize, Vec<f64>) {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, time.as_secs_f64(), false);
        let mut heard = self.heard.borrow_mut();
        (heard.notices, std::mem::take(&mut heard.delays))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let source = unsafe { self.observer.run_loop_source() };
        if let Some(current) = CFRunLoop::current() {
            current.remove_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
        }
    }
}

/// Set by a self test: the only app Steno may look at, wherever its window is.
#[allow(dead_code)]
pub static ONLY: std::sync::OnceLock<(i32, String)> = std::sync::OnceLock::new();

/// The app in front, unless it is Steno.
#[allow(dead_code)]
pub fn other_app() -> Option<(i32, String)> {
    if let Some(only) = ONLY.get() {
        return Some(only.clone());
    }
    ax::front_app().filter(|(pid, _)| *pid != std::process::id() as i32)
}
