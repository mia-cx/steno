//! 🌐 (Fn) as a key to hold, in every app. It needs no permission.
//!
//! macOS has no shortcut for 🌐 alone. But it tells every app when a modifier key goes down or up, and when somebody last
//! pressed a key, though not which one. That is enough to tell 🌐 alone from 🌐 with another key.
use block2::{DynBlock, RcBlock};
use objc2::{MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventType};
use objc2_core_foundation::{CFPreferencesGetAppIntegerValue, CFString};
use objc2_core_graphics::{CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventType};
use objc2_foundation::{NSProcessInfo, NSRunLoop, NSRunLoopCommonModes, NSTimer};
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
    time::Duration,
};

const GLOBE: u16 = 63;
const ESCAPE: u16 = 53;
/// What a key for the volume, the brightness or the music sends, in Apple's `IOLLEvent.h`.
const MEDIA_KEY: i16 = 8;
/// How often to look for another key while 🌐 is down.
const LOOK: f64 = 0.02;
/// Another key says something about the press only right after it, in seconds. Later it is a bump, or the volume, and
/// must not cost anybody what they said.
const RIGHT_AFTER: f64 = 1.;
/// Only the keyboard itself, and not what Steno or another app types.
const KEYBOARD: CGEventSourceStateID = CGEventSourceStateID::HIDSystemState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobePress {
    Down,
    Up,
    /// Another key came right after it, so it was 🌐+E or an arrow, and nobody held 🌐 for Steno. It comes instead of
    /// `Up`.
    Combined,
}

/// Listens to 🌐 until it is dropped.
pub struct Globe {
    monitors: Vec<Retained<AnyObject>>,
    ear: Rc<Ear>,
}

struct Ear {
    hold: Cell<Hold>,
    /// Runs only while 🌐 is down.
    timer: RefCell<Option<Retained<NSTimer>>>,
    on_press: Box<dyn Fn(GlobePress)>,
}

/// When 🌐 went down, in seconds since the Mac started. `None` also when it is down for another key.
#[derive(Clone, Copy, Default)]
struct Hold(Option<f64>);

impl Hold {
    /// 🌐 went down or up at this moment. `last_key` is when any other key went down last.
    fn change(&mut self, is_down: bool, at: f64, last_key: f64) -> Option<GlobePress> {
        if !is_down {
            return self.look(last_key).or_else(|| self.0.take().map(|_| GlobePress::Up));
        }
        let is_new = self.0.is_none();
        self.0.get_or_insert(at);
        is_new.then_some(GlobePress::Down)
    }

    fn look(&mut self, last_key: f64) -> Option<GlobePress> {
        self.0.take_if(|since| *since < last_key && last_key <= *since + RIGHT_AFTER).map(|_| GlobePress::Combined)
    }
}

impl Globe {
    /// A press can turn out to be [`Combined`](GlobePress::Combined) until this long after it, plus the moment that it
    /// takes to notice.
    pub const RIGHT_AFTER: Duration = Duration::from_millis((RIGHT_AFTER * 1000.) as u64);

    /// Every press gives one `Down`, and then one `Up` or `Combined`. The callback runs on the main thread.
    pub fn new(on_press: impl Fn(GlobePress) + 'static, _: MainThreadMarker) -> Self {
        let ear = Rc::new(Ear { hold: Cell::default(), timer: RefCell::default(), on_press: Box::new(on_press) });
        let mask = NSEventMask::FlagsChanged | NSEventMask::SystemDefined;
        // The first one hears what goes to other apps, and the second one what goes to Steno.
        let hears = ear.clone();
        // SAFETY: macOS gives a living event.
        let others = RcBlock::new(move |event: NonNull<NSEvent>| hears.hear(unsafe { event.as_ref() }));
        let hears = ear.clone();
        let ours = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: as above.
            hears.hear(unsafe { event.as_ref() });
            event.as_ptr()
        });
        let others = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &others);
        // SAFETY: the block returns the event that it got.
        let ours = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &ours) };
        Self { monitors: others.into_iter().chain(ours).collect(), ear }
    }
}

impl Drop for Globe {
    fn drop(&mut self) {
        // SAFETY: they come from `new`, and are removed once.
        self.monitors.iter().for_each(|monitor| unsafe { NSEvent::removeMonitor(monitor) });
        // Whatever a press started also ends.
        self.ear.change(|hold| hold.0.take().map(|_| GlobePress::Up));
    }
}

impl Ear {
    fn hear(self: &Rc<Self>, event: &NSEvent) {
        if event.r#type() == NSEventType::SystemDefined {
            if event.subtype().0 == MEDIA_KEY {
                self.change(|hold| hold.look(event.timestamp()));
            }
            return;
        }
        // Arrows and F keys also say that Fn is down, under their own number.
        if event.keyCode() == GLOBE {
            let is_down = event.modifierFlags().contains(NSEventModifierFlags::Function);
            self.change(|hold| hold.change(is_down, event.timestamp(), last_key()));
            self.watch();
        }
    }

    fn change(&self, change: impl FnOnce(&mut Hold) -> Option<GlobePress>) {
        let mut hold = self.hold.get();
        let press = change(&mut hold);
        self.hold.set(hold);
        if hold.0.is_none()
            && let Some(timer) = self.timer.take()
        {
            timer.invalidate();
        }
        press.into_iter().for_each(&self.on_press);
    }

    /// No event says that another key went down, because that needs a permission. So while 🌐 is down, this asks.
    fn watch(self: &Rc<Self>) {
        if self.hold.get().0.is_none() || self.timer.borrow().is_some() {
            return;
        }
        let ear = self.clone();
        let look: RcBlock<dyn Fn(NonNull<NSTimer>)> = RcBlock::new(move |_| ear.look());
        let look: &DynBlock<_> = &look;
        // SAFETY: the timer runs on the main thread, where everything here lives.
        unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(LOOK, true, look);
            // Also while a menu is open.
            NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            self.timer.replace(Some(timer));
        }
    }

    fn look(&self) {
        // Escape has a meaning of its own while somebody dictates.
        if CGEventSource::key_state(KEYBOARD, ESCAPE) {
            return self.hold.set(Hold(self.hold.get().0.map(|_| now())));
        }
        // macOS tells nobody about a release in a password field. `key_state` says that 🌐 is up while it is down.
        let is_down = CGEventSource::flags_state(KEYBOARD).contains(CGEventFlags::MaskSecondaryFn);
        self.change(|hold| if is_down { hold.look(last_key()) } else { hold.change(false, now(), last_key()) });
    }
}

fn now() -> f64 {
    NSProcessInfo::processInfo().systemUptime()
}

/// When a key went down last. Modifier keys don't count.
fn last_key() -> f64 {
    now() - CGEventSource::seconds_since_last_event_type(KEYBOARD, CGEventType::KeyDown)
}

/// What macOS itself does at a press of 🌐.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobeUse {
    InputSource,
    Emoji,
    /// At two presses.
    Dictation,
}

impl GlobeUse {
    /// What the owner chose in the settings of macOS, and `None` for nothing. Steno only ever reads it.
    pub fn now(_: MainThreadMarker) -> Option<Self> {
        match chosen().or_else(usual)? {
            1 => Some(Self::InputSource),
            2 => Some(Self::Emoji),
            3 => Some(Self::Dictation),
            _ => None,
        }
    }
}

fn chosen() -> Option<isize> {
    let (key, of) = (CFString::from_static_str("AppleFnUsageType"), CFString::from_static_str("com.apple.HIToolbox"));
    let mut is_there = 0;
    // SAFETY: `is_there` lives until the answer is there.
    let chosen = unsafe { CFPreferencesGetAppIntegerValue(&key, &of, &mut is_there) };
    (is_there != 0).then_some(chosen)
}

/// Without a choice it depends on the keyboard layouts and on Dictation. Only macOS knows, and Apple doesn't document the
/// question, so it is looked up by name.
fn usual() -> Option<isize> {
    type Ask = unsafe extern "C" fn() -> i32;
    // SAFETY: the function of Carbon takes nothing and gives a number.
    unsafe {
        let ask = libc::dlsym(libc::RTLD_DEFAULT, c"TISGetFnUsageType".as_ptr());
        std::mem::transmute::<*mut libc::c_void, Option<Ask>>(ask).map(|ask| ask() as isize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use GlobePress::*;

    #[test]
    fn held_alone_it_is_for_steno() {
        let mut hold = Hold::default();
        // Somebody typed until right before it.
        assert_eq!(hold.change(true, 10., 9.99), Some(Down));
        assert_eq!(hold.change(true, 10.1, 9.99), None, "a second event for the same press");
        assert_eq!(hold.look(9.99), None);
        assert_eq!(hold.change(false, 12., 9.99), Some(Up));
        assert_eq!(hold.change(false, 12.1, 9.99), None, "a release without a press");
        assert_eq!(hold.change(true, 13., 12.5), Some(Down));
    }

    #[test]
    fn with_another_key_it_is_for_that_key() {
        // Seen while it is down, or not before the release.
        for looks in [true, false] {
            let mut hold = Hold::default();
            // Steno was busy, so the other key was already there when it heard of 🌐.
            assert_eq!(hold.change(true, 10., 10.04), Some(Down));
            let other = if looks { hold.look(10.04) } else { hold.change(false, 10.1, 10.04) };
            assert_eq!(other, Some(Combined));
            assert_eq!(hold.change(false, 10.2, 10.04), None, "it ended already");
            assert_eq!(hold.change(true, 11., 10.04), Some(Down), "the next press counts again");
        }
    }

    #[test]
    fn a_key_that_comes_later_takes_nothing_away() {
        // At the limit, and right behind it.
        for (last_key, ends) in [(10. + RIGHT_AFTER, Combined), (10.01 + RIGHT_AFTER, Up), (190., Up)] {
            for looks in [true, false] {
                let mut hold = Hold::default();
                assert_eq!(hold.change(true, 10., 9.), Some(Down));
                let seen = if looks { hold.look(last_key) } else { None };
                assert_eq!(seen, (looks && ends == Combined).then_some(Combined), "{last_key}");
                let release = hold.change(false, 200., last_key);
                assert_eq!(seen.or(release), Some(ends), "{last_key}");
                assert_eq!((hold.look(201.), hold.change(false, 201., 201.)), (None, None), "it ends once");
            }
        }
    }

    #[test]
    fn this_macos_still_tells_what_it_does_with_the_globe_key() {
        assert!(usual().is_some_and(|number| (0..=3).contains(&number)));
    }
}
