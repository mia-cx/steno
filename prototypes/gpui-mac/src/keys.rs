//! The keys Steno sends and the state of the keyboard.
use objc2_core_foundation::{CFData, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGSessionCopyCurrentDictionary};
use std::ffi::c_void;

const COMMAND: u16 = 55;
/// Where V sits on most layouts, for a layout macOS can't describe.
const USUAL_V: u16 = 9;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
    fn TISGetInputSourceProperty(source: *mut c_void, key: *const c_void) -> *const CFData;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(layout: *const u8, key: u16, action: u16, modifiers: u32, keyboard: u32, options: u32, dead: *mut u32, room: usize, length: *mut usize, out: *mut u16) -> i32;
    fn IsSecureEventInputEnabled() -> u8;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: *mut c_void);
}

/// The key that means V while Command is down, so that paste also works on Dvorak. Main thread only.
/// The lookup comes from Handy (MIT), github.com/cjpais/Handy, src-tauri/src/input.rs.
pub fn v_key() -> u16 {
    const DISPLAY: u16 = 3;
    const COMMAND_DOWN: u32 = 1;
    const NO_DEAD_KEYS: u32 = 1;
    let source = unsafe { TISCopyCurrentKeyboardLayoutInputSource() };
    if source.is_null() {
        return USUAL_V;
    }
    let layout = unsafe { TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData).as_ref() };
    let key = layout.and_then(|layout| {
        (0..128).find(|key| {
            let (mut dead, mut length, mut out) = (0, 0, [0u16; 4]);
            let status = unsafe {
                UCKeyTranslate(layout.byte_ptr(), *key, DISPLAY, COMMAND_DOWN, LMGetKbdType().into(), NO_DEAD_KEYS, &mut dead, out.len(), &mut length, out.as_mut_ptr())
            };
            status == 0 && length == 1 && out[0] == u16::from(b'v')
        })
    });
    unsafe { CFRelease(source) };
    key.unwrap_or(USUAL_V)
}

/// The four key events of Command+V, in order.
pub fn paste_keys(v: u16) -> Option<[CFRetained<CGEvent>; 4]> {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)?;
    let event = |key, down, flags| {
        let event = CGEvent::new_keyboard_event(Some(&source), key, down)?;
        CGEvent::set_flags(Some(&event), flags);
        Some(event)
    };
    let command = CGEventFlags::MaskCommand;
    Some([event(COMMAND, true, command)?, event(v, true, command)?, event(v, false, command)?, event(COMMAND, false, CGEventFlags(0))?])
}

/// Sends Command+V at the session level. With "Choose Apps", macOS drops keys sent at the lower HID level.
pub fn paste() -> bool {
    let Some(events) = paste_keys(v_key()) else { return false };
    for event in &events {
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(event));
    }
    true
}

/// Whether the owner still holds a modifier, such as Option from the hold key.
pub fn modifier_is_down() -> bool {
    let held = CGEventFlags::MaskCommand | CGEventFlags::MaskShift | CGEventFlags::MaskAlternate | CGEventFlags::MaskControl;
    CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState).intersects(held)
}

pub fn secure_input_is_on() -> bool {
    unsafe { IsSecureEventInputEnabled() != 0 }
}

/// The process that turned secure input on, as far as macOS tells.
pub fn secure_input_owner() -> Option<i32> {
    let session = CGSessionCopyCurrentDictionary()?;
    let key = CFString::from_static_str("kCGSSessionSecureInputPID");
    let value = unsafe { session.value((&raw const *key).cast()).cast::<CFType>().as_ref() }?;
    value.downcast_ref::<CFNumber>()?.as_i32().filter(|pid| *pid > 0)
}
