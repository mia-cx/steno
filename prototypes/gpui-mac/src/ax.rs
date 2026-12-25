//! Finds the text cursor of another app through macOS accessibility.
//! It asks for positions only and never reads the field's text.
use objc2_app_kit::NSWorkspace;
use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFBoolean, CFRange, CFRetained, CFString, CFType, CGRect};
use std::ptr::{NonNull, null};

#[derive(Clone, Copy, Debug)]
pub struct Caret {
    /// Global screen position, counted from the top left of the main screen.
    pub rect: CGRect,
    /// Which question found it, for the log.
    pub route: &'static str,
}

pub fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

pub fn front_app() -> Option<(i32, String)> {
    let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    let name = app.bundleIdentifier().map(|id| id.to_string()).unwrap_or_default();
    Some((app.processIdentifier(), name))
}

fn attribute(element: &AXUIElement, name: &'static str) -> Result<CFRetained<CFType>, AXError> {
    let mut out: *const CFType = null();
    let error = unsafe { element.copy_attribute_value(&CFString::from_static_str(name), NonNull::from(&mut out)) };
    match NonNull::new(out.cast_mut()) {
        Some(value) if error == AXError::Success => Ok(unsafe { CFRetained::from_raw(value) }),
        _ => Err(error),
    }
}

fn bounds(element: &AXUIElement, location: isize, length: isize) -> Result<CGRect, AXError> {
    let mut range = CFRange { location, length };
    let range = unsafe { AXValue::new(AXValueType::CFRange, NonNull::from(&mut range).cast()) }.ok_or(AXError::Failure)?;
    let mut out: *const CFType = null();
    let error = unsafe {
        element.copy_parameterized_attribute_value(
            &CFString::from_static_str("AXBoundsForRange"),
            &range,
            NonNull::from(&mut out),
        )
    };
    let value = NonNull::new(out.cast_mut()).filter(|_| error == AXError::Success).ok_or(error)?;
    let value = unsafe { CFRetained::from_raw(value) }.downcast::<AXValue>().map_err(|_| AXError::Failure)?;
    let mut rect = CGRect::default();
    let ok = unsafe { value.value(AXValueType::CGRect, NonNull::from(&mut rect).cast()) };
    if ok && rect.size.height > 1. { Ok(rect) } else { Err(AXError::NoValue) }
}

fn focused(pid: Option<i32>) -> Result<CFRetained<AXUIElement>, AXError> {
    let ask = |root: CFRetained<AXUIElement>| {
        unsafe { root.set_messaging_timeout(0.25) };
        attribute(&root, "AXFocusedUIElement")?.downcast::<AXUIElement>().map_err(|_| AXError::Failure)
    };
    if let Some(pid) = pid {
        return ask(unsafe { AXUIElement::new_application(pid) });
    }
    ask(unsafe { AXUIElement::new_system_wide() }).or_else(|error| {
        let (pid, _) = front_app().ok_or(error)?;
        ask(unsafe { AXUIElement::new_application(pid) })
    })
}

/// The text cursor of the focused field, in `pid` or in whichever app has focus.
pub fn caret(pid: Option<i32>) -> Result<Caret, String> {
    let element = focused(pid).map_err(|e| format!("no focused field ({})", e.0))?;
    unsafe { element.set_messaging_timeout(0.25) };
    if let Ok(subrole) = attribute(&element, "AXSubrole")
        && subrole.downcast_ref::<CFString>().is_some_and(|s| s.to_string() == "AXSecureTextField")
    {
        return Err("password field".into());
    }
    let value = attribute(&element, "AXSelectedTextRange").map_err(|e| format!("no text cursor ({})", e.0))?;
    let value = value.downcast::<AXValue>().map_err(|_| "odd text cursor".to_string())?;
    let mut range = CFRange { location: 0, length: 0 };
    unsafe { value.value(AXValueType::CFRange, NonNull::from(&mut range).cast()) };
    if range.length > 0 {
        return Err("text is selected".into());
    }
    let at = range.location;
    if let Ok(rect) = bounds(&element, at, 0) {
        return Ok(Caret { rect, route: "cursor" });
    }
    if at > 0 && let Ok(mut rect) = bounds(&element, at - 1, 1) {
        rect.origin.x += rect.size.width;
        rect.size.width = 0.;
        return Ok(Caret { rect, route: "previous character" });
    }
    bounds(&element, at, 1)
        .map(|mut rect| {
            rect.size.width = 0.;
            Caret { rect, route: "next character" }
        })
        .map_err(|e| format!("no cursor position ({})", e.0))
}

/// Asks an app built on web technology to switch on its accessibility tree.
#[allow(dead_code)]
pub fn wake(pid: i32, attribute: &'static str) -> i32 {
    let app = unsafe { AXUIElement::new_application(pid) };
    unsafe { app.set_messaging_timeout(0.25) };
    unsafe { app.set_attribute_value(&CFString::from_static_str(attribute), CFBoolean::new(true)) }.0
}
