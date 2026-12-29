//! The place where text goes: which app, which field, and where in it.
use crate::{
    ax::{Element, Silence},
    keys,
};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSPasteboard, NSRunningApplication};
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
        let pid = keys::front_process().filter(|pid| *pid != std::process::id() as i32)?;
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        Some(Self { pid, id: app.bundleIdentifier().map(|id| id.to_string()).unwrap_or_default() })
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
    #[error("a key such as Option is still down")]
    KeysHeld,
    #[error("macOS made no key press")]
    NoKeys,
    /// It holds something that Steno couldn't put back, or somebody copied something at that very moment.
    #[error("Steno can't use the clipboard now")]
    NoClipboard,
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
        Ok(Self { app, spot: spot?, hands: Arc::new(hands) })
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    /// Whether the app, the field and the selection are the same still, and it is no password field.
    pub fn check(&self) -> Result<(), Refusal> {
        self.check_app()?;
        let now = Spot::look(&self.app, &self.hands, Some(&self.spot.field))?;
        if now.field != self.spot.field {
            return Err(Refusal::FieldChanged);
        }
        if now.selection != self.spot.selection { Err(Refusal::SelectionChanged) } else { Ok(()) }
    }

    /// The part of the check that takes no time, for right before the keys go out.
    pub(crate) fn check_app(&self) -> Result<(), Refusal> {
        if (self.hands.front_app)().as_ref() != Some(&self.app) {
            return Err(Refusal::AppChanged);
        }
        if (self.hands.hides_keys)(&self.app) { Err(Refusal::Password) } else { Ok(()) }
    }

    /// The text around the cursor, for Tab. `None` when the field can't be read.
    pub fn around(&self) -> Option<Around> {
        /// Enough for a page of text before the cursor, in UTF-16 units.
        const BEFORE: isize = 4_000;
        const AFTER: isize = 1_000;
        let (field, (at, length)) = (&self.spot.field, self.spot.selection);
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
        std::iter::successors(Some(self.spot.field.clone()), Element::parent)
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
