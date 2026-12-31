//! The keys that Steno hears in every app: key combinations that nobody else gets then, and one key to hold. Combinations
//! need no permission.
use crate::{
    Error,
    event::{Hears, Monitors},
    hold::{self, ButtonEar, HoldPress, ModifierEar, OnHold},
    key::{Button, HoldKey, Shortcut},
    record::{Owner, Recorder, Recording},
};
use objc2::MainThreadMarker;
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ffi::c_void,
    ptr::NonNull,
    rc::{Rc, Weak},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Down,
    Up,
}

/// The keys that are on. Make one for the whole app. They go off when it is dropped.
pub struct Shortcuts(Rc<Inside>);

pub(crate) struct Inside {
    system: Box<dyn System>,
    on_press: Box<dyn Fn(Shortcut, Press)>,
    on: RefCell<HashSet<Shortcut>>,
    down: RefCell<HashSet<Shortcut>>,
    /// Those that are only on now and then.
    lent: RefCell<HashSet<Shortcut>>,
    held: RefCell<Option<Held>>,
    /// Somebody chooses a key, so none of them does what it usually does.
    is_paused: Cell<bool>,
}

struct Held {
    key: HoldKey,
    on_press: OnHold,
    /// Hears the key while it is there. A combination is heard as a shortcut.
    ear: Option<Box<dyn Any>>,
}

/// What macOS does for this. A test brings its own, because a real one would take keys away from whoever works at this Mac.
pub(crate) trait System {
    /// Nobody else gets this combination any more.
    fn register(&self, shortcut: Shortcut) -> Result<(), Error>;
    fn unregister(&self, shortcut: Shortcut);
    /// Whether macOS uses it for something of its own.
    fn is_macos(&self, shortcut: Shortcut) -> bool;
    /// While Steno is in front, no combination does anything in macOS or in another app.
    fn silence(&self, is_silent: bool);
    fn hear_modifier(&self, ear: &Rc<ModifierEar>) -> Box<dyn Any>;
    fn hear_button(&self, ear: &Rc<ButtonEar>) -> Box<dyn Any>;
    fn hear_window(&self, ear: Weak<dyn Hears>) -> Box<dyn Any>;
}

impl Shortcuts {
    /// Every press gives one `Down` and one `Up`, however long it lasts.
    pub fn new(on_press: impl Fn(Shortcut, Press) + 'static, mtm: MainThreadMarker) -> Self {
        Self::with(|inside| Box::new(Carbon::new(inside, mtm)), on_press)
    }

    pub(crate) fn with(
        system: impl FnOnce(Weak<Inside>) -> Box<dyn System>,
        on_press: impl Fn(Shortcut, Press) + 'static,
    ) -> Self {
        Self(Rc::new_cyclic(|this| Inside {
            system: system(this.clone()),
            on_press: Box::new(on_press),
            on: RefCell::default(),
            down: RefCell::default(),
            lent: RefCell::default(),
            held: RefCell::default(),
            is_paused: Cell::default(),
        }))
    }

    pub fn turn_on(&self, shortcut: Shortcut) -> Result<(), Error> {
        self.0.turn_on(shortcut)
    }

    /// Turns on a shortcut that goes on and off all the time. A press that macOS took right before it went off still
    /// comes, as a `Down` alone, because nobody else would get it any more.
    pub(crate) fn lend(&self, shortcut: Shortcut) -> Result<(), Error> {
        self.0.lent.borrow_mut().insert(shortcut);
        self.turn_on(shortcut)
    }

    /// macOS no longer reports the release after this. So when the shortcut is held, its `Up` comes now, and whatever
    /// it started also ends.
    pub fn turn_off(&self, shortcut: Shortcut) {
        self.0.turn_off(shortcut);
    }

    /// Hears this key from now on, and no longer the one before. A press that is going on ends now.
    pub fn hold(&self, key: HoldKey, on_press: impl Fn(HoldPress) + 'static) -> Result<(), Error> {
        self.let_go();
        self.0.held.replace(Some(Held { key, on_press: Rc::new(on_press), ear: None }));
        if let HoldKey::Keys(shortcut) = key {
            return self.turn_on(shortcut);
        }
        self.0.listen();
        Ok(())
    }

    /// Nothing is there to hold any more.
    pub fn let_go(&self) {
        let key = self.0.held.borrow().as_ref().map(|held| held.key);
        if let Some(HoldKey::Keys(shortcut)) = key {
            self.turn_off(shortcut);
        }
        // Its ear can still tell that the press ended, so nobody holds on to this meanwhile.
        let held = self.0.held.take();
        drop(held);
    }

    /// Waits for a key that somebody chooses, in Steno's own window. All other keys of Steno are off until the answer of this
    /// is dropped. `own` are those that Steno needs for something else.
    pub fn record(&self, own: &[Shortcut], on_end: impl FnOnce(crate::Recorded) + 'static) -> Recording {
        self.0.pause();
        let mut own = own.to_vec();
        own.push(Shortcut::paste());
        let inside = self.0.clone();
        let recorder = Rc::new(Recorder::new(move |shortcut| inside.owner(shortcut, &own), on_end));
        let ear: Weak<dyn Hears> = Rc::downgrade(&recorder) as Weak<dyn Hears>;
        Recording::new(self.0.system.hear_window(ear), recorder, self.0.clone())
    }
}

impl Inside {
    fn turn_on(&self, shortcut: Shortcut) -> Result<(), Error> {
        if !self.is_paused.get() && !self.on.borrow().contains(&shortcut) {
            self.system.register(shortcut)?;
        }
        self.on.borrow_mut().insert(shortcut);
        Ok(())
    }

    fn turn_off(&self, shortcut: Shortcut) {
        if self.on.borrow_mut().remove(&shortcut) && !self.is_paused.get() {
            self.system.unregister(shortcut);
        }
        self.release(shortcut);
    }

    fn release(&self, shortcut: Shortcut) {
        let was_down = self.down.borrow_mut().remove(&shortcut);
        if was_down {
            self.tell(shortcut, Press::Up);
        }
    }

    fn tell(&self, shortcut: Shortcut, press: Press) {
        let held = self.held.borrow();
        let on_hold =
            held.as_ref().filter(|held| held.key == HoldKey::Keys(shortcut)).map(|held| held.on_press.clone());
        // Whoever hears it may turn keys on and off.
        drop(held);
        match on_hold {
            Some(on_hold) => on_hold(press.into()),
            None => (self.on_press)(shortcut, press),
        }
    }

    /// macOS tells about a press or a release. Says whether it was for Steno.
    fn hear(&self, shortcut: Shortcut, press: Press) -> bool {
        if self.is_paused.get() {
            return false;
        }
        if !self.on.borrow().contains(&shortcut) {
            let is_late = press == Press::Down && self.lent.borrow().contains(&shortcut);
            if is_late {
                (self.on_press)(shortcut, press);
            }
            return is_late;
        }
        match press {
            Press::Down => {
                let is_new = self.down.borrow_mut().insert(shortcut);
                if is_new {
                    self.tell(shortcut, press);
                }
            }
            Press::Up => self.release(shortcut),
        }
        true
    }

    /// Hears a held key that is no combination.
    fn listen(&self) {
        let mut held = self.held.borrow_mut();
        let Some(held) = held.as_mut().filter(|_| !self.is_paused.get()) else { return };
        held.ear = match held.key {
            HoldKey::Alone(modifier) => {
                let ear = ModifierEar::new(modifier, held.on_press.clone());
                Some(Box::new((self.system.hear_modifier(&ear), ear)))
            }
            HoldKey::Button(button) => Some(self.button(button, held.on_press.clone())),
            HoldKey::Keys(_) => None,
        };
    }

    fn button(&self, button: Button, on_press: OnHold) -> Box<dyn Any> {
        let ear = ButtonEar::new(button, on_press);
        Box::new((self.system.hear_button(&ear), ear))
    }

    fn pause(&self) {
        if self.is_paused.replace(true) {
            return;
        }
        let on: Vec<_> = self.on.borrow().iter().copied().collect();
        for shortcut in on {
            self.system.unregister(shortcut);
            self.release(shortcut);
        }
        let ear = self.held.borrow_mut().as_mut().and_then(|held| held.ear.take());
        drop(ear);
        self.system.silence(true);
    }

    pub(crate) fn go_on(&self) {
        self.system.silence(false);
        self.is_paused.set(false);
        let on: Vec<_> = self.on.borrow().iter().copied().collect();
        for shortcut in on {
            // Another app can have taken it meanwhile. Then it is as if it did so before Steno started.
            if self.system.register(shortcut).is_err() {
                self.on.borrow_mut().remove(&shortcut);
            }
        }
        self.listen();
    }

    /// Who already has this one. Steno's own keys are off while somebody asks.
    fn owner(&self, shortcut: Shortcut, own: &[Shortcut]) -> Option<Owner> {
        if own.contains(&shortcut) {
            return Some(Owner::Steno);
        }
        if self.system.is_macos(shortcut) {
            return Some(Owner::MacOs);
        }
        let is_free = self.system.register(shortcut).is_ok();
        if is_free {
            self.system.unregister(shortcut);
        }
        (!is_free).then_some(Owner::AnotherApp)
    }
}

/// The shortcuts of macOS, in its oldest part.
struct Carbon {
    handler: *mut c_void,
    context: *mut Weak<Inside>,
    registered: RefCell<HashMap<Shortcut, *mut c_void>>,
    /// macOS gives this for the wish to be silent.
    silence: Cell<*mut c_void>,
    mtm: MainThreadMarker,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventType {
    class: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
        count: usize,
        types: *const EventType,
        context: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn RemoveEventHandler(handler: *mut c_void) -> i32;
    fn GetEventKind(event: *mut c_void) -> u32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        kind: u32,
        out_kind: *mut u32,
        size: usize,
        out_size: *mut usize,
        out: *mut HotKeyId,
    ) -> i32;
    fn RegisterEventHotKey(
        key: u32,
        modifiers: u32,
        id: HotKeyId,
        target: *mut c_void,
        options: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(hot_key: *mut c_void) -> i32;
    fn CopySymbolicHotKeys(out: *mut *mut CFArray) -> i32;
    fn PushSymbolicHotKeyMode(options: u32) -> *mut c_void;
    fn PopSymbolicHotKeyMode(token: *mut c_void);
}

const SIGNATURE: u32 = u32::from_be_bytes(*b"sten");
const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const PRESSED: u32 = 5;
const RELEASED: u32 = 6;
/// Registering fails when another app has the same combination, instead of both getting it.
const EXCLUSIVE: u32 = 1;
const EXISTS: i32 = -9878;
const NOT_HANDLED: i32 = -9874;
/// Zoom and the other combinations of Accessibility still work.
const SILENT: u32 = 2;

impl Carbon {
    fn new(inside: Weak<Inside>, mtm: MainThreadMarker) -> Self {
        let context = Box::into_raw(Box::new(inside));
        let types = [PRESSED, RELEASED].map(|kind| EventType { class: KEYBOARD, kind });
        let mut handler = std::ptr::null_mut();
        // SAFETY: `context` lives until `drop` has removed the handler, and `heard` has the type that Carbon asks for.
        unsafe {
            let target = GetApplicationEventTarget();
            InstallEventHandler(target, heard, types.len(), types.as_ptr(), context.cast(), &mut handler)
        };
        let silence = Cell::new(std::ptr::null_mut());
        Self { handler, context, registered: RefCell::default(), silence, mtm }
    }
}

unsafe extern "C" fn heard(_: *mut c_void, event: *mut c_void, context: *mut c_void) -> i32 {
    let (name, kind) = (u32::from_be_bytes(*b"----"), u32::from_be_bytes(*b"hkid"));
    let (mut key, nothing, none) = (HotKeyId::default(), std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: Carbon gives a living event, `key` has the size that we say, and `context` is the one from `new`.
    let (error, press, inside) = unsafe {
        let error = GetEventParameter(event, name, kind, nothing, size_of::<HotKeyId>(), none, &mut key);
        let press = if GetEventKind(event) == PRESSED { Press::Down } else { Press::Up };
        (error, press, (*context.cast::<Weak<Inside>>()).upgrade())
    };
    let shortcut = Shortcut::from_carbon(key.id).filter(|_| error == 0 && key.signature == SIGNATURE);
    let is_ours = inside.zip(shortcut).is_some_and(|(inside, shortcut)| inside.hear(shortcut, press));
    if is_ours { 0 } else { NOT_HANDLED }
}

impl System for Carbon {
    fn register(&self, shortcut: Shortcut) -> Result<(), Error> {
        let id = HotKeyId { signature: SIGNATURE, id: shortcut.carbon() };
        let (key, modifiers) = (id.id & 0xff, id.id & !0xff);
        let mut registered = std::ptr::null_mut();
        // SAFETY: `registered` lives until the answer is there.
        let code =
            unsafe { RegisterEventHotKey(key, modifiers, id, GetApplicationEventTarget(), EXCLUSIVE, &mut registered) };
        match code {
            0 => drop(self.registered.borrow_mut().insert(shortcut, registered)),
            EXISTS => return Err(Error::ShortcutTaken),
            code => return Err(Error::Os { doing: "listen for a shortcut", code }),
        }
        Ok(())
    }

    fn unregister(&self, shortcut: Shortcut) {
        if let Some(registered) = self.registered.borrow_mut().remove(&shortcut) {
            // SAFETY: it comes from `register`, and is used once.
            unsafe { UnregisterEventHotKey(registered) };
        }
    }

    fn is_macos(&self, shortcut: Shortcut) -> bool {
        in_use_by_macos().any(|used| used == shortcut)
    }

    /// macOS only does this for an app that may control others. Without that, a combination that is in use goes to whoever has
    /// it, and Steno goes on waiting.
    fn silence(&self, is_silent: bool) {
        // SAFETY: a wish without anything else, and its own token, once.
        unsafe {
            let last =
                self.silence.replace(if is_silent { PushSymbolicHotKeyMode(SILENT) } else { std::ptr::null_mut() });
            if !last.is_null() {
                PopSymbolicHotKeyMode(last);
            }
        }
    }

    fn hear_modifier(&self, ear: &Rc<ModifierEar>) -> Box<dyn Any> {
        hold::listen_to_modifier(ear)
    }

    fn hear_button(&self, ear: &Rc<ButtonEar>) -> Box<dyn Any> {
        hold::listen_to_button(ear, self.mtm)
    }

    fn hear_window(&self, ear: Weak<dyn Hears>) -> Box<dyn Any> {
        Box::new(Monitors::here(ear))
    }
}

impl Drop for Carbon {
    fn drop(&mut self) {
        self.silence(false);
        let registered: Vec<_> = self.registered.borrow().keys().copied().collect();
        registered.into_iter().for_each(|shortcut| self.unregister(shortcut));
        // SAFETY: both come from `new`, and nothing calls `heard` after the handler is gone.
        unsafe {
            if !self.handler.is_null() {
                RemoveEventHandler(self.handler);
            }
            drop(Box::from_raw(self.context));
        }
    }
}

/// The combinations that are on in Keyboard Shortcuts of System Settings, and those that macOS always has.
fn in_use_by_macos() -> impl Iterator<Item = Shortcut> {
    let mut all = std::ptr::null_mut();
    // SAFETY: `all` lives until the answer is there. The list is ours after that, and it holds dictionaries with texts as keys.
    let all = unsafe {
        CopySymbolicHotKeys(&mut all);
        NonNull::new(all).map(|all| CFRetained::from_raw(all.cast::<CFArray<CFDictionary<CFString, CFType>>>()))
    };
    let read = |one: CFRetained<CFDictionary<CFString, CFType>>| {
        let get = |name: &'static str| one.get(&CFString::from_static_str(name));
        let number = |name| get(name)?.downcast_ref::<CFNumber>()?.as_i32()?.try_into().ok();
        let is_on = get("kHISymbolicHotKeyEnabled")?.downcast_ref::<CFBoolean>()?.as_bool();
        let (key, modifiers): (u32, u32) = (number("kHISymbolicHotKeyCode")?, number("kHISymbolicHotKeyModifiers")?);
        // One without a key has 65535 there.
        Shortcut::from_carbon(key | modifiers).filter(|_| is_on && key < 0x80)
    };
    let all: Vec<_> = all.iter().flat_map(|all| all.iter()).filter_map(read).collect();
    all.into_iter()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Recorded, WrongKey, event::made_up};
    use objc2::rc::Retained;
    use objc2_app_kit::NSEvent;

    const FN: u64 = 1 << 23;
    const COMMAND: u64 = 1 << 20;
    const OPTION: u64 = 1 << 19;
    const CONTROL: u64 = 1 << 18;

    /// A Mac without a keyboard.
    #[derive(Default)]
    struct MadeUp {
        on: RefCell<HashSet<Shortcut>>,
        taken: RefCell<HashSet<Shortcut>>,
        ears: RefCell<Vec<Weak<dyn Hears>>>,
        window: RefCell<Option<Weak<dyn Hears>>>,
        is_silent: Cell<bool>,
    }

    impl System for Rc<MadeUp> {
        fn register(&self, shortcut: Shortcut) -> Result<(), Error> {
            let is_free = !self.taken.borrow().contains(&shortcut) && self.on.borrow_mut().insert(shortcut);
            if is_free { Ok(()) } else { Err(Error::ShortcutTaken) }
        }

        fn unregister(&self, shortcut: Shortcut) {
            assert!(self.on.borrow_mut().remove(&shortcut), "{shortcut} wasn't on");
        }

        fn is_macos(&self, shortcut: Shortcut) -> bool {
            shortcut == key("meta+Space")
        }

        fn silence(&self, is_silent: bool) {
            self.is_silent.set(is_silent);
        }

        fn hear_modifier(&self, ear: &Rc<ModifierEar>) -> Box<dyn Any> {
            self.ears.borrow_mut().push(Rc::downgrade(ear) as Weak<dyn Hears>);
            Box::new(())
        }

        fn hear_button(&self, ear: &Rc<ButtonEar>) -> Box<dyn Any> {
            self.ears.borrow_mut().push(Rc::downgrade(ear) as Weak<dyn Hears>);
            Box::new(())
        }

        fn hear_window(&self, ear: Weak<dyn Hears>) -> Box<dyn Any> {
            self.window.replace(Some(ear));
            Box::new(())
        }
    }

    fn key(text: &str) -> Shortcut {
        text.parse().unwrap()
    }

    type List<T> = Rc<RefCell<Vec<T>>>;

    struct Desk {
        system: Rc<MadeUp>,
        shortcuts: Shortcuts,
        /// What the key to hold said.
        held: List<HoldPress>,
        /// The other shortcuts.
        others: List<(String, Press)>,
        recorded: List<Recorded>,
    }

    impl Desk {
        fn new() -> Self {
            let (system, others) = (Rc::<MadeUp>::default(), List::default());
            let (for_shortcuts, list) = (system.clone(), others.clone());
            let on_press = move |shortcut: Shortcut, press| list.borrow_mut().push((shortcut.to_string(), press));
            let shortcuts = Shortcuts::with(|_| Box::new(for_shortcuts), on_press);
            Self { system, shortcuts, held: List::default(), others, recorded: List::default() }
        }

        fn hold(&self, key: HoldKey) -> Result<(), Error> {
            let list = self.held.clone();
            self.shortcuts.hold(key, move |press| list.borrow_mut().push(press))
        }

        fn record(&self) -> Recording {
            let list = self.recorded.clone();
            self.shortcuts.record(&[key("alt+Tab")], move |recorded| list.borrow_mut().push(recorded))
        }

        /// A finger does this. Whoever has a right to hear it, does.
        fn feel(&self, events: &[Retained<NSEvent>]) {
            for event in events {
                if let Some(window) = self.system.window.borrow().as_ref().and_then(Weak::upgrade) {
                    window.hear(event);
                }
                let ears: Vec<_> = self.system.ears.borrow().iter().filter_map(Weak::upgrade).collect();
                assert!(ears.iter().all(|ear| !ear.hear(event)), "a held key never goes missing in the window");
                let is_key = |kind| event.r#type() == kind;
                for (kind, press) in
                    [(objc2_app_kit::NSEventType::KeyDown, Press::Down), (objc2_app_kit::NSEventType::KeyUp, Press::Up)]
                {
                    let flags = objc2_core_graphics::CGEventFlags(event.modifierFlags().0 as u64);
                    if is_key(kind)
                        && let Some(shortcut) = Shortcut::new(event.keyCode(), flags)
                    {
                        let is_on = self.system.on.borrow().contains(&shortcut);
                        assert!(!is_on || self.shortcuts.0.hear(shortcut, press));
                    }
                }
            }
        }
    }

    /// Presses and releases these: modifiers by number and flag, and then a key or a button.
    fn press(
        modifiers: &[(u16, u64)],
        last: Option<Retained<NSEvent>>,
        up: Option<Retained<NSEvent>>,
    ) -> [Vec<Retained<NSEvent>>; 2] {
        let mut flags = 0;
        let mut down: Vec<_> = modifiers
            .iter()
            .map(|(key, flag)| {
                flags |= flag;
                made_up::modifier(*key, flags, 1.)
            })
            .collect();
        down.extend(last);
        let mut ups: Vec<_> = up.into_iter().collect();
        ups.extend(modifiers.iter().rev().map(|(key, flag)| {
            flags &= !flag;
            made_up::modifier(*key, flags, 3.)
        }));
        [down, ups]
    }

    fn with_key(modifiers: &[(u16, u64)], key: u16) -> [Vec<Retained<NSEvent>>; 2] {
        let flags = modifiers.iter().fold(0, |all, (_, flag)| all | flag);
        press(modifiers, Some(made_up::key(key, true, flags, 1.1)), Some(made_up::key(key, false, flags, 2.9)))
    }

    fn with_button(modifiers: &[(u16, u64)], number: u8) -> [Vec<Retained<NSEvent>>; 2] {
        let flags = modifiers.iter().fold(0, |all, (_, flag)| all | flag);
        press(modifiers, Some(made_up::button(number, true, flags)), Some(made_up::button(number, false, flags)))
    }

    #[test]
    fn every_kind_of_key_is_chosen_kept_and_held() {
        let kinds = [
            ("Globe", press(&[(63, FN)], None, None)),
            ("right-meta", press(&[(54, COMMAND | 0x10)], None, None)),
            ("left-alt", press(&[(58, OPTION | 0x20)], None, None)),
            ("F13", with_key(&[], 105)),
            // Whoever has F5 as the brightness holds Fn for it.
            ("F5", with_key(&[(63, FN)], 96)),
            ("alt+Space", with_key(&[(58, OPTION | 0x20)], 49)),
            ("control+meta+KeyD", with_key(&[(59, CONTROL | 1), (55, COMMAND | 8)], 2)),
            ("fn+KeyE", with_key(&[(63, FN)], 14)),
            ("mouse-3", with_button(&[], 3)),
            ("alt+mouse-2", with_button(&[(61, OPTION | 0x40)], 2)),
        ];
        for (saved, [down, up]) in kinds {
            let desk = Desk::new();
            let recording = desk.record();
            desk.feel(&down);
            assert_eq!(*desk.recorded.borrow(), [], "{saved}: the finger is still on it");
            desk.feel(&up);
            let [Some(Ok(chosen))] = desk.recorded.take()[..] else { panic!("{saved}") };
            drop(recording);
            assert_eq!(chosen.to_string(), saved);
            // After a restart.
            desk.hold(saved.parse().unwrap()).unwrap();
            desk.feel(&down);
            assert_eq!(desk.held.take(), [HoldPress::Down], "{saved}");
            desk.feel(&up);
            assert_eq!(desk.held.take(), [HoldPress::Up], "{saved}");
            desk.shortcuts.let_go();
            desk.feel(&down);
            desk.feel(&up);
            assert_eq!((desk.held.take(), desk.others.take()), (vec![], vec![]), "{saved}");
        }
    }

    #[test]
    fn while_somebody_chooses_no_key_of_steno_does_anything() {
        for held in ["Globe", "alt+Space", "mouse-3"] {
            let desk = Desk::new();
            desk.hold(held.parse().unwrap()).unwrap();
            for shortcut in ["Tab", "alt+Tab"] {
                desk.shortcuts.lend(key(shortcut)).unwrap();
            }
            desk.shortcuts.turn_on(Shortcut::ESCAPE).unwrap();
            let all = || {
                for [down, up] in [
                    press(&[(63, FN)], None, None),
                    with_key(&[(58, OPTION | 0x20)], 49),
                    with_button(&[], 3),
                    with_key(&[], 48),
                    with_key(&[(58, OPTION | 0x20)], 48),
                    with_key(&[], 53),
                ] {
                    desk.feel(&down);
                    desk.feel(&up);
                }
            };
            all();
            assert_eq!((desk.held.take().len(), desk.others.take().len()), (2, 6), "{held}");
            let recording = desk.record();
            assert!(desk.system.is_silent.get() && desk.system.on.borrow().is_empty());
            all();
            assert!(!desk.shortcuts.0.hear(key("Tab"), Press::Down), "one that macOS sent right before");
            // The app goes on meanwhile: a suggestion comes, a dictation ends, and the owner turns Talk on.
            desk.shortcuts.turn_off(Shortcut::ESCAPE);
            desk.shortcuts.turn_off(key("Tab"));
            desk.shortcuts.lend(key("Tab")).unwrap();
            desk.hold(held.parse().unwrap()).unwrap();
            assert!(desk.system.on.borrow().is_empty());
            all();
            assert_eq!((desk.held.take(), desk.others.take()), (vec![], vec![]), "{held}");
            drop(recording);
            assert!(!desk.system.is_silent.get());
            all();
            assert_eq!((desk.held.take().len(), desk.others.take().len()), (2, 4), "{held}: they are back");
        }
    }

    #[test]
    fn a_dictation_ends_when_somebody_chooses_a_key() {
        for (held, [down, _]) in [
            ("right-meta", press(&[(54, COMMAND | 0x10)], None, None)),
            ("alt+Space", with_key(&[(58, OPTION | 0x20)], 49)),
            ("mouse-3", with_button(&[], 3)),
        ] {
            let desk = Desk::new();
            desk.hold(held.parse().unwrap()).unwrap();
            desk.feel(&down);
            let _recording = desk.record();
            assert_eq!(desk.held.take(), [HoldPress::Down, HoldPress::Up], "{held}");
        }
    }

    #[test]
    fn a_key_that_cant_be_it_says_why() {
        let taken = |text: &str, owner| Some(Err(WrongKey::Taken(key(text), owner)));
        let caps_lock = [vec![made_up::modifier(57, 1 << 16, 1.)], vec![]];
        let known = [
            (with_key(&[], 53), None),
            (with_key(&[], 0), Some(Err(WrongKey::NeedsModifier(key("KeyA"))))),
            (with_key(&[(56, 1 << 17)], 0), Some(Err(WrongKey::NeedsModifier(key("shift+KeyA"))))),
            (with_key(&[(63, FN)], 123), Some(Err(WrongKey::NeedsModifier(key("ArrowLeft"))))),
            (caps_lock, Some(Err(WrongKey::CapsLock))),
            (with_key(&[(55, COMMAND | 8)], 49), taken("meta+Space", Owner::MacOs)),
            (with_key(&[(58, OPTION | 0x20)], 48), taken("alt+Tab", Owner::Steno)),
            (with_key(&[(55, COMMAND | 8)], 9), taken("meta+KeyV", Owner::Steno)),
            (with_key(&[(59, CONTROL | 1)], 49), taken("control+Space", Owner::AnotherApp)),
        ];
        for ([down, up], answer) in known {
            let desk = Desk::new();
            desk.system.taken.borrow_mut().insert(key("control+Space"));
            desk.hold(HoldKey::GLOBE).unwrap();
            let recording = desk.record();
            desk.feel(&down);
            desk.feel(&up);
            assert_eq!(desk.recorded.take(), [answer]);
            assert!(desk.system.on.borrow().is_empty(), "nothing stays of the question");
            drop(recording);
            let [down, _] = press(&[(63, FN)], None, None);
            desk.feel(&down);
            assert_eq!(desk.held.take(), [HoldPress::Down], "the old key works again");
        }
    }

    #[test]
    fn two_modifiers_and_the_click_that_started_it_choose_nothing() {
        let desk = Desk::new();
        let _recording = desk.record();
        // Return is still down, because that opened it.
        desk.feel(&[made_up::key(36, false, 0, 0.5)]);
        let [down, up] = press(&[(59, CONTROL | 1), (58, OPTION | 0x20)], None, None);
        desk.feel(&down);
        desk.feel(&up);
        desk.feel(&[made_up::button(0, true, 0), made_up::button(0, false, 0)]);
        assert_eq!(*desk.recorded.borrow(), []);
        // It still waits, and answers once.
        for _ in 0..2 {
            let [down, up] = with_key(&[], 105);
            desk.feel(&down);
            desk.feel(&up);
        }
        assert_eq!(desk.recorded.take(), [Some(Ok("F13".parse().unwrap()))]);
    }

    #[test]
    fn a_combination_that_another_app_has_is_known_at_once() {
        let desk = Desk::new();
        desk.system.taken.borrow_mut().insert(key("alt+Space"));
        assert_eq!(desk.hold("alt+Space".parse().unwrap()), Err(Error::ShortcutTaken));
        assert_eq!(desk.hold(HoldKey::GLOBE), Ok(()));
    }

    #[test]
    fn a_press_that_macos_took_right_before_the_end_still_comes() {
        let desk = Desk::new();
        desk.shortcuts.lend(key("Tab")).unwrap();
        desk.shortcuts.turn_on(Shortcut::ESCAPE).unwrap();
        for shortcut in [key("Tab"), Shortcut::ESCAPE] {
            desk.shortcuts.turn_off(shortcut);
            desk.shortcuts.0.hear(shortcut, Press::Down);
            desk.shortcuts.0.hear(shortcut, Press::Up);
        }
        assert_eq!(desk.others.take(), [("Tab".to_owned(), Press::Down)]);
    }

    #[test]
    fn macos_still_tells_which_combinations_it_uses() {
        let all: Vec<_> = in_use_by_macos().collect();
        // Nobody can turn this one off.
        assert!(all.contains(&key("meta+Tab")), "{} combinations", all.len());
    }
}
