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

/// Calls back when the text, the cursor, the field or the app may have changed. Look with
/// [`Destination::at_cursor`](crate::Destination::at_cursor) then. It stops when dropped.
pub struct FieldWatch {
    is_on: Arc<AtomicBool>,
    is_shown: Arc<AtomicBool>,
}

impl FieldWatch {
    /// The callback runs on a thread of its own, where it may take its time. What changes meanwhile gives one more call.
    pub fn new(on_change: impl FnMut() + Send + 'static) -> Self {
        // Its name is only looked up when it is another one, because this asks ten times a second.
        let last = std::cell::RefCell::new(None::<App>);
        let front_app = move || {
            let mut last = last.borrow_mut();
            if last.as_ref().map(|app| app.pid) != keys::front_process() {
                *last = App::in_front();
            }
            last.clone()
        };
        Self::with_front_app(front_app, on_change)
    }

    #[doc(hidden)]
    pub fn with_front_app(
        front_app: impl Fn() -> Option<App> + Send + 'static,
        mut on_change: impl FnMut() + Send + 'static,
    ) -> Self {
        let (is_on, is_shown) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let watch = Self { is_on: is_on.clone(), is_shown: is_shown.clone() };
        std::thread::spawn(move || {
            let (mut app, mut listener, mut tried) = (None, None, Instant::now());
            while is_on.load(Ordering::Relaxed) {
                let now = front_app();
                let is_new = now != app;
                app = now;
                if is_new {
                    listener = None;
                }
                // An app that just started doesn't answer yet, so this tries again until it does.
                if listener.is_none() && (is_new || tried.elapsed() > TRY_AGAIN) {
                    tried = Instant::now();
                    listener = app.as_ref().and_then(|app| Listener::new(app.pid).ok());
                }
                let has_heard = listener.as_ref().is_some_and(|listener| listener.wait(STEP));
                if is_new || has_heard || is_shown.load(Ordering::Relaxed) {
                    on_change();
                }
                if listener.is_none() {
                    std::thread::sleep(STEP);
                }
            }
        });
        watch
    }

    /// While a suggestion shows, this also calls back ten times a second, because no app gives notice when it scrolls.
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
