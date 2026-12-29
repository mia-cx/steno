//! Key combinations that work in every app and report press and release. They need no permission.
use crate::Error;
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use objc2::MainThreadMarker;
use objc2_core_graphics::CGEventFlags;
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    fmt,
    str::FromStr,
    sync::{Arc, Mutex},
};

/// A key combination, written as `alt+space`, `control+shift+KeyD` or `escape`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut(HotKey);

impl FromStr for Shortcut {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        text.parse()
            .map(Self)
            .map_err(|error: global_hotkey::hotkey::HotKeyParseError| Error::BadShortcut(error.to_string()))
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Shortcut {
    /// Presses it for the app in front. Steno must not have it at that moment, or it gets its own key.
    pub(crate) fn type_it(self) {
        let pairs = [
            (Modifiers::SHIFT, CGEventFlags::MaskShift),
            (Modifiers::CONTROL, CGEventFlags::MaskControl),
            (Modifiers::ALT, CGEventFlags::MaskAlternate),
            (Modifiers::META, CGEventFlags::MaskCommand),
        ];
        let held = pairs.iter().filter(|(modifier, _)| self.0.mods.contains(*modifier));
        let flags = held.fold(CGEventFlags(0), |flags, (_, flag)| flags | *flag);
        if let Some(key) = self.key_code() {
            crate::keys::type_key(key, flags);
        }
    }

    /// The number that macOS has for the key. The shortcut library has the same list and keeps it to itself.
    fn key_code(self) -> Option<u16> {
        use Code::*;
        /// Runs of keys, each from its first number on.
        const KEYS: [(u16, &[Code]); 16] = [
            (0, &[KeyA, KeyS, KeyD, KeyF, KeyH, KeyG, KeyZ, KeyX, KeyC, KeyV, IntlBackslash, KeyB, KeyQ, KeyW, KeyE]),
            (15, &[KeyR, KeyY, KeyT, Digit1, Digit2, Digit3, Digit4, Digit6, Digit5, Equal, Digit9, Digit7, Minus]),
            (28, &[Digit8, Digit0, BracketRight, KeyO, KeyU, BracketLeft, KeyI, KeyP, Enter, KeyL, KeyJ, Quote, KeyK]),
            (41, &[Semicolon, Backslash, Comma, Slash, KeyN, KeyM, Period, Tab, Space, Backquote, Backspace]),
            (53, &[Escape]),
            (64, &[F17, NumpadDecimal]),
            (67, &[NumpadMultiply]),
            (69, &[NumpadAdd, PrintScreen, NumLock]),
            (75, &[NumpadDivide, NumpadEnter]),
            (78, &[NumpadSubtract, F18, F19, NumpadEqual, Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5]),
            (
                88,
                &[Numpad6, Numpad7, F20, Numpad8, Numpad9, IntlYen, IntlRo, NumpadComma, F5, F6, F7, F3, F8, F9, Lang2],
            ),
            (103, &[F11, Lang1, F13, F16, F14]),
            (109, &[F10]),
            (111, &[F12]),
            (
                113,
                &[
                    F15, Help, Home, PageUp, Delete, F4, End, F2, PageDown, F1, ArrowLeft, ArrowRight, ArrowDown,
                    ArrowUp,
                ],
            ),
            (114, &[Insert]),
        ];
        let find =
            |(first, keys): &(u16, &[Code])| Some(first + keys.iter().position(|key| *key == self.0.key)? as u16);
        KEYS.iter().find_map(find)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Down,
    Up,
}

type OnPress = Arc<dyn Fn(Shortcut, Press) + Send + Sync>;

/// The shortcuts that are on. Make one for the whole app, on the main thread. They go off when it is dropped.
pub struct Shortcuts {
    _late: Late,
    manager: GlobalHotKeyManager,
    state: Arc<Mutex<State>>,
    on_press: OnPress,
}

#[derive(Default)]
struct State {
    on: HashSet<Shortcut>,
    down: HashSet<Shortcut>,
    /// Those that are only on now and then, by the number that macOS uses for them.
    lent: HashMap<u32, Shortcut>,
}

/// Hears a press that macOS took for a shortcut right before that was turned off. Nobody else would get it any more.
struct Late {
    handler: *mut c_void,
    context: *mut (Arc<Mutex<State>>, OnPress),
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventType {
    class: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Default)]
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
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        kind: u32,
        out_kind: *mut u32,
        size: usize,
        out_size: *mut usize,
        out: *mut HotKeyId,
    ) -> i32;
}

/// The names of the shortcut library's keys start with this.
const SIGNATURE: u32 = u32::from_be_bytes(*b"htrs");
const NOT_HANDLED: i32 = -9874;

impl Late {
    /// Has to come before the shortcut library's own handler. macOS asks the last one first, and that one passes on what
    /// it doesn't know.
    fn new(state: Arc<Mutex<State>>, on_press: OnPress, _: MainThreadMarker) -> Self {
        let context = Box::into_raw(Box::new((state, on_press)));
        let pressed = EventType { class: u32::from_be_bytes(*b"keyb"), kind: 5 };
        let mut handler = std::ptr::null_mut();
        // SAFETY: `context` lives until `drop` has removed the handler, and `late` has the type that Carbon asks for.
        // When it fails, late presses get lost, and nothing else.
        unsafe { InstallEventHandler(GetApplicationEventTarget(), late, 1, &pressed, context.cast(), &mut handler) };
        Self { handler, context }
    }
}

impl Drop for Late {
    fn drop(&mut self) {
        // SAFETY: both come from `new`, and nothing calls `late` after the handler is gone.
        unsafe {
            if !self.handler.is_null() {
                RemoveEventHandler(self.handler);
            }
            drop(Box::from_raw(self.context));
        }
    }
}

unsafe extern "C" fn late(_: *mut c_void, event: *mut c_void, context: *mut c_void) -> i32 {
    let (name, kind) = (u32::from_be_bytes(*b"----"), u32::from_be_bytes(*b"hkid"));
    let (mut key, nothing, none) = (HotKeyId::default(), std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: Carbon gives a living event, `key` has the size that we say, and `context` is the one from `new`.
    let (error, (state, on_press)) = unsafe {
        let error = GetEventParameter(event, name, kind, nothing, size_of::<HotKeyId>(), none, &mut key);
        (error, &*context.cast::<(Arc<Mutex<State>>, OnPress)>())
    };
    let is_ours = error == 0 && key.signature == SIGNATURE;
    let lent = state.lock().expect("no panic inside").lent.get(&key.id).copied();
    let Some(shortcut) = lent.filter(|_| is_ours) else { return NOT_HANDLED };
    on_press(shortcut, Press::Down);
    0
}

impl Shortcuts {
    /// Every press gives one `Down` and one `Up`, however long it lasts. The callback runs on the main thread.
    pub fn new(
        on_press: impl Fn(Shortcut, Press) + Send + Sync + 'static,
        mtm: MainThreadMarker,
    ) -> Result<Self, Error> {
        let (state, on_press): (Arc<Mutex<State>>, OnPress) = (Arc::default(), Arc::new(on_press));
        let late = Late::new(state.clone(), on_press.clone(), mtm);
        let manager = GlobalHotKeyManager::new().map_err(|_| Error::Os { doing: "listen for shortcuts", code: 0 })?;
        let (seen, call) = (state.clone(), on_press.clone());
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            let mut state = seen.lock().expect("no panic inside");
            let Some(shortcut) = state.on.iter().find(|shortcut| shortcut.0.id() == event.id).copied() else { return };
            let is_down = event.state == HotKeyState::Pressed;
            let is_new = if is_down { state.down.insert(shortcut) } else { state.down.remove(&shortcut) };
            // The callback may turn shortcuts on and off.
            drop(state);
            if is_new {
                call(shortcut, if is_down { Press::Down } else { Press::Up });
            }
        }));
        Ok(Self { _late: late, manager, state, on_press })
    }

    pub fn turn_on(&self, shortcut: Shortcut) -> Result<(), Error> {
        self.manager.register(shortcut.0).map_err(|error| match error {
            global_hotkey::Error::AlreadyRegistered(_) => Error::ShortcutTaken,
            error => Error::BadShortcut(error.to_string()),
        })?;
        self.state.lock().expect("no panic inside").on.insert(shortcut);
        Ok(())
    }

    /// Turns on a shortcut that goes on and off all the time. A press that macOS took right before it went off still
    /// comes, as a `Down` alone.
    pub(crate) fn lend(&self, shortcut: Shortcut) -> Result<(), Error> {
        self.state.lock().expect("no panic inside").lent.insert(shortcut.0.id(), shortcut);
        self.turn_on(shortcut)
    }

    /// macOS no longer reports the release after this. So when the shortcut is held, its `Up` comes now, and whatever
    /// it started also ends.
    pub fn turn_off(&self, shortcut: Shortcut) {
        // It fails only for a shortcut that macOS already dropped.
        let _ = self.manager.unregister(shortcut.0);
        let mut state = self.state.lock().expect("no panic inside");
        state.on.remove(&shortcut);
        let was_down = state.down.remove(&shortcut);
        drop(state);
        if was_down {
            (self.on_press)(shortcut, Press::Up);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_has_the_number_that_macos_gives_it() {
        let code = |key: &str| key.parse::<Shortcut>().unwrap().key_code();
        // The first and the last of each run, as in Apple's `Events.h`.
        let known = [
            ("KeyA", 0),
            ("KeyE", 14),
            ("KeyR", 15),
            ("Minus", 27),
            ("Digit8", 28),
            ("KeyK", 40),
            ("Semicolon", 41),
            ("Tab", 48),
            ("Backquote", 50),
            ("Backspace", 51),
            ("Escape", 53),
            ("F17", 64),
            ("NumpadEnter", 76),
            ("NumpadSubtract", 78),
            ("Numpad5", 87),
            ("Numpad6", 88),
            ("F9", 101),
            ("F11", 103),
            ("F14", 107),
            ("F10", 109),
            ("F12", 111),
            ("F15", 113),
            ("Delete", 117),
            ("End", 119),
            ("ArrowRight", 124),
            ("ArrowUp", 126),
        ];
        for (key, number) in known {
            assert_eq!(code(key), Some(number), "{key}");
        }
    }
}
