//! Finds the focused text field of another app through macOS accessibility, and its cursor.
//! Only `Field::holds` reads text, to check that an insertion landed. It keeps and logs none of it.
use objc2_app_kit::NSWorkspace;
use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFBoolean, CFNumber, CFRange, CFRetained, CFString, CFType, CGRect};
use std::ptr::{NonNull, null};

#[derive(Clone, Copy, Debug)]
pub struct Caret {
    /// Global screen position, counted from the top left of the main screen.
    pub rect: CGRect,
    /// Which question found it, for the log.
    pub route: &'static str,
}

/// macOS's old yes or no. With "Choose Apps" on macOS 27.3 it may be wrong for a single app.
#[allow(dead_code)]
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

/// Asks a question about a range of the field's text.
fn about_range(element: &AXUIElement, question: &'static str, location: isize, length: isize) -> Result<CFRetained<CFType>, AXError> {
    let mut range = CFRange { location, length };
    let range = unsafe { AXValue::new(AXValueType::CFRange, NonNull::from(&mut range).cast()) }.ok_or(AXError::Failure)?;
    let mut out: *const CFType = null();
    let error = unsafe { element.copy_parameterized_attribute_value(&CFString::from_static_str(question), &range, NonNull::from(&mut out)) };
    let value = NonNull::new(out.cast_mut()).filter(|_| error == AXError::Success).ok_or(error)?;
    Ok(unsafe { CFRetained::from_raw(value) })
}

fn bounds(element: &AXUIElement, location: isize, length: isize) -> Result<CGRect, AXError> {
    let value = about_range(element, "AXBoundsForRange", location, length)?.downcast::<AXValue>().map_err(|_| AXError::Failure)?;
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
    caret_in(&element)
}

/// The text cursor at a point inside one app, for a test window that never takes focus.
#[allow(dead_code)]
pub fn caret_at_point(pid: i32, x: f32, y: f32) -> Result<Caret, String> {
    caret_in(&field_at_point(pid, x, y)?.0)
}

#[allow(dead_code)]
pub fn field_at_point(pid: i32, x: f32, y: f32) -> Result<Field, String> {
    let mut out: *const AXUIElement = null();
    let error = unsafe { AXUIElement::new_application(pid).copy_element_at_position(x, y, NonNull::from(&mut out)) };
    let element = NonNull::new(out.cast_mut()).filter(|_| error == AXError::Success).ok_or(format!("no field there ({})", error.0))?;
    Ok(Field::new(unsafe { CFRetained::from_raw(element) }))
}

/// The field with the cursor in one app.
#[allow(dead_code)]
pub fn field(pid: i32) -> Result<Field, AXError> {
    focused(Some(pid)).map(Field::new)
}

/// What an app answers when asked for its focused field.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// It answered, even if it has no focused field now.
    Answers,
    /// macOS blocked the question.
    Refused,
    /// No answer in time, which also happens while macOS asks the owner first.
    Silent,
}

#[allow(dead_code)]
pub fn reply(pid: i32) -> Reply {
    match focused(Some(pid)).err() {
        Some(AXError::APIDisabled) => Reply::Refused,
        Some(AXError::CannotComplete) => Reply::Silent,
        _ => Reply::Answers,
    }
}

/// What a field did with text written straight into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Write {
    Accepted,
    Refused(i32),
    /// The app did not answer in time, so the text may still arrive.
    Unclear(i32),
}

impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:?}", text(&self.0, "AXRole"))
    }
}

/// One text field in another app. The accessibility calls behind it may run on any thread.
pub struct Field(CFRetained<AXUIElement>);
unsafe impl Send for Field {}

#[allow(dead_code)]
impl Field {
    fn new(element: CFRetained<AXUIElement>) -> Self {
        unsafe { element.set_messaging_timeout(1.) };
        Self(element)
    }

    pub fn is_password(&self) -> bool {
        is_password(&self.0)
    }

    /// Web editors accept a direct write and then change nothing, so they need a paste.
    pub fn is_in_web_page(&self) -> bool {
        /// Deeper than any page seen, and it stops a loop in a broken tree.
        const DEEPEST: usize = 128;
        let mut element = self.0.clone();
        for _ in 0..DEEPEST {
            match text(&element, "AXRole").as_deref() {
                Some("AXWebArea") => return true,
                Some("AXWindow" | "AXApplication") => return false,
                _ => {}
            }
            match attribute(&element, "AXParent").ok().and_then(|parent| parent.downcast::<AXUIElement>().ok()) {
                Some(parent) => element = parent,
                None => return false,
            }
        }
        false
    }

    pub fn takes_text(&self) -> bool {
        self.is_settable("AXSelectedText") || matches!(text(&self.0, "AXRole").as_deref(), Some("AXTextArea" | "AXTextField" | "AXComboBox"))
    }

    fn is_settable(&self, name: &'static str) -> bool {
        let mut settable = 0;
        let error = unsafe { self.0.is_attribute_settable(&CFString::from_static_str(name), NonNull::from(&mut settable)) };
        error == AXError::Success && settable != 0
    }

    /// Replaces the selection, or inserts at the cursor when nothing is selected.
    pub fn write(&self, text: &str) -> Write {
        if !self.is_settable("AXSelectedText") {
            return Write::Refused(AXError::AttributeUnsupported.0);
        }
        match unsafe { self.0.set_attribute_value(&CFString::from_static_str("AXSelectedText"), &CFString::from_str(text)) } {
            AXError::Success => Write::Accepted,
            error @ (AXError::CannotComplete | AXError::Failure) => Write::Unclear(error.0),
            error => Write::Refused(error.0),
        }
    }

    /// How often the field holds `wanted`, ignoring spaces and line breaks, which apps store differently.
    /// `None` means the field can't be read.
    pub fn holds(&self, wanted: &str) -> Option<usize> {
        /// Past this many characters, only the text near the cursor is read.
        const LARGE: i64 = 200_000;
        const NEAR: isize = 4_000;
        let squash = |text: String| text.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect::<String>();
        let length = attribute(&self.0, "AXNumberOfCharacters").ok().and_then(|n| n.downcast::<CFNumber>().ok()?.as_i64());
        let content = match length {
            Some(length) if length > LARGE => {
                let at = selection(&self.0).ok()?.location;
                let from = (at - NEAR).max(0);
                self.string(from, (length as isize - from).min(2 * NEAR))?
            }
            _ => text(&self.0, "AXValue")?,
        };
        Some(squash(content).matches(&squash(wanted.into())).count())
    }

    fn string(&self, location: isize, length: isize) -> Option<String> {
        about_range(&self.0, "AXStringForRange", location, length).ok()?.downcast::<CFString>().ok().map(|s| s.to_string())
    }
}

fn text(element: &AXUIElement, name: &'static str) -> Option<String> {
    attribute(element, name).ok()?.downcast::<CFString>().ok().map(|s| s.to_string())
}

fn is_password(element: &AXUIElement) -> bool {
    let named = |name| text(element, name).is_some_and(|s| s == "AXSecureTextField");
    named("AXSubrole")
        || named("AXRole")
        || attribute(element, "AXProtectedContent").ok().and_then(|v| v.downcast::<CFBoolean>().ok()).is_some_and(|v| v.as_bool())
}

fn selection(element: &AXUIElement) -> Result<CFRange, String> {
    let value = attribute(element, "AXSelectedTextRange").map_err(|e| format!("no text cursor ({})", e.0))?;
    let value = value.downcast::<AXValue>().map_err(|_| "odd text cursor".to_string())?;
    let mut range = CFRange { location: 0, length: 0 };
    unsafe { value.value(AXValueType::CFRange, NonNull::from(&mut range).cast()) };
    Ok(range)
}

/// Corrects the height of a cursor position. For an empty range, macOS's own text fields (TextEdit, Notes)
/// answer exactly one line too high. For a real character they answer correctly, so a neighbour shows the error.
fn on_its_line(element: &AXUIElement, at: isize, mut rect: CGRect) -> Result<Caret, String> {
    /// Rounding between two answers about the same spot, in points.
    const SLACK: f64 = 2.;
    let neighbour = (at - 1).max(0);
    let character = match bounds(element, neighbour, 1) {
        Ok(character) if at > 0 || character.size.width > 0. => character,
        _ if at == 0 => return Err("empty field".into()),
        _ => return Ok(Caret { rect, route: "cursor, unchecked" }),
    };
    if at > 0 && (character.origin.x + character.size.width - rect.origin.x).abs() <= SLACK {
        rect.origin.y = character.origin.y;
        rect.size.height = character.size.height;
        return Ok(Caret { rect, route: "cursor, on the previous character's line" });
    }
    // The neighbour is on another line, such as after a line break. Its own error is the same as the cursor's.
    let error = bounds(element, neighbour, 0).map_or(0., |start| character.origin.y - start.origin.y);
    if (error - rect.size.height).abs() <= SLACK {
        rect.origin.y += error;
        return Ok(Caret { rect, route: "cursor, moved down a line" });
    }
    Ok(Caret { rect, route: "cursor" })
}

fn caret_in(element: &AXUIElement) -> Result<Caret, String> {
    unsafe { element.set_messaging_timeout(0.25) };
    if is_password(element) {
        return Err("password field".into());
    }
    let range = selection(element)?;
    if range.length > 0 {
        return Err("text is selected".into());
    }
    let at = range.location;
    if let Ok(rect) = bounds(element, at, 0) {
        return on_its_line(element, at, rect);
    }
    if at > 0 && let Ok(mut rect) = bounds(element, at - 1, 1) {
        rect.origin.x += rect.size.width;
        rect.size.width = 0.;
        return Ok(Caret { rect, route: "previous character" });
    }
    bounds(element, at, 1)
        .map(|mut rect| {
            rect.size.width = 0.;
            Caret { rect, route: "next character" }
        })
        .map_err(|e| format!("no cursor position ({})", e.0))
}

/// Whether the app's focused window fills the screen on its own Space.
#[allow(dead_code)]
pub fn is_full_screen(pid: i32) -> bool {
    let app = unsafe { AXUIElement::new_application(pid) };
    unsafe { app.set_messaging_timeout(0.25) };
    let window = attribute(&app, "AXFocusedWindow").ok().and_then(|window| window.downcast::<AXUIElement>().ok());
    window.and_then(|window| attribute(&window, "AXFullScreen").ok()?.downcast::<CFBoolean>().ok()).is_some_and(|full| full.as_bool())
}

/// Asks an app built on web technology to switch on its accessibility tree.
#[allow(dead_code)]
pub fn wake(pid: i32, attribute: &'static str) -> i32 {
    let app = unsafe { AXUIElement::new_application(pid) };
    unsafe { app.set_messaging_timeout(0.25) };
    unsafe { app.set_attribute_value(&CFString::from_static_str(attribute), CFBoolean::new(true)) }.0
}
