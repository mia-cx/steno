//! Waits for the key that somebody presses to choose it. It doesn't know what the key is for.
use crate::{
    event::{Event, Hears, What},
    key::{Button, HoldKey, Modifier, Shortcut},
    shortcuts::Inside,
};
use objc2_app_kit::NSEvent;
use std::{any::Any, cell::RefCell, rc::Rc};

/// `None` when Escape was pressed.
pub type Recorded = Option<Result<HoldKey, WrongKey>>;

/// Gets the answer, once.
pub type OnRecorded = Box<dyn FnOnce(Recorded)>;

/// Why a key can't be it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrongKey {
    /// It types something or moves the cursor.
    NeedsModifier(Shortcut),
    /// macOS doesn't tell anybody when it comes up again.
    CapsLock,
    Taken(Shortcut, Owner),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Steno,
    MacOs,
    AnotherApp,
}

/// Waits until it is dropped. Then all keys of Steno work again.
pub struct Recording {
    _windows: Box<dyn Any>,
    _recorder: Rc<Recorder>,
    inside: Rc<Inside>,
}

impl Recording {
    pub(crate) fn new(windows: Box<dyn Any>, recorder: Rc<Recorder>, inside: Rc<Inside>) -> Self {
        Self { _windows: windows, _recorder: recorder, inside }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.inside.go_on();
    }
}

pub(crate) struct Recorder {
    owner: Box<dyn Fn(Shortcut) -> Option<Owner>>,
    /// Gone after the answer.
    on_end: RefCell<Option<OnRecorded>>,
    pressed: RefCell<Pressed>,
}

/// What is down now, and the last one counts. The answer only comes at the release, or else the rest of the same press would already do something.
#[derive(Default)]
struct Pressed {
    /// The only thing so far is this modifier.
    alone: Option<Modifier>,
    found: Option<(What, Recorded)>,
}

impl Recorder {
    pub fn new(owner: impl Fn(Shortcut) -> Option<Owner> + 'static, on_end: impl FnOnce(Recorded) + 'static) -> Self {
        let on_end: OnRecorded = Box::new(on_end);
        Self { owner: Box::new(owner), on_end: RefCell::new(Some(on_end)), pressed: RefCell::default() }
    }

    fn judge(&self, shortcut: Shortcut) -> Result<HoldKey, WrongKey> {
        if shortcut.needs_modifier() {
            return Err(WrongKey::NeedsModifier(shortcut));
        }
        (self.owner)(shortcut).map_or(Ok(HoldKey::Keys(shortcut)), |owner| Err(WrongKey::Taken(shortcut, owner)))
    }

    fn end(&self, recorded: Recorded) {
        let on_end = self.on_end.take();
        on_end.into_iter().for_each(|on_end| on_end(recorded));
    }
}

impl Hears for Recorder {
    fn hear(&self, event: &NSEvent) -> bool {
        if self.on_end.borrow().is_none() {
            return false;
        }
        // macOS repeats a key that is held. The one that started this can still be.
        let Some(Event { what, is_down, flags, .. }) = Event::read(event) else { return true };
        let mut pressed = self.pressed.borrow_mut();
        let ended = match (what, is_down) {
            (What::CapsLock, _) => Some(Some(Err(WrongKey::CapsLock))),
            (What::Modifier(modifier), true) => {
                pressed.alone = Some(modifier).filter(|modifier| modifier.is_alone(flags) && pressed.found.is_none());
                None
            }
            (What::Modifier(modifier), false) => {
                let is_it = pressed.alone.take() == Some(modifier);
                is_it.then_some(Some(Ok(HoldKey::Alone(modifier))))
            }
            (_, false) => {
                let found = pressed.found.take_if(|found| found.0 == what);
                if found.is_none() {
                    // It went down before this waited, so its release belongs there too.
                    return false;
                }
                found.map(|found| found.1)
            }
            (What::Key(key), true) => {
                pressed.alone = None;
                pressed.found = Shortcut::new(key, flags).map(|shortcut| {
                    let is_escape = shortcut == Shortcut::ESCAPE;
                    (what, (!is_escape).then(|| self.judge(shortcut)))
                });
                None
            }
            (What::Button(number), true) => {
                pressed.alone = None;
                pressed.found = Button::new(number, flags).map(|button| (what, Some(Ok(HoldKey::Button(button)))));
                None
            }
            (What::MediaKey, _) => None,
        };
        drop(pressed);
        if let Some(recorded) = ended {
            self.end(recorded);
        }
        // Everything else may know which modifiers are down.
        !matches!(what, What::Modifier(_) | What::CapsLock)
    }
}
