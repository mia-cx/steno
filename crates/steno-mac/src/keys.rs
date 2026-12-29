//! The keys that Steno sends, and the state of the keyboard.
use objc2::MainThreadMarker;
use objc2_core_foundation::{CFData, CFRetained};
use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation};
use std::ffi::c_void;

const COMMAND: u16 = 55;
/// Where V sits on most layouts, for a layout that macOS can't describe.
const USUAL_V: u16 = 9;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
    fn TISGetInputSourceProperty(source: *mut c_void, key: *const c_void) -> *const CFData;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        key: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead: *mut u32,
        room: usize,
        length: *mut usize,
        out: *mut u16,
    ) -> i32;
    fn IsSecureEventInputEnabled() -> u8;
    fn CFRelease(value: *mut c_void);
}

/// The key that means V while Command is down, so that pasting also works on Dvorak. The lookup comes from Handy (MIT),
/// github.com/cjpais/Handy, `src-tauri/src/input.rs`.
fn v_key(_: MainThreadMarker) -> u16 {
    const DISPLAY: u16 = 3;
    const COMMAND_DOWN: u32 = 1;
    const NO_DEAD_KEYS: u32 = 1;
    // SAFETY: we are on the main thread, which these calls need. The layout belongs to `source`, and `source` is
    // released only after the last look at it. `out` says how much room it has.
    unsafe {
        let source = TISCopyCurrentKeyboardLayoutInputSource();
        if source.is_null() {
            return USUAL_V;
        }
        let layout = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData).as_ref();
        let types_v = |layout: &CFData, key| {
            let (mut dead, mut length, mut out) = (0, 0, [0u16; 4]);
            let (dead, length, room, start) = (&mut dead, &mut length, out.len(), out.as_mut_ptr());
            let keyboard = LMGetKbdType().into();
            let layout = layout.byte_ptr();
            UCKeyTranslate(layout, key, DISPLAY, COMMAND_DOWN, keyboard, NO_DEAD_KEYS, dead, room, length, start) == 0
                && *length == 1
                && out[0] == u16::from(b'v')
        };
        let key = layout.and_then(|layout| (0..128).find(|key| types_v(layout, *key)));
        CFRelease(source);
        key.unwrap_or(USUAL_V)
    }
}

/// The four events of Command+V, in order.
pub fn paste_events(mtm: MainThreadMarker) -> Option<[CFRetained<CGEvent>; 4]> {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)?;
    let event = |key, is_down, flags| {
        let event = CGEvent::new_keyboard_event(Some(&source), key, is_down)?;
        CGEvent::set_flags(Some(&event), flags);
        Some(event)
    };
    let (v, command) = (v_key(mtm), CGEventFlags::MaskCommand);
    Some([
        event(COMMAND, true, command)?,
        event(v, true, command)?,
        event(v, false, command)?,
        event(COMMAND, false, CGEventFlags(0))?,
    ])
}

/// Presses Command+V at the session level. When Steno may only control chosen apps, macOS drops keys from the lower
/// HID level. Says whether the keys went out.
pub fn paste(mtm: MainThreadMarker) -> bool {
    let Some(events) = paste_events(mtm) else { return false };
    for event in &events {
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(event));
    }
    true
}

/// Whether no Command, Shift, Option or Control is down, such as Option from the key to talk.
pub fn are_free() -> bool {
    let held =
        CGEventFlags::MaskCommand | CGEventFlags::MaskShift | CGEventFlags::MaskAlternate | CGEventFlags::MaskControl;
    !CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState).intersects(held)
}

/// Whether some app hides the keyboard from others, as password fields do.
pub fn secure_input_is_on() -> bool {
    // SAFETY: a question without arguments.
    unsafe { IsSecureEventInputEnabled() != 0 }
}
