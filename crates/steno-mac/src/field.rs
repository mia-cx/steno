//! The place where text goes: which app, which field, and where in it.
use crate::{ax::Element, keys};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSPasteboard, NSWorkspace};
use objc2_core_foundation::CGRect;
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
        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        let pid = app.processIdentifier();
        let id = app.bundleIdentifier().map(|id| id.to_string()).unwrap_or_default();
        (pid != std::process::id() as i32).then_some(Self { pid, id })
    }
}

/// Why Steno wrote nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("no other app is in front")]
    NoApp,
    #[error("macOS doesn't let Steno into this app")]
    NoPermission,
    #[error("the cursor is not in a text field")]
    NoField,
    #[error("this is a password field")]
    Password,
    #[error("another app came to the front")]
    AppChanged,
    #[error("the cursor went to another field")]
    FieldChanged,
    #[error("the cursor or the selection moved")]
    SelectionChanged,
    #[error("a key such as Option is still down")]
    KeysHeld,
    #[error("macOS made no key press")]
    NoKeys,
    #[error("Steno can't put the clipboard back later")]
    NoClipboard,
}

/// What Steno uses of the Mac to write a text. A test brings its own, so that it needs no keys, no focus and not the
/// owner's clipboard.
pub struct Hands {
    pub front_app: Box<dyn Fn() -> Option<App> + Send + Sync>,
    pub board: Box<dyn Fn(MainThreadMarker) -> Retained<NSPasteboard> + Send + Sync>,
    pub keys_are_free: Box<dyn Fn() -> bool + Send + Sync>,
    pub paste: Box<dyn Fn(MainThreadMarker) -> bool + Send + Sync>,
    pub wait: fn(Duration),
}

impl Hands {
    fn real() -> Self {
        Self {
            front_app: Box::new(App::in_front),
            board: Box::new(|_| NSPasteboard::generalPasteboard()),
            keys_are_free: Box::new(keys::are_free),
            paste: Box::new(keys::paste),
            wait: std::thread::sleep,
        }
    }
}

/// Where the cursor was when Talk started or a suggestion showed. [`insert`](Self::insert) uses it up, so nothing is
/// ever written twice. Its methods block, so keep it off the main thread.
pub struct Destination {
    pub(crate) app: App,
    pub(crate) spot: Spot,
    pub(crate) hands: Arc<Hands>,
}

/// The app alone, so that a log never shows more by accident.
impl fmt::Debug for Destination {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Destination").finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct Spot {
    /// `None` when the app doesn't say what has the focus. Pasting often works there still.
    pub field: Option<Element>,
    pub selection: Option<(isize, isize)>,
}

impl Spot {
    fn look(app: &App) -> Result<Self, Refusal> {
        let Some(field) = Element::app(app.pid).focused().map_err(|_| Refusal::NoPermission)? else {
            // A field that stays hidden while some app hides the keyboard is most likely for a password.
            let is_hidden = keys::secure_input_is_on();
            return if is_hidden { Err(Refusal::Password) } else { Ok(Self { field: None, selection: None }) };
        };
        if field.is_password() {
            return Err(Refusal::Password);
        }
        let role = field.role();
        let role = role.as_deref().unwrap_or("AXUnknown");
        if !takes_text(&field, role) && !says_little(role) {
            return Err(Refusal::NoField);
        }
        Ok(Self { selection: field.selection(), field: Some(field) })
    }

    fn is_text_field(&self) -> bool {
        self.field.as_ref().is_some_and(|field| takes_text(field, &field.role().unwrap_or_default()))
    }
}

fn takes_text(field: &Element, role: &str) -> bool {
    matches!(role, "AXTextArea" | "AXTextField" | "AXComboBox") || field.takes_a_write()
}

/// What apps report when they don't describe their own fields, such as terminals and games. A button or a list, on the
/// other hand, surely isn't a text field.
fn says_little(role: &str) -> bool {
    matches!(role, "AXApplication" | "AXWindow" | "AXGroup" | "AXScrollArea" | "AXWebArea" | "AXUnknown")
}

/// Apps that got their time to describe their pages. It happens once for each process.
static WOKEN: Mutex<Option<HashSet<i32>>> = Mutex::new(None);

impl Destination {
    /// Fixes the place where the cursor is now. The first time in an app that shows no field, this waits up to 0.8
    /// seconds, because apps built on web technology describe their pages only when asked.
    pub fn at_cursor() -> Result<Self, Refusal> {
        Self::with_hands(Hands::real())
    }

    #[doc(hidden)]
    pub fn with_hands(hands: Hands) -> Result<Self, Refusal> {
        const WAKE: Duration = Duration::from_millis(800);
        const LOOK_AGAIN: Duration = Duration::from_millis(40);
        let app = (hands.front_app)().ok_or(Refusal::NoApp)?;
        let mut spot = Spot::look(&app);
        let is_found = |spot: &Result<Spot, Refusal>| match spot {
            Ok(spot) => spot.is_text_field(),
            Err(refusal) => *refusal != Refusal::NoField,
        };
        if !is_found(&spot) && WOKEN.lock().expect("no panic inside").get_or_insert_default().insert(app.pid) {
            Element::app(app.pid).wake();
            let started = Instant::now();
            while !is_found(&spot) && started.elapsed() < WAKE {
                (hands.wait)(LOOK_AGAIN);
                spot = Spot::look(&app);
            }
        }
        Ok(Self { app, spot: spot?, hands: Arc::new(hands) })
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    /// Whether the app, the field and the selection are the same still, and it is no password field.
    pub fn check(&self) -> Result<(), Refusal> {
        if (self.hands.front_app)().as_ref() != Some(&self.app) {
            return Err(Refusal::AppChanged);
        }
        let now = Spot::look(&self.app)?;
        if now.field != self.spot.field {
            return Err(Refusal::FieldChanged);
        }
        if now.selection != self.spot.selection { Err(Refusal::SelectionChanged) } else { Ok(()) }
    }

    /// The text around the cursor, for Tab. `None` when the field can't be read.
    pub fn around(&self) -> Option<Around> {
        /// Enough for a page of text before the cursor, in UTF-16 units.
        const BEFORE: isize = 4_000;
        const AFTER: isize = 1_000;
        let field = self.spot.field.as_ref()?;
        let (at, length) = self.spot.selection?;
        let end = at + length;
        // The start moves in steps, so that typing in a long text doesn't change it at every letter.
        let start = (at - BEFORE).max(0) / AFTER * AFTER;
        // Reading can start in the middle of an emoji, which leaves half a character at the edge.
        let half = char::REPLACEMENT_CHARACTER;
        let hints = ["AXTitle", "AXDescription", "AXPlaceholderValue"].map(|name| field.text(name).unwrap_or_default());
        Some(Around {
            field: field.id(),
            before: field.read(start, at)?.trim_start_matches(half).into(),
            selected: if length > 0 { field.read(at, end)? } else { String::new() },
            after: field.read(end, end + AFTER)?.trim_end_matches(half).into(),
            is_composing: field.is_composing(),
            role: role(field),
            is_web_page: self.is_in_web_page(),
            hints: hints.into_iter().filter(|hint| !hint.is_empty()).collect(),
            caret: if length == 0 { caret(field, at) } else { None },
        })
    }

    pub(crate) fn is_in_web_page(&self) -> bool {
        /// Deeper than any page seen. It also stops a loop in a broken tree.
        const DEEPEST: usize = 128;
        std::iter::successors(self.spot.field.clone(), Element::parent)
            .take(DEEPEST)
            .map(|element| element.role().unwrap_or_default())
            .take_while(|role| !matches!(role.as_str(), "AXWindow" | "AXApplication"))
            .any(|role| role == "AXWebArea")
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
    /// `None` when text is selected, in an empty field, and where the app doesn't say.
    pub caret: Option<Caret>,
}

/// Leaves out the text, so that a log never shows it by accident.
impl fmt::Debug for Around {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Around").field("role", &self.role).finish_non_exhaustive()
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

fn caret(field: &Element, at: isize) -> Option<Caret> {
    let ends = |rect: CGRect| Caret { x: rect.origin.x + rect.size.width, y: rect.origin.y, height: rect.size.height };
    let starts = |rect: CGRect| Caret { x: rect.origin.x, y: rect.origin.y, height: rect.size.height };
    if let Some(cursor) = field.bounds(at, 0) {
        return on_its_line(field, at, ends(cursor));
    }
    if at > 0
        && let Some(before) = field.bounds(at - 1, 1)
    {
        return Some(ends(before));
    }
    field.bounds(at, 1).map(starts)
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
    if at > 0 && (character.origin.x + character.size.width - cursor.x).abs() <= SLACK {
        return Some(Caret { y: character.origin.y, height: character.size.height, ..cursor });
    }
    // The neighbour is on another line, such as after a line break. Its own error is the same as the cursor's.
    let error = field.bounds(neighbour, 0).map_or(0., |start| character.origin.y - start.origin.y);
    let is_a_line = (error - cursor.height).abs() <= SLACK;
    Some(Caret { y: cursor.y + if is_a_line { error } else { 0. }, ..cursor })
}
