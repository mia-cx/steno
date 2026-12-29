//! macOS accessibility, one question at a time. Nothing here keeps or logs what it reads.
use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFBoolean, CFNumber, CFRange, CFRetained, CFString, CFType, CGRect};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ptr::{NonNull, null},
};

/// How long a frozen app may hold up one question, in seconds.
const PATIENCE: f32 = 0.25;
/// An app may need longer to take a text than to answer a question.
const WRITE_PATIENCE: f32 = 1.;

/// One thing on the screen of some app. Two are equal when they stand for the same thing.
#[derive(Clone, Debug, PartialEq)]
pub struct Element(CFRetained<AXUIElement>);

// SAFETY: an element only names something in another process, and macOS takes these calls on any thread.
unsafe impl Send for Element {}
// SAFETY: as above. Nothing in it changes after it was made.
unsafe impl Sync for Element {}

/// What an app did with text written straight into a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Write {
    /// The app said yes, or gave no answer in time. The text may be there, or may still arrive.
    Sent,
    /// The app said no, so nothing was written.
    Refused,
}

/// Why there is no answer at all. A field that stays silent could be anything, also a password field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Silence {
    /// macOS doesn't let Steno ask this app.
    NotAllowed,
    /// The app gave no answer in time, or one that makes no sense.
    Unclear,
}

impl Element {
    pub fn app(pid: i32) -> Self {
        // SAFETY: any number is allowed. One without a process gives an element that answers nothing.
        Self::new(unsafe { AXUIElement::new_application(pid) })
    }

    fn new(element: CFRetained<AXUIElement>) -> Self {
        // SAFETY: it only sets a number on an element that we own.
        unsafe { element.set_messaging_timeout(PATIENCE) };
        Self(element)
    }

    pub fn raw(&self) -> &AXUIElement {
        &self.0
    }

    /// `None` when nothing in the app has the focus.
    pub fn focused(&self) -> Result<Option<Self>, Silence> {
        Ok(self.asked::<AXUIElement>("AXFocusedUIElement")?.map(Self::new))
    }

    /// The same for the same thing, and different for nearly everything else.
    pub fn id(&self) -> String {
        let mut hash = DefaultHasher::new();
        self.0.hash(&mut hash);
        format!("{:x}", hash.finish())
    }

    pub fn parent(&self) -> Option<Self> {
        self.get::<AXUIElement>("AXParent").ok().map(Self::new)
    }

    fn get<T: objc2_core_foundation::ConcreteType>(&self, name: &'static str) -> Result<CFRetained<T>, AXError> {
        let mut out: *const CFType = null();
        // SAFETY: `out` is a place for one pointer, which macOS fills with a value that we then own.
        let error = unsafe { self.0.copy_attribute_value(&CFString::from_static_str(name), NonNull::from(&mut out)) };
        owned(out, error)
    }

    /// `None` when the app answers that it has no such thing.
    fn asked<T: objc2_core_foundation::ConcreteType>(
        &self,
        name: &'static str,
    ) -> Result<Option<CFRetained<T>>, Silence> {
        match self.get(name) {
            Ok(value) => Ok(Some(value)),
            Err(AXError::NoValue | AXError::AttributeUnsupported | AXError::NotImplemented) => Ok(None),
            Err(AXError::APIDisabled) => Err(Silence::NotAllowed),
            Err(_) => Err(Silence::Unclear),
        }
    }

    /// Asks a question about a part of the text, counted in UTF-16 units.
    fn about<T: objc2_core_foundation::ConcreteType>(
        &self,
        question: &'static str,
        at: isize,
        length: isize,
    ) -> Result<CFRetained<T>, AXError> {
        let mut range = CFRange { location: at, length };
        // SAFETY: the type says what the pointer points to, and macOS copies it.
        let range = unsafe { AXValue::new(AXValueType::CFRange, NonNull::from(&mut range).cast()) };
        let range = range.ok_or(AXError::Failure)?;
        let mut out: *const CFType = null();
        let question = CFString::from_static_str(question);
        // SAFETY: as in `get`.
        let error = unsafe { self.0.copy_parameterized_attribute_value(&question, &range, NonNull::from(&mut out)) };
        owned(out, error)
    }

    pub fn text(&self, name: &'static str) -> Option<String> {
        self.get::<CFString>(name).ok().map(|text| text.to_string())
    }

    pub fn role(&self) -> Option<String> {
        self.text("AXRole")
    }

    pub fn is_password(&self) -> Result<bool, Silence> {
        for name in ["AXRole", "AXSubrole"] {
            if self.asked::<CFString>(name)?.is_some_and(|role| role.to_string() == "AXSecureTextField") {
                return Ok(true);
            }
        }
        Ok(self.asked::<CFBoolean>("AXProtectedContent")?.is_some_and(|is| is.as_bool()))
    }

    /// Where the selection starts and how long it is, in UTF-16 units.
    pub fn selection(&self) -> Option<(isize, isize)> {
        self.range("AXSelectedTextRange").ok()
    }

    /// How long the text is, in UTF-16 units.
    pub fn length(&self) -> Option<isize> {
        let length = self.get::<CFNumber>("AXNumberOfCharacters").ok().and_then(|n| n.as_isize());
        length.or_else(|| Some(self.text("AXValue")?.encode_utf16().count() as isize))
    }

    /// Whether letters are still being put together, as for Japanese or an accent. `None` when the app doesn't say.
    pub fn is_composing(&self) -> Option<bool> {
        match self.range("AXTextInputMarkedRange") {
            Ok((_, length)) => Some(length > 0),
            Err(AXError::NoValue) => Some(false),
            Err(_) => None,
        }
    }

    fn range(&self, name: &'static str) -> Result<(isize, isize), AXError> {
        let value = self.get::<AXValue>(name)?;
        let mut range = CFRange { location: 0, length: 0 };
        // SAFETY: the type says what fits in `range`, and macOS answers no for a value of another type.
        let is_range = unsafe { value.value(AXValueType::CFRange, NonNull::from(&mut range).cast()) };
        if is_range { Ok((range.location, range.length)) } else { Err(AXError::IllegalArgument) }
    }

    /// Part of the text, counted in UTF-16 units. The ends are cut off at the ends of the text.
    pub fn read(&self, from: isize, to: isize) -> Option<String> {
        let length = self.get::<CFNumber>("AXNumberOfCharacters").ok().and_then(|n| n.as_isize());
        let from = from.max(0);
        if let Some(length) = length {
            let to = to.min(length);
            if to <= from {
                return Some(String::new());
            }
            if let Ok(text) = self.about::<CFString>("AXStringForRange", from, to - from) {
                return Some(text.to_string());
            }
        }
        let units: Vec<u16> = self.text("AXValue")?.encode_utf16().collect();
        let end = (to.max(from) as usize).min(units.len());
        Some(String::from_utf16_lossy(&units[(from as usize).min(end)..end]))
    }

    /// Where a part of the text is on the screen, counted from the top left of the main screen.
    pub fn bounds(&self, at: isize, length: isize) -> Option<CGRect> {
        let value = self.about::<AXValue>("AXBoundsForRange", at, length).ok()?;
        let mut rect = CGRect::default();
        // SAFETY: as in `range`.
        let is_rect = unsafe { value.value(AXValueType::CGRect, NonNull::from(&mut rect).cast()) };
        // Chromium sometimes answers with a rectangle without a height.
        (is_rect && rect.size.height > 1.).then_some(rect)
    }

    pub fn takes_a_write(&self) -> bool {
        let mut settable = 0;
        let name = CFString::from_static_str("AXSelectedText");
        // SAFETY: `settable` is a place for the one byte that macOS writes.
        let error = unsafe { self.0.is_attribute_settable(&name, NonNull::from(&mut settable)) };
        error == AXError::Success && settable != 0
    }

    /// Replaces the selection, or inserts at the cursor when nothing is selected.
    pub fn write(&self, text: &str) -> Write {
        let name = CFString::from_static_str("AXSelectedText");
        // SAFETY: the attribute takes a text, and the timeout is only a number on our own element.
        let error = unsafe {
            self.0.set_messaging_timeout(WRITE_PATIENCE);
            let error = self.0.set_attribute_value(&name, &CFString::from_str(text));
            self.0.set_messaging_timeout(PATIENCE);
            error
        };
        match error {
            AXError::Success | AXError::CannotComplete | AXError::Failure => Write::Sent,
            _ => Write::Refused,
        }
    }

    /// Asks an app built on web technology to describe its pages. Electron documents this attribute for it. Chromium's
    /// older one, `AXEnhancedUserInterface`, moves and animates windows, so Steno leaves that alone.
    pub fn wake(&self) {
        // SAFETY: the attribute takes a yes or no, and other apps refuse it.
        unsafe {
            self.0.set_attribute_value(&CFString::from_static_str("AXManualAccessibility"), CFBoolean::new(true));
        }
    }
}

/// Takes over a value that macOS copied for us.
fn owned<T: objc2_core_foundation::ConcreteType>(out: *const CFType, error: AXError) -> Result<CFRetained<T>, AXError> {
    let value = NonNull::new(out.cast_mut()).filter(|_| error == AXError::Success).ok_or(error)?;
    // SAFETY: functions with "copy" in their name hand over ownership.
    unsafe { CFRetained::<CFType>::from_raw(value) }.downcast::<T>().map_err(|_| AXError::IllegalArgument)
}
