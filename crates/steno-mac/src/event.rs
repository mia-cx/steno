//! What the keyboard and the mouse say, and who hears it.
use crate::key::Modifier;
use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};
use objc2_core_graphics::CGEventFlags;
use std::{ptr::NonNull, rc::Weak};

/// What a key for the volume, the brightness or the music sends, in Apple's `IOLLEvent.h`.
const MEDIA_KEY: i16 = 8;
const CAPS_LOCK: u16 = 57;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Modifier(Modifier),
    /// It only says that it was pressed, and never that it is up again.
    CapsLock,
    /// Comes only from Steno's own windows. In other apps it needs a permission.
    Key(u16),
    /// Neither the left nor the right one.
    Button(u8),
    MediaKey,
}

#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub what: What,
    pub is_down: bool,
    /// Every modifier that is down, a pressed one included.
    pub flags: CGEventFlags,
    /// In seconds since the Mac started.
    pub at: f64,
}

impl Event {
    pub fn read(event: &NSEvent) -> Option<Self> {
        let flags = CGEventFlags(event.modifierFlags().0 as u64);
        let (what, is_down) = match event.r#type() {
            // Arrows and F keys also say that Fn is down, under their own number.
            NSEventType::FlagsChanged if event.keyCode() == CAPS_LOCK => (What::CapsLock, true),
            NSEventType::FlagsChanged => {
                let modifier = Modifier::of(event.keyCode())?;
                (What::Modifier(modifier), modifier.is_down(flags))
            }
            NSEventType::KeyDown if event.isARepeat() => return None,
            NSEventType::KeyDown => (What::Key(event.keyCode()), true),
            NSEventType::KeyUp => (What::Key(event.keyCode()), false),
            NSEventType::OtherMouseDown => (What::Button(event.buttonNumber().try_into().ok()?), true),
            NSEventType::OtherMouseUp => (What::Button(event.buttonNumber().try_into().ok()?), false),
            NSEventType::SystemDefined if event.subtype().0 == MEDIA_KEY => (What::MediaKey, true),
            _ => return None,
        };
        Some(Self { what, is_down, flags, at: event.timestamp() })
    }
}

pub trait Hears {
    /// Says whether it keeps this event from the rest of Steno. It can't keep it from other apps.
    fn hear(&self, event: &NSEvent) -> bool;
}

/// Hears events until it is dropped.
pub struct Monitors(Vec<Retained<AnyObject>>);

impl Monitors {
    /// In Steno's own windows.
    pub fn here(ear: Weak<dyn Hears>) -> Self {
        let mask = NSEventMask::KeyDown
            | NSEventMask::KeyUp
            | NSEventMask::FlagsChanged
            | NSEventMask::OtherMouseDown
            | NSEventMask::OtherMouseUp;
        Self(Self::ours(mask, ear).into_iter().collect())
    }

    /// In every app. None of this needs a permission.
    pub fn everywhere(ear: Weak<dyn Hears>) -> Self {
        let mask = NSEventMask::FlagsChanged
            | NSEventMask::SystemDefined
            | NSEventMask::OtherMouseDown
            | NSEventMask::OtherMouseUp;
        let ours = Self::ours(mask, ear.clone());
        let others = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: macOS gives a living event.
            ear.upgrade().map(|ear| ear.hear(unsafe { event.as_ref() }));
        });
        let others = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &others);
        Self(others.into_iter().chain(ours).collect())
    }

    fn ours(mask: NSEventMask, ear: Weak<dyn Hears>) -> Option<Retained<AnyObject>> {
        let hear = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: as above.
            let is_kept = ear.upgrade().is_some_and(|ear| ear.hear(unsafe { event.as_ref() }));
            if is_kept { std::ptr::null_mut() } else { event.as_ptr() }
        });
        // SAFETY: the block returns the event that it got, or nothing.
        unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &hear) }
    }
}

impl Drop for Monitors {
    fn drop(&mut self) {
        // SAFETY: they come from here, and are removed once.
        self.0.iter().for_each(|monitor| unsafe { NSEvent::removeMonitor(monitor) });
    }
}

#[cfg(test)]
pub mod made_up {
    //! Events that never went through the Mac: they are made here, and given to whoever listens.
    use super::*;
    use objc2_core_foundation::CGPoint;
    use objc2_core_graphics::{CGEvent, CGEventField, CGEventType, CGMouseButton};

    /// `flags` as macOS has them, with the side of a modifier.
    fn event(event: &CGEvent, flags: u64, at: f64) -> Retained<NSEvent> {
        CGEvent::set_flags(Some(event), CGEventFlags(flags));
        CGEvent::set_timestamp(Some(event), (at * 1e9) as u64);
        NSEvent::eventWithCGEvent(event).expect("an event")
    }

    pub fn key(key: u16, is_down: bool, flags: u64, at: f64) -> Retained<NSEvent> {
        event(&CGEvent::new_keyboard_event(None, key, is_down).unwrap(), flags, at)
    }

    pub fn modifier(key: u16, flags: u64, at: f64) -> Retained<NSEvent> {
        let made = CGEvent::new_keyboard_event(None, key, true).unwrap();
        CGEvent::set_type(Some(&made), CGEventType::FlagsChanged);
        event(&made, flags, at)
    }

    pub fn click(number: u8, is_down: bool, flags: u64) -> objc2_core_foundation::CFRetained<CGEvent> {
        let kind = match (number, is_down) {
            (0, true) => CGEventType::LeftMouseDown,
            (0, false) => CGEventType::LeftMouseUp,
            (_, true) => CGEventType::OtherMouseDown,
            (_, false) => CGEventType::OtherMouseUp,
        };
        let made = CGEvent::new_mouse_event(None, kind, CGPoint::ZERO, CGMouseButton(number.into())).unwrap();
        CGEvent::set_integer_value_field(Some(&made), CGEventField::MouseEventButtonNumber, number.into());
        CGEvent::set_flags(Some(&made), CGEventFlags(flags));
        made
    }

    pub fn button(number: u8, is_down: bool, flags: u64) -> Retained<NSEvent> {
        NSEvent::eventWithCGEvent(&click(number, is_down, flags)).expect("an event")
    }
}
