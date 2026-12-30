//! macOS accessibility, one question at a time. Nothing here keeps or logs what it reads.
use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFAttributedString, CFBoolean, CFDictionary, CFNumber, CFRange, CFRetained, CFString, CFType, CFURL,
    CGRect, Type,
};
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

    /// The text field with the focus in a page of the focused window, for when the app itself doesn't name it. `None` when
    /// there is no such field, or more than one.
    pub fn focused_in_page(&self) -> Option<Self> {
        /// A browser has some fifty things around its pages.
        const MOST: usize = 500;
        let window = Self::new(self.get::<AXUIElement>("AXFocusedWindow").ok()?);
        let (mut around, mut pages, mut at) = (vec![window], Vec::new(), 0);
        while at < around.len().min(MOST) {
            match around[at].role().as_deref() {
                Some("AXWebArea") => pages.push(around[at].clone()),
                _ => around.extend(around[at].elements("AXChildren")),
            }
            at += 1;
        }
        let mut focused = pages.iter().flat_map(Self::text_fields).filter(Self::is_focused);
        focused.next().filter(|_| focused.next().is_none())
    }

    pub fn is_focused(&self) -> bool {
        self.get::<CFBoolean>("AXFocused").is_ok_and(|is| is.as_bool())
    }

    /// Every text field in a web page, also in the pages inside it. The browser itself searches, which takes
    /// milliseconds where asking about one thing after another takes more than a second.
    fn text_fields(&self) -> Vec<Self> {
        let text = CFString::from_static_str;
        let search = CFDictionary::<CFString, CFType>::from_slices(
            &[&*text("AXSearchKey"), &*text("AXDirection"), &*text("AXResultsLimit")],
            &[
                text("AXTextFieldSearchKey").as_ref(),
                text("AXDirectionNext").as_ref(),
                CFNumber::new_i32(1_000).as_ref(),
            ],
        );
        self.answer::<CFArray>("AXUIElementsForSearchPredicate", search.as_ref()).map(elements_of).unwrap_or_default()
    }

    fn elements(&self, name: &'static str) -> Vec<Self> {
        self.get::<CFArray>(name).map(elements_of).unwrap_or_default()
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
        of_type(self.get_any(name)?)
    }

    fn get_any(&self, name: &'static str) -> Result<CFRetained<CFType>, AXError> {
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
        self.answer(question, range.ok_or(AXError::Failure)?.as_ref())
    }

    /// Asks a question that needs more than its name.
    fn answer<T: objc2_core_foundation::ConcreteType>(
        &self,
        question: &'static str,
        about: &CFType,
    ) -> Result<CFRetained<T>, AXError> {
        of_type(self.answer_any(question, about)?)
    }

    fn answer_any(&self, question: &'static str, about: &CFType) -> Result<CFRetained<CFType>, AXError> {
        let mut out: *const CFType = null();
        let question = CFString::from_static_str(question);
        // SAFETY: as in `get`.
        let error = unsafe { self.0.copy_parameterized_attribute_value(&question, about, NonNull::from(&mut out)) };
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
        line_rect(&*self.about("AXBoundsForRange", at, length).ok()?)
    }

    /// Where the cursor is, for web fields that only know places by "text marker".
    pub fn marked_cursor(&self) -> Option<CGRect> {
        let selection = self.get_any("AXSelectedTextMarkerRange").ok()?;
        line_rect(&*self.answer("AXBoundsForTextMarkerRange", &selection).ok()?)
    }

    /// The word before the cursor and where it is, in the same fields.
    pub fn marked_word(&self) -> Option<(String, CGRect)> {
        let selection = self.get_any("AXSelectedTextMarkerRange").ok()?;
        let cursor = self.answer_any("AXStartTextMarkerForTextMarkerRange", &selection).ok()?;
        let word = self.answer_any("AXLeftWordTextMarkerRangeForTextMarker", &cursor).ok()?;
        let text = self.answer::<CFString>("AXStringForTextMarkerRange", &word).ok()?;
        Some((text.to_string(), line_rect(&*self.answer("AXBoundsForTextMarkerRange", &word).ok()?)?))
    }

    /// Where the whole thing is on the screen.
    pub fn frame(&self) -> Option<CGRect> {
        rect(&*self.get("AXFrame").ok()?)
    }

    /// The website that a page belongs to, such as "github.com".
    pub fn website(&self) -> Option<String> {
        self.get::<CFURL>("AXURL").ok()?.host_name().map(|host| host.to_string())
    }

    /// How one character is written: its font, and its size in points.
    /// Browsers often leave out the font, and the size there is the one before zooming.
    pub fn style(&self, at: isize) -> Style {
        let Ok(text) = self.about::<CFAttributedString>("AXAttributedStringForRange", at, 1) else {
            return Style::default();
        };
        if text.length() == 0 {
            return Style::default();
        }
        // SAFETY: there is a character at 0, and the second argument may be left out.
        let Some(style) = (unsafe { text.attributes(0, std::ptr::null_mut()) }) else { return Style::default() };
        let font = entry::<CFDictionary>(&style, "AXFont");
        let font = font.as_deref();
        Style {
            font: font.and_then(|font| Some(entry::<CFString>(font, "AXFontName")?.to_string())),
            size: font.and_then(|font| entry::<CFNumber>(font, "AXFontSize")?.as_f64()).filter(|size| *size > 0.),
        }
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

    /// Switches everything on that a screen reader needs, or off again.
    pub fn describe_all(&self, is_on: bool) {
        // SAFETY: the attribute takes a yes or no, and apps that don't know it refuse it.
        unsafe {
            self.0.set_attribute_value(&CFString::from_static_str("AXEnhancedUserInterface"), CFBoolean::new(is_on));
        }
    }

    /// Makes a browser, or an app built on one, describe its pages. Chromium and Electron do that as soon as somebody
    /// asks the app what it is. It gives the least that there is: names, texts and selections.
    ///
    /// Their own attributes for this, `AXEnhancedUserInterface` and `AXManualAccessibility`, switch on everything that a
    /// screen reader needs after two seconds. Only [`WebCursor`](crate::WebCursor) needs that.
    pub fn wake(&self) {
        self.role();
    }
}

/// How a character is written, as far as the app tells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub font: Option<String>,
    pub size: Option<f64>,
}

fn entry<T: objc2_core_foundation::ConcreteType>(entries: &CFDictionary, key: &'static str) -> Option<CFRetained<T>> {
    let key = CFString::from_static_str(key);
    // SAFETY: these dictionaries have texts as keys and Core Foundation values, and own both while we look.
    let value = unsafe { entries.value((&raw const *key).cast()).cast::<CFType>().as_ref() }?;
    value.retain().downcast().ok()
}

fn rect(value: &AXValue) -> Option<CGRect> {
    let mut rect = CGRect::default();
    // SAFETY: the type says what fits in `rect`, and macOS answers no for a value of another type.
    unsafe { value.value(AXValueType::CGRect, NonNull::from(&mut rect).cast()) }.then_some(rect)
}

/// Chromium answers with a rectangle without a height when it doesn't know a place.
fn line_rect(value: &AXValue) -> Option<CGRect> {
    rect(value).filter(|rect| rect.size.height > 1.)
}

fn elements_of(array: CFRetained<CFArray>) -> Vec<Element> {
    // SAFETY: a list from accessibility holds Core Foundation values, and each is checked below.
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(array) };
    array.iter().filter_map(|value| value.downcast::<AXUIElement>().ok()).map(Element::new).collect()
}

/// Takes over a value that macOS copied for us.
fn owned(out: *const CFType, error: AXError) -> Result<CFRetained<CFType>, AXError> {
    let value = NonNull::new(out.cast_mut()).filter(|_| error == AXError::Success).ok_or(error)?;
    // SAFETY: functions with "copy" in their name hand over ownership.
    Ok(unsafe { CFRetained::from_raw(value) })
}

fn of_type<T: objc2_core_foundation::ConcreteType>(value: CFRetained<CFType>) -> Result<CFRetained<T>, AXError> {
    value.downcast().map_err(|_| AXError::IllegalArgument)
}
