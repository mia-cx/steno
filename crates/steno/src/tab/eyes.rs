//! The only way in which Tab looks at another app.
//!
//! Tab reads what the owner types, everywhere. So whether it may look is decided here, before anything is asked of the
//! app, and a test can count every question.
use super::parts::{Rules, Seen, What};
use crate::state::AppRule;
use std::sync::{Mutex, PoisonError, RwLock};
use steno_mac::{App, Around, Refusal};
use steno_tab::{Field, Focus, Place, Role, field_kind};

/// Where macOS itself asks for passwords. No rule lets Tab in there.
const NEVER: [&str; 3] = ["com.apple.loginwindow", "com.apple.SecurityAgent", "com.apple.LocalAuthentication.UIAgent"];

/// The fields of other apps.
pub trait Fields: Send + Sync + 'static {
    type Field;
    /// The app in front, unless that is Steno. This reads nothing in it.
    fn front(&self) -> Option<AppRule>;
    /// The field with the cursor. For a password field this is an error, before any of its text is read.
    fn find(&self) -> Result<Self::Field, Refusal>;
    fn app_of(&self, field: &Self::Field) -> App;
    /// The text at the cursor.
    fn read(&self, field: &Self::Field) -> Option<Around>;
}

pub struct Eyes<F> {
    /// `None` while Tab is off or pauses.
    rules: RwLock<Option<Rules>>,
    pub fields: F,
    /// Whoever looks and says what is there has this meanwhile.
    pub turn: Mutex<()>,
}

impl<F: Fields> Eyes<F> {
    pub fn new(fields: F) -> Self {
        Self { rules: RwLock::default(), fields, turn: Mutex::default() }
    }

    pub fn allow(&self, rules: Option<Rules>) {
        *self.rules.write().unwrap_or_else(PoisonError::into_inner) = rules;
    }

    /// Whether Tab may look into this app at all.
    pub fn may_see(&self, app: &str) -> bool {
        let rules = self.rules.read().unwrap_or_else(PoisonError::into_inner);
        !NEVER.contains(&app) && rules.as_ref().is_some_and(|rules| rules.allow(app))
    }

    /// `None` while Tab is off.
    pub fn look(&self) -> Option<Seen> {
        self.rules.read().unwrap_or_else(PoisonError::into_inner).as_ref()?;
        let Some(app) = self.fields.front() else { return Some(Seen { app: None, what: What::Nothing }) };
        if !self.may_see(&app.id) {
            return Some(Seen { app: Some(app), what: What::Elsewhere });
        }
        let field = self.fields.find().ok().and_then(|field| {
            // Another app can have come to the front since.
            let there = self.fields.app_of(&field);
            (there.id == app.id).then_some((there, field))
        });
        let around = field.and_then(|(there, field)| Some((there, self.fields.read(&field)?)));
        let what = around.and_then(|(there, around)| {
            let focus = Box::new(focus(&there, &app.name, &around)?);
            Some(What::Field { focus, around: Box::new(around) })
        });
        // It was turned off, or this app was, while the app answered. Then nobody gets to see it.
        let what = if self.may_see(&app.id) { what.unwrap_or(What::Nothing) } else { What::Elsewhere };
        Some(Seen { app: Some(app), what })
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
    let place = Place { app, app_name, website: around.website.clone(), kind };
    let (before, selected, after) = (around.before.clone(), around.selected.clone(), around.after.clone());
    let composing = around.is_composing == Some(true);
    Some(Focus { id: around.field.clone(), place, field: Field { before, selected, after }, composing })
}
