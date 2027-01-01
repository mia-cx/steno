//! The place where text goes: which app, which field, and where in it.
use crate::{
    ax::{Element, Silence},
    ghost, keys, private,
};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSPasteboard, NSRunningApplication, NSWorkspace};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use std::{
    collections::HashSet,
    fmt,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// A running app, by its process and its bundle ID, such as `com.apple.TextEdit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub pid: i32,
    pub id: String,
}

impl App {
    /// The app in front, unless that is Steno.
    pub fn in_front() -> Option<Self> {
        let pid = keys::front_process().filter(|pid| *pid != std::process::id() as i32)?;
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        Some(Self { pid, id: app.bundleIdentifier().map(|id| id.to_string()).unwrap_or_default() })
    }
}

impl App {
    /// What people call it, such as "Safari".
    pub fn name(&self) -> Option<String> {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)?;
        app.localizedName().map(|name| name.to_string())
    }
}

/// Why Steno wrote nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("no other app is in front")]
    NoApp,
    #[error("macOS doesn't let Steno into this app")]
    NoPermission,
    #[error("Steno sees no text field at the cursor")]
    NoField,
    #[error("this is a password field")]
    Password,
    #[error("another app came to the front")]
    AppChanged,
    #[error("the cursor went to another field")]
    FieldChanged,
    #[error("the cursor or the selection moved")]
    SelectionChanged,
    /// See [`Destination::only_beside`].
    #[error("the text at the cursor changed")]
    TextChanged,
    #[error("a key such as Option is still down")]
    KeysHeld,
    #[error("macOS made no key press")]
    NoKeys,
    /// It holds something that Steno couldn't put back, or somebody copied something at that very moment.
    #[error("Steno can't use the clipboard now")]
    NoClipboard,
    /// See [`Destination::insert_if`].
    #[error("the owner stopped it")]
    Stopped,
}

/// What Steno uses of the Mac to write a text. A test brings its own, so that it needs no keys, no focus and not the
/// owner's clipboard.
pub struct Hands {
    pub front_app: Box<dyn Fn() -> Option<App> + Send + Sync>,
    /// Whether this app hides the keyboard, as password fields do.
    pub hides_keys: Box<dyn Fn(&App) -> bool + Send + Sync>,
    pub board: Box<dyn Fn(MainThreadMarker) -> Retained<NSPasteboard> + Send + Sync>,
    pub keys_are_free: Box<dyn Fn() -> bool + Send + Sync>,
    pub paste: Box<dyn Fn(MainThreadMarker) -> bool + Send + Sync>,
    /// Whether the app takes no text straight into this field, whatever it says about that.
    pub is_refused: fn() -> bool,
    pub wait: fn(Duration),
}

impl Hands {
    fn real() -> Self {
        Self {
            front_app: Box::new(App::in_front),
            hides_keys: Box::new(|app| keys::are_hidden_by(app.pid)),
            board: Box::new(|_| NSPasteboard::generalPasteboard()),
            keys_are_free: Box::new(keys::are_free),
            paste: Box::new(keys::paste),
            is_refused: || false,
            wait: std::thread::sleep,
        }
    }
}

/// Where the cursor was when Talk started or a suggestion showed. [`insert`](Self::insert) uses it up, so nothing is
/// ever written twice. Its methods block, so keep it off the main thread.
pub struct Destination {
    pub(crate) app: App,
    pub(crate) spot: Spot,
    /// What has to stand on both sides of it.
    beside: Option<(String, String)>,
    pub(crate) hands: Arc<Hands>,
}

/// The app alone, so that a log never shows more by accident.
impl fmt::Debug for Destination {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Destination").finish_non_exhaustive()
    }
}

/// A field that can be recognised later. Without one, nobody can tell whether the cursor is in the same place still.
#[derive(Clone, PartialEq)]
pub(crate) struct Spot {
    pub field: Element,
    pub selection: (isize, isize),
}

impl From<Silence> for Refusal {
    fn from(silence: Silence) -> Self {
        match silence {
            Silence::NotAllowed => Self::NoPermission,
            Silence::Unclear => Self::NoField,
        }
    }
}

/// Reading can start in the middle of an emoji, which leaves half a character at the edge.
const HALF: char = char::REPLACEMENT_CHARACTER;

impl Spot {
    /// `known` is the field from before, if there is one. Then nothing has to be searched while it still has the focus.
    fn look(app: &App, hands: &Hands, known: Option<&Element>) -> Result<Self, Refusal> {
        if (hands.hides_keys)(app) {
            return Err(Refusal::Password);
        }
        let app = Element::app(app.pid);
        let named = app.focused()?.filter(|named| named.role().is_some_and(|role| !is_around_fields(&role)));
        let known = || known.filter(|field| field.is_focused()).cloned();
        let field = named.or_else(known).or_else(|| app.focused_in_page()).ok_or(Refusal::NoField)?;
        if field.is_password()? {
            return Err(Refusal::Password);
        }
        let role = field.role().ok_or(Refusal::NoField)?;
        let selection = field.selection().filter(|_| takes_text(&field, &role)).ok_or(Refusal::NoField)?;
        Ok(Self { field, selection })
    }

    /// The text on both sides of the selection.
    fn beside(&self) -> Option<(String, String)> {
        beside(&self.field, self.selection.0, self.selection.0 + self.selection.1)
    }
}

/// How much of the text on each side is compared, in UTF-16 units.
const SIDE: isize = 200;

/// As much of these texts as is compared: always the same length, unless the field itself ends there. So a text that lost
/// something is another one.
#[doc(hidden)]
pub fn stretch(before: &str, after: &str) -> (String, String) {
    let (before, after): (Vec<_>, Vec<_>) = (before.encode_utf16().collect(), after.encode_utf16().collect());
    let before = String::from_utf16_lossy(&before[before.len().saturating_sub(SIDE as usize)..]);
    let after = String::from_utf16_lossy(&after[..after.len().min(SIDE as usize)]);
    (before.trim_start_matches(HALF).into(), after.trim_end_matches(HALF).into())
}

pub(crate) fn beside(field: &Element, start: isize, end: isize) -> Option<(String, String)> {
    Some((field.read(start - SIDE, start)?, field.read(end, end + SIDE)?))
}

/// Some apps only name what is around all their fields, and then one looks like another.
fn is_around_fields(role: &str) -> bool {
    matches!(role, "AXWebArea" | "AXWindow" | "AXApplication" | "AXScrollArea")
}

fn takes_text(field: &Element, role: &str) -> bool {
    matches!(role, "AXTextArea" | "AXTextField" | "AXComboBox") || field.takes_a_write()
}

/// Apps that got their time to describe their pages. It happens once for each process.
static WOKEN: Mutex<Option<HashSet<i32>>> = Mutex::new(None);

impl Destination {
    /// Fixes the place where the cursor is now. It has to be a text field that Steno can recognise later, or else this
    /// refuses, and the text is better copied. The first time in an app that shows no field, this waits up to 0.8
    /// seconds, because apps built on web technology describe their pages only when asked.
    pub fn at_cursor() -> Result<Self, Refusal> {
        Self::with_hands(Hands::real())
    }

    #[doc(hidden)]
    pub fn with_hands(hands: Hands) -> Result<Self, Refusal> {
        const WAKE: Duration = Duration::from_millis(800);
        const LOOK_AGAIN: Duration = Duration::from_millis(40);
        let app = (hands.front_app)().ok_or(Refusal::NoApp)?;
        Element::app(app.pid).wake();
        let mut spot = Spot::look(&app, &hands, None);
        let is_found = |spot: &Result<Spot, Refusal>| spot.as_ref().err() != Some(&Refusal::NoField);
        if !is_found(&spot) && WOKEN.lock().expect("no panic inside").get_or_insert_default().insert(app.pid) {
            let started = Instant::now();
            while !is_found(&spot) && started.elapsed() < WAKE {
                (hands.wait)(LOOK_AGAIN);
                spot = Spot::look(&app, &hands, None);
            }
        }
        Ok(Self { app, spot: spot?, beside: None, hands: Arc::new(hands) })
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    /// Tells this field from every other one that is open now, as [`Around::field`] does.
    pub fn field(&self) -> String {
        self.spot.field.id()
    }

    /// From now on this is only the same place while this text is beside the cursor. A cursor that stands where it was says
    /// nothing about a letter that became another one.
    pub fn only_beside(&mut self, around: &Around) {
        self.beside = Some(stretch(&around.before, &around.after));
    }

    /// Whether the app, the field and the selection are the same still, and it is no password field.
    pub fn check(&self) -> Result<(), Refusal> {
        self.check_app()?;
        let now = Spot::look(&self.app, &self.hands, Some(&self.spot.field))?;
        if now.field != self.spot.field {
            return Err(Refusal::FieldChanged);
        }
        if now.selection != self.spot.selection {
            return Err(Refusal::SelectionChanged);
        }
        let Some(beside) = &self.beside else { return Ok(()) };
        let (before, after) = self.spot.beside().ok_or(Refusal::NoField)?;
        if stretch(&before, &after) == *beside { Ok(()) } else { Err(Refusal::TextChanged) }
    }

    /// The part of the check that takes no time, for right before the keys go out.
    pub(crate) fn check_app(&self) -> Result<(), Refusal> {
        if (self.hands.front_app)().as_ref() != Some(&self.app) {
            return Err(Refusal::AppChanged);
        }
        if (self.hands.hides_keys)(&self.app) { Err(Refusal::Password) } else { Ok(()) }
    }

    /// The text around the cursor, for Tab. Nobody gets it when the field turned into one for a password meanwhile.
    pub fn around(&self) -> Result<Around, Refusal> {
        self.check_secret()?;
        let around = self.read().ok_or(Refusal::NoField);
        self.check_secret()?;
        around
    }

    fn check_secret(&self) -> Result<(), Refusal> {
        let is_secret = (self.hands.hides_keys)(&self.app) || self.spot.field.is_password()?;
        if is_secret { Err(Refusal::Password) } else { Ok(()) }
    }

    fn read(&self) -> Option<Around> {
        /// Enough for a page of text before the cursor, in UTF-16 units.
        const BEFORE: isize = 4_000;
        const AFTER: isize = 1_000;
        let (field, (at, length)) = (&self.spot.field, self.spot.selection);
        let end = at + length;
        // The start moves in steps, so that typing in a long text doesn't change it at every letter.
        let start = (at - BEFORE).max(0) / AFTER * AFTER;
        let hints = ["AXTitle", "AXDescription", "AXPlaceholderValue"].map(|name| field.text(name).unwrap_or_default());
        let before: String = field.read(start, at)?.trim_start_matches(HALF).into();
        let after: String = field.read(end, end + AFTER)?.trim_end_matches(HALF).into();
        let outside = self.outside();
        let is_right_to_left = is_right_to_left(&before, &after);
        let caret = if length > 0 { None } else { caret(field, at, is_right_to_left) };
        // A cursor that was scrolled out of sight is nowhere.
        let caret = caret.filter(|caret| outside.visible.is_none_or(|visible| holds(visible, *caret)));
        Some(Around {
            field: field.id(),
            writing: caret.map(|caret| Writing::look(field, at, caret, outside.visible, is_right_to_left)),
            selected: if length > 0 { field.read(at, end)? } else { String::new() },
            is_composing: field.is_composing(),
            role: role(field),
            is_web_page: outside.is_web_page,
            website: outside.website,
            is_private: outside.is_private,
            hints: hints.into_iter().filter(|hint| !hint.is_empty()).collect(),
            caret,
            before,
            after,
        })
    }

    /// See [`Around::is_private`].
    pub fn is_private(&self) -> bool {
        self.outside().is_private
    }

    pub(crate) fn is_in_web_page(&self) -> bool {
        self.parents().any(|(role, _)| role == "AXWebArea")
    }

    /// The field and everything around it, up to the window.
    fn parents(&self) -> impl Iterator<Item = (String, Element)> {
        /// Deeper than any page seen. It also stops a loop in a broken tree.
        const DEEPEST: usize = 128;
        let mut is_window = false;
        std::iter::successors(Some(self.spot.field.clone()), Element::parent)
            .take(DEEPEST)
            .map(|element| (element.role().unwrap_or_default(), element))
            .take_while(move |(role, _)| {
                !std::mem::replace(&mut is_window, role == "AXWindow" || role == "AXApplication")
            })
    }

    /// Where the window of this field is on the screen, and the part of the field that shows. A sheet or a popover is a window
    /// of its own on the screen, and covers the one that it belongs to.
    pub(crate) fn frames(&self) -> Option<(CGRect, CGRect)> {
        let is_window = |role: &str| matches!(role, "AXSheet" | "AXPopover" | "AXWindow");
        let window = self.parents().find(|(role, _)| is_window(role))?.1.frame()?;
        Some((window, self.outside().visible?))
    }

    fn outside(&self) -> Outside {
        let mut outside = Outside { visible: self.spot.field.frame(), ..Outside::default() };
        let mut is_in_page = false;
        let mut title = None;
        for (role, element) in self.parents() {
            // These cut off what is inside them. A page itself is as long as its content, and what is around it isn't.
            if is_in_page || matches!(role.as_str(), "AXScrollArea" | "AXWindow") {
                outside.visible = match (outside.visible, element.frame()) {
                    (Some(a), Some(b)) => Some(overlap(a, b)),
                    (a, b) => a.or(b),
                };
            }
            is_in_page = role == "AXWebArea";
            if is_in_page {
                outside.is_web_page = true;
                // The outermost page is the one in the address bar.
                outside.website = element.website().or(outside.website);
            }
            if role == "AXWindow" {
                title = element.text("AXTitle");
            }
        }
        outside.is_private = private::is_private(&self.app.id, title.as_deref());
        outside
    }
}

/// What is around a field.
#[derive(Default)]
struct Outside {
    is_web_page: bool,
    website: Option<String>,
    is_private: bool,
    /// The part of the field that isn't scrolled away or behind an edge.
    visible: Option<CGRect>,
}

pub(crate) fn overlap(a: CGRect, b: CGRect) -> CGRect {
    let (left, top) = (a.origin.x.max(b.origin.x), a.origin.y.max(b.origin.y));
    let right = (a.origin.x + a.size.width).min(b.origin.x + b.size.width);
    let bottom = (a.origin.y + a.size.height).min(b.origin.y + b.size.height);
    CGRect::new(CGPoint::new(left, top), CGSize::new((right - left).max(0.), (bottom - top).max(0.)))
}

/// Whether the middle of the cursor is inside.
fn holds(area: CGRect, caret: Caret) -> bool {
    /// A cursor at the very edge still counts.
    const SLACK: f64 = 2.;
    let middle = caret.y + caret.height / 2.;
    (area.origin.x - SLACK..=area.origin.x + area.size.width + SLACK).contains(&caret.x)
        && (area.origin.y..=area.origin.y + area.size.height).contains(&middle)
}

/// Which way the line with the cursor runs. The first letter that has a direction decides, as in every text system.
fn is_right_to_left(before: &str, after: &str) -> bool {
    let line = before.rsplit('\n').next().unwrap_or_default().chars().chain(after.chars().take_while(|c| *c != '\n'));
    let direction = |c: char| match c {
        // Hebrew, Arabic and their relatives.
        '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}' => Some(true),
        c if c.is_alphabetic() => Some(false),
        _ => None,
    };
    line.filter_map(direction).next().unwrap_or(false)
}

/// How the text at the cursor is written, so that a suggestion can look like it.
#[derive(Clone, Debug, PartialEq)]
pub struct Writing {
    /// `None` when the app doesn't tell, as most web pages.
    pub font: Option<String>,
    /// In points, as they are on the screen.
    pub size: f64,
    /// Extra space after every letter, for a font that is wider or narrower than the one that Steno draws with.
    pub spacing: f64,
    pub is_right_to_left: bool,
    /// How far it is from the cursor to the edge of the field.
    pub room: f64,
}

impl Writing {
    fn look(field: &Element, at: isize, caret: Caret, visible: Option<CGRect>, is_right_to_left: bool) -> Self {
        /// Fields keep a little distance between the text and their edge.
        const EDGE: f64 = 4.;
        /// More words than this rarely stand on one line, and one of them says enough.
        const SAMPLE: isize = 12;
        let style = field.style((at - 1).max(0));
        let word = || {
            let start = (at - SAMPLE).max(0);
            let rect = field.bounds(start, at - start).filter(|rect| rect.size.height < caret.height * 1.5)?;
            Some((field.read(start, at)?, rect))
        };
        let word = word().or_else(|| field.marked_word()).map(|(text, rect)| (text, rect.size.width));
        let (size, spacing) = ghost::fit(style.font.as_deref(), style.size, caret.height, word);
        let (left, right) = visible.map_or((f64::MIN, f64::MAX), |v| (v.origin.x, v.origin.x + v.size.width));
        let room = if is_right_to_left { caret.x - left } else { right - caret.x } - EDGE;
        Self { font: style.font, size, spacing, is_right_to_left, room }
    }
}

/// What Tab needs to know about the place of the cursor.
#[derive(Clone, PartialEq)]
pub struct Around {
    /// Tells this field from every other one that is open now.
    pub field: String,
    /// The text before the selection or the cursor, up to about a page.
    pub before: String,
    pub selected: String,
    pub after: String,
    /// Whether letters are still being put together, as for Japanese or an accent. `None` when the app doesn't say.
    pub is_composing: Option<bool>,
    pub role: Role,
    pub is_web_page: bool,
    /// The field's title, description and placeholder, such as "Add a comment".
    pub hints: Vec<String>,
    /// The website, such as "github.com".
    pub website: Option<String>,
    /// Whether it is in a private browser window, or can be. Nothing from there may stay.
    pub is_private: bool,
    /// `None` when text is selected, in an empty field, out of sight, and where the app doesn't say. In a browser,
    /// [`WebCursor`](crate::WebCursor) makes it say so.
    pub caret: Option<Caret>,
    /// Is there whenever `caret` is.
    pub writing: Option<Writing>,
}

/// Leaves out the text, so that a log never shows it by accident.
impl fmt::Debug for Around {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Around").field("role", &self.role).finish_non_exhaustive()
    }
}

/// Makes a browser, or an app built on one, tell where its cursor is, until this is dropped. For Tab only, in an app
/// where Tab may work and [`Around::caret`] is missing in a web page. Keep it for as long as Tab follows that app, because
/// it takes about two seconds each time.
///
/// Chromium has no lighter way on the Mac than what a screen reader needs. On a page with 4,000 messages that takes up to
/// 80 MB, and typing stays about as fast. With VoiceOver on, everything is there already, and this does nothing.
pub struct WebCursor(Option<Element>);

impl WebCursor {
    pub fn of(app: &App) -> Self {
        // Turning it off later would leave a blind person without a browser.
        let app = (!NSWorkspace::sharedWorkspace().isVoiceOverEnabled()).then(|| Element::app(app.pid));
        if let Some(app) = &app {
            app.describe_all(true);
        }
        Self(app)
    }
}

impl Drop for WebCursor {
    fn drop(&mut self) {
        if let Some(app) = &self.0 {
            app.describe_all(false);
        }
    }
}

/// What macOS says a field is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// More lines, such as a document or a message.
    TextArea,
    /// One line, such as a title or an address.
    TextField,
    SearchField,
    ComboBox,
    /// Anything else that takes text, mostly in web pages.
    Editable,
    /// The app doesn't say that it takes text.
    Other,
}

fn role(field: &Element) -> Role {
    if field.text("AXSubrole").is_some_and(|role| role == "AXSearchField") {
        return Role::SearchField;
    }
    match field.role().as_deref() {
        Some("AXTextArea") => Role::TextArea,
        Some("AXTextField") => Role::TextField,
        Some("AXComboBox") => Role::ComboBox,
        _ if field.takes_a_write() => Role::Editable,
        _ => Role::Other,
    }
}

/// The text cursor on the screen, in points from the top left of the main screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub x: f64,
    pub y: f64,
    pub height: f64,
}

fn caret(field: &Element, at: isize, is_right_to_left: bool) -> Option<Caret> {
    let left = |rect: CGRect| Caret { x: rect.origin.x, y: rect.origin.y, height: rect.size.height };
    let right = |rect: CGRect| Caret { x: rect.origin.x + rect.size.width, ..left(rect) };
    // The side of a character where the next one comes.
    let end = |rect| if is_right_to_left { left(rect) } else { right(rect) };
    if let Some(cursor) = field.bounds(at, 0) {
        return on_its_line(field, at, end(cursor));
    }
    if let Some(cursor) = field.marked_cursor() {
        return Some(end(cursor));
    }
    if at > 0
        && let Some(before) = field.bounds(at - 1, 1)
    {
        return Some(end(before));
    }
    field.bounds(at, 1).map(|after| if is_right_to_left { right(after) } else { left(after) })
}

/// Corrects the height of a cursor position. For an empty range, macOS's own text fields (TextEdit, Notes) answer
/// exactly one line too high. For a real character they answer correctly, so a neighbour shows the error.
fn on_its_line(field: &Element, at: isize, cursor: Caret) -> Option<Caret> {
    /// Rounding between two answers about the same spot, in points.
    const SLACK: f64 = 2.;
    let neighbour = (at - 1).max(0);
    let Some(character) = field.bounds(neighbour, 1).filter(|character| at > 0 || character.size.width > 0.) else {
        // An empty field has nothing to compare with.
        return (at > 0).then_some(cursor);
    };
    let sides = [character.origin.x, character.origin.x + character.size.width];
    if at > 0 && sides.iter().any(|side| (side - cursor.x).abs() <= SLACK) {
        return Some(Caret { y: character.origin.y, height: character.size.height, ..cursor });
    }
    // The neighbour is on another line, such as after a line break. Its own error is the same as the cursor's.
    let error = field.bounds(neighbour, 0).map_or(0., |start| character.origin.y - start.origin.y);
    let is_a_line = (error - cursor.height).abs() <= SLACK;
    Some(Caret { y: cursor.y + if is_a_line { error } else { 0. }, ..cursor })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_that_lost_or_got_something_is_another_one() {
        let long = "tomorrow we meet ".repeat(30);
        let same = |one: (&str, &str), other: (&str, &str)| stretch(one.0, one.1) == stretch(other.0, other.1);
        for (before, after) in [("we meet", " tomorrow"), (&long, &long), ("", "")] {
            assert!(same((before, after), (before, after)));
            assert!(!same((before, after), (&format!("{before}!"), after)));
            assert!(!same((before, after), (before, &format!("!{after}"))));
            if !after.is_empty() {
                assert!(!same((before, after), (before, "")) && !same((before, after), ("", after)));
                assert!(!same((before, after), (before, &after[1..])));
            }
        }
        // Reading can begin in the middle of an emoji.
        let (_, end) = long.split_at(long.len() - 199);
        let read = format!("\u{FFFD}{end}");
        assert!(same((&format!("🌷{end}"), ""), (&read, "")));
    }
}
