//! Hears one key while somebody holds it, in every app.
//!
//! macOS has no shortcut for a modifier key alone. But it tells every app when one goes down or up, and when somebody last
//! pressed another key, though not which one. That is enough to tell 🌐 alone from 🌐 with another key, and it needs no
//! permission. An extra mouse button is heard in the same way.
use crate::{
    event::{Event, Hears, Monitors, What},
    key::{Button, HoldKey, Modifier},
    shortcuts::Press,
};
use block2::{DynBlock, RcBlock};
use dispatch2::{DispatchQueue, MainThreadBound};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::NSEvent;
use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopDefaultMode};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use objc2_foundation::{NSProcessInfo, NSRunLoop, NSRunLoopCommonModes, NSTimer};
use std::{
    any::Any,
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::NonNull,
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

const ESCAPE: u16 = 53;
/// How often to look for another key while a modifier is down.
const LOOK: f64 = 0.02;
/// Another key says something about the press only right after it, in seconds. Later it is a bump, or the volume, and
/// must not cost anybody what they said.
const RIGHT_AFTER: f64 = HoldKey::RIGHT_AFTER.as_secs() as f64;
/// Only the keyboard itself, and not what Steno or another app types.
const KEYBOARD: CGEventSourceStateID = CGEventSourceStateID::HIDSystemState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldPress {
    Down,
    Up,
    /// Only for a modifier alone: another key came right after it, so it was 🌐+E or ⌘C, and nobody held it for Steno. It
    /// comes instead of `Up`.
    Combined,
}

impl From<Press> for HoldPress {
    fn from(press: Press) -> Self {
        match press {
            Press::Down => Self::Down,
            Press::Up => Self::Up,
        }
    }
}

/// Every press gives one `Down`, and then one `Up` or `Combined`.
pub type OnHold = Rc<dyn Fn(HoldPress)>;

/// When the key went down, in seconds since the Mac started. `None` also when it is down for another key.
#[derive(Clone, Copy, Default)]
struct Hold(Option<f64>);

impl Hold {
    /// The key went down or up at this moment. `last_key` is when any other key went down last.
    fn change(&mut self, is_down: bool, at: f64, last_key: f64) -> Option<HoldPress> {
        if !is_down {
            return self.look(last_key).or_else(|| self.0.take().map(|_| HoldPress::Up));
        }
        let is_new = self.0.is_none();
        self.0.get_or_insert(at);
        is_new.then_some(HoldPress::Down)
    }

    fn look(&mut self, last_key: f64) -> Option<HoldPress> {
        self.0.take_if(|since| *since < last_key && last_key <= *since + RIGHT_AFTER).map(|_| HoldPress::Combined)
    }
}

/// Hears a modifier key alone.
pub struct ModifierEar {
    key: Modifier,
    hold: Cell<Hold>,
    /// Runs only while the key is down.
    timer: RefCell<Option<Retained<NSTimer>>>,
    on_press: OnHold,
    this: Weak<Self>,
}

impl ModifierEar {
    pub fn new(key: Modifier, on_press: OnHold) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            key,
            hold: Cell::default(),
            timer: RefCell::default(),
            on_press,
            this: this.clone(),
        })
    }

    fn change(&self, change: impl FnOnce(&mut Hold) -> Option<HoldPress>) {
        let mut hold = self.hold.get();
        let press = change(&mut hold);
        self.hold.set(hold);
        if hold.0.is_none()
            && let Some(timer) = self.timer.take()
        {
            timer.invalidate();
        }
        press.into_iter().for_each(|press| (self.on_press)(press));
    }

    /// No event says that another key went down, because that needs a permission. So while the key is down, this asks.
    fn watch(&self) {
        if self.hold.get().0.is_none() || self.timer.borrow().is_some() {
            return;
        }
        let ear = self.this.clone();
        let look: RcBlock<dyn Fn(NonNull<NSTimer>)> = RcBlock::new(move |_| {
            ear.upgrade().into_iter().for_each(|ear| ear.look());
        });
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
        // macOS tells nobody about a release in a password field. `key_state` says that 🌐 and every key on the right are up
        // while they are down, so only the flags tell.
        let is_down = self.key.is_down(CGEventSource::flags_state(KEYBOARD));
        self.change(
            |hold| if is_down { hold.look(self.last_key()) } else { hold.change(false, now(), self.last_key()) },
        );
    }

    /// When another key went down last. Modifier keys don't count, because they say so themselves.
    fn last_key(&self) -> f64 {
        // With ⌘ or ⇧, a click is also something else.
        let clicks = [CGEventType::LeftMouseDown, CGEventType::RightMouseDown, CGEventType::OtherMouseDown];
        let clicks = clicks.into_iter().filter(|_| self.key != Modifier::GLOBE);
        let all = clicks.chain([CGEventType::KeyDown]);
        now() - all.map(|kind| CGEventSource::seconds_since_last_event_type(KEYBOARD, kind)).fold(f64::MAX, f64::min)
    }
}

impl Hears for ModifierEar {
    fn hear(&self, event: &NSEvent) -> bool {
        let Some(Event { what, is_down, flags, at }) = Event::read(event) else { return false };
        match what {
            // Whoever holds ⇧ already wants another shortcut.
            What::Modifier(key) if key == self.key && (!is_down || key.is_alone(flags)) => {
                self.change(|hold| hold.change(is_down, at, self.last_key()));
                self.watch();
            }
            What::Modifier(_) | What::MediaKey => self.change(|hold| hold.look(at)),
            _ => {}
        }
        false
    }
}

impl Drop for ModifierEar {
    fn drop(&mut self) {
        // Whatever a press started also ends.
        self.change(|hold| hold.0.take().map(|_| HoldPress::Up));
    }
}

fn now() -> f64 {
    NSProcessInfo::processInfo().systemUptime()
}

/// Tells the presses of one mouse button from all others.
#[derive(Clone, Copy)]
struct Click {
    button: Button,
    is_down: bool,
}

impl Click {
    /// `None` when it isn't for Steno. A release always is after a press that was, whatever the modifiers do meanwhile.
    fn hear(&mut self, number: u8, is_down: bool, flags: CGEventFlags) -> Option<HoldPress> {
        if !self.button.has_number(number) || is_down && Button::new(number, flags) != Some(self.button) {
            return None;
        }
        let was_down = std::mem::replace(&mut self.is_down, is_down);
        (was_down != is_down).then_some(if is_down { HoldPress::Down } else { HoldPress::Up })
    }
}

/// Hears an extra mouse button.
pub struct ButtonEar {
    click: Cell<Click>,
    on_press: OnHold,
}

impl ButtonEar {
    pub fn new(button: Button, on_press: OnHold) -> Rc<Self> {
        Rc::new(Self { click: Cell::new(Click { button, is_down: false }), on_press })
    }

    fn click(&self, number: u8, is_down: bool, flags: CGEventFlags) {
        let mut click = self.click.get();
        let press = click.hear(number, is_down, flags);
        self.click.set(click);
        press.into_iter().for_each(|press| (self.on_press)(press));
    }
}

impl Hears for ButtonEar {
    fn hear(&self, event: &NSEvent) -> bool {
        if let Some(Event { what: What::Button(number), is_down, flags, .. }) = Event::read(event) {
            self.click(number, is_down, flags);
        }
        false
    }
}

impl Drop for ButtonEar {
    fn drop(&mut self) {
        if self.click.get().is_down {
            (self.on_press)(HoldPress::Up);
        }
    }
}

/// Takes the clicks with one mouse button away from other apps, where it means Back. Only this needs a permission. Without
/// it Steno still hears the button, and the app in front does too.
///
/// While a tap is there, macOS waits for it at every click with an extra button. So it has a thread of its own, compares
/// two numbers, and never asks for any other event.
pub struct Tap(Arc<Reach>);

struct Reach {
    /// Whether anybody still wants the clicks.
    is_on: AtomicBool,
    /// Hands a click that was taken to the ear, without waiting for it.
    tell: Box<dyn Fn(u8, bool, CGEventFlags) + Send + Sync>,
}

struct Tapped {
    click: Cell<Click>,
    reach: Arc<Reach>,
}

/// The tap goes away together with this.
struct Port(CFRetained<CFMachPort>);

impl Tap {
    pub fn new(ear: &Rc<ButtonEar>, mtm: MainThreadMarker) -> Self {
        let there = Arc::new(MainThreadBound::new(Rc::downgrade(ear), mtm));
        let tell = move |number, is_down, flags| {
            let there = there.clone();
            DispatchQueue::main().exec_async(move || {
                let mtm = MainThreadMarker::new().expect("the main queue");
                there.get(mtm).upgrade().into_iter().for_each(|ear| ear.click(number, is_down, flags));
            });
        };
        let reach = Arc::new(Reach { is_on: AtomicBool::new(true), tell: Box::new(tell) });
        let tapped = Tapped { click: ear.click.clone(), reach: reach.clone() };
        thread::spawn(move || tapped.run());
        Self(reach)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // From here on it lets every click through, and within a second it is gone.
        self.0.is_on.store(false, Ordering::Relaxed);
    }
}

impl Tapped {
    fn run(&self) {
        const LOOK_AGAIN: Duration = Duration::from_secs(1);
        let mut port: Option<Port> = None;
        while self.reach.is_on.load(Ordering::Relaxed) {
            // The owner can give and take the permission at any time. A tap that stays without it can stop the mouse of the
            // whole Mac, so it goes at once.
            if !crate::permissions::is_trusted() {
                port = None;
            } else if let Some(Port(port)) = &port {
                // macOS turns it off when it was slow, such as when the Mac just woke up.
                if !CGEvent::tap_is_enabled(port) {
                    CGEvent::tap_enable(port, true);
                }
            } else {
                port = self.tap();
            }
            if port.is_some() {
                // SAFETY: the constant is always there.
                CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, LOOK_AGAIN.as_secs_f64(), true);
            } else {
                thread::sleep(LOOK_AGAIN);
            }
        }
    }

    fn tap(&self) -> Option<Port> {
        let mask = 1 << CGEventType::OtherMouseDown.0 | 1 << CGEventType::OtherMouseUp.0;
        let (place, options) = (CGEventTapPlacement::HeadInsertEventTap, CGEventTapOptions::Default);
        // SAFETY: `self` lives longer than the port, and `tapped` has the type that macOS asks for.
        let port = unsafe {
            let this = std::ptr::from_ref(self).cast_mut().cast();
            CGEvent::tap_create(CGEventTapLocation::SessionEventTap, place, options, mask, Some(tapped), this)
        };
        let port = Port(port?);
        let source = CFMachPort::new_run_loop_source(None, Some(&port.0), 0)?;
        // SAFETY: the constant is always there.
        CFRunLoop::current()?.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
        Some(port)
    }

    /// Says whether Steno keeps this event.
    fn takes(&self, kind: CGEventType, event: &CGEvent) -> bool {
        let is_down = kind == CGEventType::OtherMouseDown;
        // It can also be the news that the tap was turned off.
        if !is_down && kind != CGEventType::OtherMouseUp || !self.reach.is_on.load(Ordering::Relaxed) {
            return false;
        }
        let number = CGEvent::integer_value_field(Some(event), CGEventField::MouseEventButtonNumber);
        let (Ok(number), flags) = (u8::try_from(number), CGEvent::flags(Some(event))) else { return false };
        let mut click = self.click.get();
        let is_ours = click.hear(number, is_down, flags).is_some();
        self.click.set(click);
        if is_ours {
            (self.reach.tell)(number, is_down, flags);
        }
        is_ours
    }
}

unsafe extern "C-unwind" fn tapped(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    this: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: macOS gives a living event, and `this` is the one from `tap`.
    let is_taken = unsafe { (*this.cast_const().cast::<Tapped>()).takes(kind, event.as_ref()) };
    if is_taken { std::ptr::null_mut() } else { event.as_ptr() }
}

impl Drop for Port {
    fn drop(&mut self) {
        self.0.invalidate();
    }
}

/// Starts to hear this on the real Mac.
pub fn listen_to_modifier(ear: &Rc<ModifierEar>) -> Box<dyn Any> {
    Box::new(Monitors::everywhere(Rc::downgrade(ear) as Weak<dyn Hears>))
}

/// The same for a mouse button. A click that the tap takes never gets to the monitors.
pub fn listen_to_button(ear: &Rc<ButtonEar>, mtm: MainThreadMarker) -> Box<dyn Any> {
    Box::new((Monitors::everywhere(Rc::downgrade(ear) as Weak<dyn Hears>), Tap::new(ear, mtm)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::made_up::{button, click, modifier};
    use HoldPress::*;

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

    const OPTION: u64 = 1 << 19;
    const COMMAND: u64 = 1 << 20;
    const SHIFT: u64 = 1 << 17;

    type Heard = Rc<RefCell<Vec<HoldPress>>>;

    fn heard() -> (Heard, OnHold) {
        let heard = Heard::default();
        let list = heard.clone();
        (heard, Rc::new(move |press| list.borrow_mut().push(press)))
    }

    /// Long before anybody touched this Mac, so what they type now is no other key here.
    fn ear(key: u16) -> (Heard, Rc<ModifierEar>) {
        let (heard, on_press) = heard();
        (heard, ModifierEar::new(Modifier::of(key).unwrap(), on_press))
    }

    #[test]
    fn left_and_right_are_two_keys() {
        let (heard, ear) = ear(54);
        ear.hear(&modifier(55, COMMAND | 0x8, 1.));
        ear.hear(&modifier(55, 0, 1.2));
        assert_eq!(*heard.borrow(), []);
        ear.hear(&modifier(54, COMMAND | 0x10, 2.));
        // The left one comes later and stays, so the flag for both stays too.
        ear.hear(&modifier(55, COMMAND | 0x18, 4.));
        ear.hear(&modifier(54, COMMAND | 0x8, 5.));
        assert_eq!(heard.take(), [Down, Up]);
        // A keyboard that doesn't say which side it is.
        ear.hear(&modifier(54, COMMAND, 6.));
        ear.hear(&modifier(54, 0, 7.));
        assert_eq!(heard.take(), [Down, Up]);
    }

    #[test]
    fn a_modifier_with_another_one_is_an_ordinary_shortcut() {
        let (heard, ear) = ear(54);
        // ⇧ was there already.
        ear.hear(&modifier(56, SHIFT | 0x2, 1.));
        ear.hear(&modifier(54, SHIFT | COMMAND | 0x12, 1.1));
        ear.hear(&modifier(54, SHIFT | 0x2, 1.3));
        assert_eq!(heard.take(), []);
        // It comes right after.
        ear.hear(&modifier(54, COMMAND | 0x10, 2.));
        ear.hear(&modifier(56, SHIFT | COMMAND | 0x12, 2.1));
        ear.hear(&modifier(54, SHIFT | 0x2, 2.3));
        assert_eq!(heard.take(), [Down, Combined]);
    }

    #[test]
    fn whoever_stops_listening_ends_the_press() {
        let (heard, held) = ear(63);
        held.hear(&modifier(63, 1 << 23, 1.));
        drop(held);
        assert_eq!(heard.take(), [Down, Up]);
        let (heard, on_press) = self::heard();
        let held = ButtonEar::new(Button::new(3, CGEventFlags(0)).unwrap(), on_press);
        held.hear(&button(3, true, 0));
        drop(held);
        assert_eq!(heard.take(), [Down, Up]);
    }

    #[test]
    fn a_click_is_taken_only_with_the_chosen_button_and_its_modifiers() {
        let told = Arc::new(std::sync::Mutex::new(Vec::new()));
        let list = told.clone();
        let tell = Box::new(move |number, is_down, _: CGEventFlags| list.lock().unwrap().push((number, is_down)));
        let reach = Arc::new(Reach { is_on: AtomicBool::new(true), tell });
        let button = Button::new(3, CGEventFlags(OPTION)).unwrap();
        let state = Tapped { click: Cell::new(Click { button, is_down: false }), reach: reach.clone() };
        // What macOS would call, with events that it never sees.
        let is_taken = |number, is_down, flags| {
            let event = click(number, is_down, flags);
            let this = std::ptr::from_ref(&state).cast_mut().cast();
            // SAFETY: both live until the end of the test, and a tap never looks at its first argument.
            unsafe {
                tapped(std::ptr::null_mut(), CGEvent::r#type(Some(&event)), NonNull::from(&*event), this).is_null()
            }
        };
        for (number, flags) in [(0, 0), (0, OPTION), (2, OPTION), (4, OPTION), (3, 0), (3, OPTION | SHIFT)] {
            assert!(!is_taken(number, true, flags) && !is_taken(number, false, flags), "{number} with {flags:x}");
        }
        assert_eq!(*told.lock().unwrap(), []);
        assert!(is_taken(3, true, OPTION));
        assert!(!is_taken(4, true, OPTION), "another button meanwhile");
        assert!(is_taken(3, false, 0), "the modifier came up first");
        assert_eq!(*told.lock().unwrap(), [(3, true), (3, false)]);
        reach.is_on.store(false, Ordering::Relaxed);
        assert!(!is_taken(3, true, OPTION), "somebody chose another key");
    }

    #[test]
    fn macos_says_when_a_tap_is_off_and_nothing_is_taken() {
        let reach = Arc::new(Reach { is_on: AtomicBool::new(true), tell: Box::new(|_, _, _| panic!("no click")) });
        let button = Button::new(3, CGEventFlags(0)).unwrap();
        let state = Tapped { click: Cell::new(Click { button, is_down: false }), reach };
        for news in [CGEventType::TapDisabledByTimeout, CGEventType::TapDisabledByUserInput] {
            assert!(!state.takes(news, &click(3, true, 0)));
        }
    }
}
