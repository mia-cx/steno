//! Follows the cursor in whichever app is in front, through the notices that apps send. It sees no keys.
use crate::{ax::Element, field::App, keys};
use objc2_application_services::{AXError, AXObserver, AXUIElement};
use objc2_core_foundation::{CFRetained, CFRunLoop, CFString, kCFRunLoopDefaultMode};
use std::{
    cell::Cell,
    ffi::c_void,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Two tell that letters start and stop being put together, and the last ones that the field went somewhere else.
const NOTICES: [&str; 9] = [
    "AXFocusedUIElementChanged",
    "AXSelectedTextChanged",
    "AXValueChanged",
    "AXTextInputMarkingSessionBegan",
    "AXTextInputMarkingSessionEnded",
    "AXFocusedWindowChanged",
    "AXWindowMoved",
    "AXWindowResized",
    "AXWindowMiniaturized",
];
/// How often it looks which app is in front, and whether it should stop.
const STEP: Duration = Duration::from_millis(100);
const TRY_AGAIN: Duration = Duration::from_secs(1);
/// After this many steps without a notice, only every fifth one still looks at a suggestion that shows.
const QUICK: u32 = 30;

/// Whether to look at the place of a suggestion now. A field that scrolls takes it along, and nobody reads one for long
/// that they don't take.
fn looks(quiet: u32) -> bool {
    quiet < QUICK || quiet.is_multiple_of(5)
}

/// Calls back when the text, the cursor, the field or the app may have changed. Look with
/// [`Destination::at_cursor`](crate::Destination::at_cursor) then. It stops when dropped.
pub struct FieldWatch {
    is_on: Arc<AtomicBool>,
    is_shown: Arc<AtomicBool>,
}

impl FieldWatch {
    /// The callback runs on a thread of its own, where it may take its time. What changes meanwhile gives one more call.
    ///
    /// An app that it may not hear is never asked for anything, and coming to the front is the only change there that
    /// counts.
    pub fn new(may_hear: impl Fn(&App) -> bool + Send + 'static, on_change: impl FnMut() + Send + 'static) -> Self {
        // Its name is only looked up when it is another one, because this asks ten times a second.
        let last = std::cell::RefCell::new(None::<App>);
        let front_app = move || {
            let mut last = last.borrow_mut();
            if last.as_ref().map(|app| app.pid) != keys::front_process() {
                *last = App::in_front();
            }
            last.clone()
        };
        Self::with_front_app(front_app, may_hear, on_change)
    }

    #[doc(hidden)]
    pub fn with_front_app(
        front_app: impl Fn() -> Option<App> + Send + 'static,
        may_hear: impl Fn(&App) -> bool + Send + 'static,
        mut on_change: impl FnMut() + Send + 'static,
    ) -> Self {
        let (is_on, is_shown) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let watch = Self { is_on: is_on.clone(), is_shown: is_shown.clone() };
        std::thread::spawn(move || {
            let (mut app, mut listener, mut tried, mut quiet) = (None, None, Instant::now(), 0);
            while is_on.load(Ordering::Relaxed) {
                let now = front_app().map(|app| (may_hear(&app), app));
                let is_new = now != app;
                app = now;
                if is_new {
                    listener = None;
                }
                // An app that just started doesn't answer yet, so this tries again until it does.
                if listener.is_none() && (is_new || tried.elapsed() > TRY_AGAIN) {
                    tried = Instant::now();
                    let heard = app.as_ref().filter(|(may_hear, _)| *may_hear);
                    listener = heard.and_then(|(_, app)| Listener::new(app.pid).ok());
                }
                let has_heard = listener.as_ref().is_some_and(|listener| listener.wait(STEP));
                quiet = if is_new || has_heard { 0 } else { quiet + 1 };
                if quiet == 0 || is_shown.load(Ordering::Relaxed) && looks(quiet) {
                    on_change();
                }
                if listener.is_none() {
                    std::thread::sleep(STEP);
                }
            }
        });
        watch
    }

    /// While a suggestion shows, this also calls back a few times a second, because no app gives notice when it scrolls.
    pub fn set_shown(&self, is_shown: bool) {
        self.is_shown.store(is_shown, Ordering::Relaxed);
    }
}

impl Drop for FieldWatch {
    fn drop(&mut self) {
        self.is_on.store(false, Ordering::Relaxed);
    }
}

/// Hears one app. It stays on the thread that made it, because its notices arrive on that thread's run loop.
struct Listener {
    observer: CFRetained<AXObserver>,
    has_heard: Box<Cell<bool>>,
}

unsafe extern "C-unwind" fn heard(
    _: NonNull<AXObserver>,
    _: NonNull<AXUIElement>,
    _: NonNull<CFString>,
    has_heard: *mut c_void,
) {
    // SAFETY: the listener owns this value and outlives its observer, all on one thread.
    unsafe { &*has_heard.cast::<Cell<bool>>() }.set(true);
}

impl Listener {
    fn new(pid: i32) -> Result<Self, AXError> {
        let mut out = std::ptr::null_mut();
        // SAFETY: `out` is a place for one pointer, and `heard` has the type that macOS asks for.
        let error = unsafe { AXObserver::create(pid, Some(heard), NonNull::from(&mut out)) };
        let observer = NonNull::new(out).filter(|_| error == AXError::Success).ok_or(error)?;
        // SAFETY: "create" hands over ownership.
        let listener = Self { observer: unsafe { CFRetained::from_raw(observer) }, has_heard: Box::default() };
        let app = Element::app(pid);
        app.wake();
        let answers = NOTICES.map(|name| {
            let has_heard = (&raw const *listener.has_heard).cast_mut().cast();
            // SAFETY: `has_heard` is in a box, so it stays in place for as long as the listener lives.
            unsafe { listener.observer.add_notification(app.raw(), &CFString::from_static_str(name), has_heard) }
        });
        if !answers.contains(&AXError::Success) {
            return Err(answers[0]);
        }
        // SAFETY: a question about our own observer, and a constant of Core Foundation.
        let (source, mode) = unsafe { (listener.observer.run_loop_source(), kCFRunLoopDefaultMode) };
        CFRunLoop::current().ok_or(AXError::Failure)?.add_source(Some(&source), mode);
        Ok(listener)
    }

    /// Returns at the first notice, or when time is up. Says whether there was one.
    fn wait(&self, time: Duration) -> bool {
        // SAFETY: a constant of Core Foundation.
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, time.as_secs_f64(), true);
        self.has_heard.replace(false)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: as in `new`.
        let (source, mode) = unsafe { (self.observer.run_loop_source(), kCFRunLoopDefaultMode) };
        if let Some(current) = CFRunLoop::current() {
            current.remove_source(Some(&source), mode);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, mpsc};

    /// The menu offers to turn Tab on in the app in front, so it has to know which one that is.
    #[test]
    fn going_from_one_app_to_the_next_counts_when_neither_may_be_heard() {
        let front = Arc::new(Mutex::new("one"));
        let (say, said) = mpsc::channel();
        let now = {
            let front = front.clone();
            move || Some(App { pid: 1, id: (*front.lock().unwrap()).into() })
        };
        let _watch = FieldWatch::with_front_app(now, |_| false, move || say.send(()).unwrap());
        for app in ["two", "one", "two"] {
            said.recv_timeout(Duration::from_secs(2)).expect("it says so");
            *front.lock().unwrap() = app;
        }
        said.recv_timeout(Duration::from_secs(2)).expect("it says so");
        assert!(said.recv_timeout(Duration::from_millis(300)).is_err(), "nothing changed any more");
    }

    #[test]
    fn a_suggestion_that_nobody_takes_is_looked_at_less_often() {
        let looks = |steps: std::ops::Range<u32>| steps.filter(|quiet| looks(*quiet)).count();
        assert_eq!((looks(0..30), looks(30..90)), (30, 12));
    }
}
