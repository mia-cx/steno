//! The only way in which Tab looks at another app.
//!
//! Tab reads what the owner types, everywhere. So whether it may look is decided here, before anything is asked of the
//! app, and a test can count every question.
use super::parts::{Rules, Seen, What};
use crate::state::AppRule;
use std::sync::{
    PoisonError, RwLock, RwLockReadGuard,
    atomic::{AtomicU64, Ordering},
};
use steno_mac::{App, Around, Line, Refusal};
use steno_tab::{Field, Focus, Place, Role, field_kind};

/// Where macOS itself asks for passwords. No rule lets Tab in there.
const NEVER: [&str; 3] = ["com.apple.loginwindow", "com.apple.SecurityAgent", "com.apple.LocalAuthentication.UIAgent"];

/// The fields of other apps.
pub trait Fields: Send + Sync + 'static {
    /// One field, with the cursor where it was.
    type Field;
    /// The app in front, unless that is Steno. This reads nothing in it.
    fn front(&self) -> Option<AppRule>;
    /// The field with the cursor. For a password field this is an error, before any of its text is read.
    fn find(&self) -> Result<Self::Field, Refusal>;
    fn app_of(&self, field: &Self::Field) -> App;
    /// The text at the cursor. An error when it is a password field, right before its text is read and right after.
    fn read(&self, field: &mut Self::Field) -> Result<Around, Refusal>;
    /// Whether it is in a private browser window, as in [`Around::is_private`].
    fn is_private(&self, field: &Self::Field) -> bool;
    /// Tells this field from every other one, as in [`Around::field`].
    fn name(&self, field: &Self::Field) -> String;
    /// The text in the window around it, from a picture.
    fn read_window(&self, field: &Self::Field) -> Result<Vec<Line>, Refusal>;
}

pub struct Eyes<F> {
    gate: RwLock<Gate>,
    /// Goes up with every look that somebody asks for.
    count: AtomicU64,
    pub fields: F,
}

#[derive(Default)]
struct Gate {
    /// `None` while Tab is off or pauses.
    rules: Option<Rules>,
    /// The first look with these rules.
    since: u64,
}

impl<F: Fields> Eyes<F> {
    pub fn new(fields: F) -> Self {
        Self { gate: RwLock::default(), count: AtomicU64::new(0), fields }
    }

    /// Gives the number of the first look with these rules. One that is on its way finds nothing any more.
    pub fn allow(&self, rules: Option<Rules>) -> u64 {
        let mut gate = self.gate.write().unwrap_or_else(PoisonError::into_inner);
        *gate = Gate { rules, since: self.next() };
        gate.since
    }

    /// The number of a look that begins after this.
    pub fn next(&self) -> u64 {
        self.count.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn gate(&self) -> RwLockReadGuard<'_, Gate> {
        self.gate.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether Tab may look into this app at all.
    pub fn may_see(&self, app: &str) -> bool {
        !NEVER.contains(&app) && self.gate().rules.as_ref().is_some_and(|rules| rules.allow(app))
    }

    /// `None` while Tab is off, and when the rules changed meanwhile.
    pub fn look(&self) -> Option<Seen<F::Field>> {
        let number = self.count.load(Ordering::SeqCst);
        self.gate().rules.as_ref()?;
        let app = self.fields.front();
        let what = match &app {
            Some(app) if self.may_see(&app.id) => self.read(app, number),
            _ => What::Elsewhere,
        };
        self.is_current(number).then_some(Seen { number, app, what })
    }

    /// The text in the window around the field with the cursor, and the name of that field. A password field, a private
    /// browser window, an app where Tab is off and Steno itself get no picture. That is asked again after the picture, because
    /// it can all change meanwhile.
    pub fn look_around(&self) -> Option<(String, Vec<Line>)> {
        let number = self.count.load(Ordering::SeqCst);
        let may_read =
            |app: &str| self.gate().rules.as_ref().is_some_and(|rules| rules.reads_windows) && self.may_see(app);
        let field = || {
            let app = self.fields.front().filter(|app| may_read(&app.id))?;
            let field = self.fields.find().ok()?;
            let is_allowed = self.fields.app_of(&field).id == app.id && self.is_current(number) && may_read(&app.id);
            let is_allowed = is_allowed && !self.fields.is_private(&field);
            is_allowed.then(|| ((app.id, self.fields.name(&field)), field))
        };
        let (place, before) = field()?;
        let lines = self.fields.read_window(&before).ok()?;
        field().filter(|(now, _)| *now == place).map(|_| (place.1, lines))
    }

    /// Whether a look with this number still goes by the rules of now.
    fn is_current(&self, number: u64) -> bool {
        self.gate().since <= number
    }

    fn read(&self, app: &AppRule, number: u64) -> What<F::Field> {
        let read = || {
            let mut field = self.fields.find()?;
            let there = self.fields.app_of(&field);
            // Another app can have come to the front since.
            if there.id != app.id {
                return Err(Refusal::AppChanged);
            }
            // Finding it can take a while, and this is the last moment before its text is read.
            if !self.is_current(number) || !self.may_see(&app.id) {
                return Err(Refusal::Stopped);
            }
            let around = self.fields.read(&mut field)?;
            Ok((there, field, around))
        };
        match read() {
            Err(Refusal::Password) => What::Elsewhere,
            Err(_) => What::Nothing,
            Ok((there, place, around)) => match focus(&there, &app.name, &around) {
                Some(focus) => What::Field { focus: Box::new(focus), around: Box::new(around), place },
                None => What::Nothing,
            },
        }
    }
}

/// The field in the words of the rules. `None` for a kind of field that needs no suggestions.
fn focus(app: &App, name: &str, around: &Around) -> Option<Focus> {
    let role = match around.role {
        steno_mac::Role::TextArea => Role::TextArea,
        steno_mac::Role::TextField => Role::TextField,
        steno_mac::Role::SearchField => Role::SearchField,
        steno_mac::Role::ComboBox => Role::ComboBox,
        steno_mac::Role::Editable => Role::Editable,
        steno_mac::Role::Other => Role::Other,
    };
    let hints: Vec<&str> = around.hints.iter().map(String::as_str).collect();
    let kind = field_kind(role, around.is_web_page, &hints)?;
    let (app, app_name) = (Some(app.id.clone()), Some(name.to_owned()));
    let place = Place { app, app_name, website: around.website.clone(), kind, is_private: around.is_private };
    let (before, selected, after) = (around.before.clone(), around.selected.clone(), around.after.clone());
    let composing = around.is_composing == Some(true);
    Some(Focus { id: around.field.clone(), place, field: Field { before, selected, after }, composing })
}
