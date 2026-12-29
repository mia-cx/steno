//! In which apps Tab makes suggestions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Time;

/// The owner's choice per app, and the apps to show in that list. Apps go by the name the system has for them, such as
/// `com.apple.Safari`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppRules {
    /// What goes for an app without a choice of its own, and for one that can't be recognised.
    pub on_by_default: bool,
    choices: BTreeMap<String, bool>,
    seen: BTreeMap<String, SeenApp>,
}

/// An app where the owner has written before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeenApp {
    pub name: String,
    pub last_seen: Time,
}

impl Default for AppRules {
    fn default() -> Self {
        Self { on_by_default: true, choices: BTreeMap::new(), seen: BTreeMap::new() }
    }
}

impl AppRules {
    pub fn allows(&self, app: Option<&str>) -> bool {
        app.and_then(|app| self.choice(app)).unwrap_or(self.on_by_default)
    }

    /// What the owner chose for this app, or `None` when it follows the default.
    pub fn choice(&self, app: &str) -> Option<bool> {
        self.choices.get(app).copied()
    }

    /// `None` lets the app follow the default again.
    pub fn choose(&mut self, app: &str, on: Option<bool>) {
        match on {
            Some(on) => self.choices.insert(app.into(), on),
            None => self.choices.remove(app),
        };
    }

    /// Remembers an app for the list in settings. Call it only for a field Tab may be in, never for a password field.
    pub fn saw(&mut self, app: &str, name: &str, now: Time) {
        let name = if name.is_empty() { app } else { name };
        let seen = self.seen.entry(app.into()).or_insert(SeenApp { name: String::new(), last_seen: now });
        seen.name = name.into();
        seen.last_seen = seen.last_seen.max(now);
    }

    pub fn seen(&self) -> impl Iterator<Item = (&str, &SeenApp)> {
        self.seen.iter().map(|(app, seen)| (app.as_str(), seen))
    }
}
