//! The keys that Steno sends, and the state of the keyboard.
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication};
use objc2_core_foundation::{CFArray, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGSessionCopyCurrentDictionary,
};
use std::{
    ffi::c_void,
    ptr::{NonNull, null_mut},
};

const COMMAND: u16 = 55;
/// Where V sits on most layouts, for a layout that macOS can't describe.
pub const USUAL_V: u16 = 9;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
    static kTISPropertyInputSourceID: *const CFString;
    fn TISCreateInputSourceList(properties: &CFDictionary, all: u8) -> *mut CFArray;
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
    fn GetFrontProcess(process: *mut [u32; 2]) -> i16;
    fn GetProcessPID(process: *const [u32; 2], pid: *mut i32) -> i32;
}

/// A layout that this Mac has, also when the owner doesn't use it. Whoever asks releases it.
unsafe fn layout(name: &str) -> *mut c_void {
    let name = CFString::from_str(name);
    // SAFETY: macOS gives a list of sources, or nothing. The one that comes out is kept beyond its list.
    unsafe {
        let properties = CFDictionary::from_slices(&[&*kTISPropertyInputSourceID], &[&*name]);
        let Some(all) = NonNull::new(TISCreateInputSourceList(properties.as_opaque(), 1)) else { return null_mut() };
        let all = CFRetained::from_raw(all.cast::<CFArray<CFType>>());
        all.get(0).map_or(null_mut(), |source| CFRetained::into_raw(source).as_ptr().cast())
    }
}

/// Asks the keyboard layout that is in use, or the one with this name. `ask` gets a function that says what a key types,
/// with or without Command.
fn with_layout<T>(
    name: Option<&str>,
    ask: impl FnOnce(&dyn Fn(u16, bool) -> Option<String>) -> T,
    _: MainThreadMarker,
) -> Option<T> {
    const DISPLAY: u16 = 3;
    const COMMAND_DOWN: u32 = 1;
    const NO_DEAD_KEYS: u32 = 1;
    // SAFETY: we are on the main thread, which these calls need. The layout belongs to `source`, and `source` is
    // released only after the last look at it. `out` says how much room it has.
    unsafe {
        let source = match name {
            None => TISCopyCurrentKeyboardLayoutInputSource(),
            Some(name) => layout(name),
        };
        if source.is_null() {
            return None;
        }
        let layout = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData).as_ref();
        let answer = layout.map(|layout| {
            ask(&|key, with_command| {
                let (mut dead, mut length, mut out) = (0, 0, [0u16; 4]);
                let (dead, length, room, start) = (&mut dead, &mut length, out.len(), out.as_mut_ptr());
                let (held, keyboard) = (if with_command { COMMAND_DOWN } else { 0 }, LMGetKbdType().into());
                let layout = layout.byte_ptr();
                let error =
                    UCKeyTranslate(layout, key, DISPLAY, held, keyboard, NO_DEAD_KEYS, dead, room, length, start);
                (error == 0).then(|| String::from_utf16_lossy(&out[..*length]))
            })
        });
        CFRelease(source);
        answer
    }
}

/// The key that means V while Command is down, so that pasting also works on Dvorak. The lookup comes from Handy (MIT),
/// github.com/cjpais/Handy, `src-tauri/src/input.rs`.
pub fn v_key(mtm: MainThreadMarker) -> u16 {
    let find =
        |types: &dyn Fn(u16, bool) -> Option<String>| (0..128).find(|key| types(*key, true).as_deref() == Some("v"));
    with_layout(None, find, mtm).flatten().unwrap_or(USUAL_V)
}

/// What is printed on a key that types something, on the keyboard in use or on another one, such as
/// `com.apple.keylayout.French`.
pub fn printed(key: u16, layout: Option<&str>, mtm: MainThreadMarker) -> Option<String> {
    let text = with_layout(layout, |types| types(key, false), mtm).flatten()?;
    let large = text.to_uppercase();
    // ß is printed as it is.
    let text = if large.chars().count() == 1 { large } else { text };
    text.chars().any(|letter| !letter.is_whitespace() && !letter.is_control()).then_some(text)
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

/// Presses one key for the app in front.
pub fn type_key(key: u16, flags: CGEventFlags) {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
    for is_down in [true, false] {
        let event = CGEvent::new_keyboard_event(source.as_deref(), key, is_down);
        CGEvent::set_flags(event.as_deref(), flags);
        CGEvent::post(CGEventTapLocation::SessionEventTap, event.as_deref());
    }
}

/// Whether no Command, Shift, Option or Control is down, such as Option from the key to talk.
pub fn are_free() -> bool {
    let held =
        CGEventFlags::MaskCommand | CGEventFlags::MaskShift | CGEventFlags::MaskAlternate | CGEventFlags::MaskControl;
    !CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState).intersects(held)
}

/// Whether this app hides the keyboard from others now, as password fields do. Another open app can leave it on in the
/// background, such as Terminal with Secure Keyboard Entry, and that says nothing about this one. When it isn't clear
/// who did it, the answer is yes.
pub fn are_hidden_by(pid: i32) -> bool {
    // SAFETY: a question without arguments.
    if unsafe { IsSecureEventInputEnabled() == 0 } {
        return false;
    }
    let is_open_app = |pid| {
        NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            .is_some_and(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular)
    };
    hidden_by().is_none_or(|owner| owner == pid || !is_open_app(owner))
}

/// The process that hides the keyboard, as far as macOS tells.
fn hidden_by() -> Option<i32> {
    let session = CGSessionCopyCurrentDictionary()?;
    let key = CFString::from_static_str("kCGSSessionSecureInputPID");
    // SAFETY: the dictionary has texts as keys, and it owns the value for as long as we look at it.
    let value = unsafe { session.value((&raw const *key).cast()).cast::<CFType>().as_ref() }?;
    value.downcast_ref::<CFNumber>()?.as_i32().filter(|pid| *pid > 0)
}

/// The process in front. macOS itself answers, because AppKit's own answer only changes while the main thread is free.
pub fn front_process() -> Option<i32> {
    let (mut process, mut pid) = ([0; 2], 0);
    // SAFETY: both pointers are to values on our stack, of the sizes that these functions fill.
    let is_known = unsafe { GetFrontProcess(&mut process) == 0 && GetProcessPID(&process, &mut pid) == 0 };
    is_known.then_some(pid)
}
