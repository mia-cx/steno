//! Key combinations that work in every app and report press and release. They need no permission.
use crate::Error;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use objc2::MainThreadMarker;
use std::{
    collections::HashSet,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Down,
    Up,
}

type OnPress = Arc<dyn Fn(Shortcut, Press) + Send + Sync>;

/// The shortcuts that are on. Make one for the whole app, on the main thread. They go off when it is dropped.
pub struct Shortcuts {
    manager: GlobalHotKeyManager,
    state: Arc<Mutex<State>>,
    on_press: OnPress,
}

#[derive(Default)]
struct State {
    on: HashSet<Shortcut>,
    down: HashSet<Shortcut>,
}

impl Shortcuts {
    /// Every press gives one `Down` and one `Up`, however long it lasts. The callback runs on the main thread.
    pub fn new(on_press: impl Fn(Shortcut, Press) + Send + Sync + 'static, _: MainThreadMarker) -> Result<Self, Error> {
        let manager = GlobalHotKeyManager::new().map_err(|_| Error::Os { doing: "listen for shortcuts", code: 0 })?;
        let (state, on_press): (Arc<Mutex<State>>, OnPress) = (Arc::default(), Arc::new(on_press));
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
        Ok(Self { manager, state, on_press })
    }

    pub fn turn_on(&self, shortcut: Shortcut) -> Result<(), Error> {
        self.manager.register(shortcut.0).map_err(|error| match error {
            global_hotkey::Error::AlreadyRegistered(_) => Error::ShortcutTaken,
            error => Error::BadShortcut(error.to_string()),
        })?;
        self.state.lock().expect("no panic inside").on.insert(shortcut);
        Ok(())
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
