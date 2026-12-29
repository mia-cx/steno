//! What the checks showed, kept in results.json next to the app. It never holds text from any app.
use crate::{clipboard::{Kind, Returned}, insert::{Landing, Reason, Route}};
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, BTreeSet}, path::PathBuf};

/// The permission a result was measured with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pass {
    #[default]
    NoPermission,
    ChosenApps,
    AllApps,
}

impl Pass {
    pub const ALL: [Pass; 3] = [Pass::NoPermission, Pass::ChosenApps, Pass::AllApps];

    pub fn name(self) -> &'static str {
        match self {
            Pass::NoPermission => "No permission",
            Pass::ChosenApps => "Chosen apps",
            Pass::AllApps => "All apps",
        }
    }
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Results {
    pub macos: String,
    /// Apps where the owner switched Steno off.
    pub disabled: BTreeSet<String>,
    pub passes: BTreeMap<Pass, PassResults>,
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PassResults {
    pub apps: BTreeMap<String, AppResult>,
    pub hold: Option<Hold>,
    pub hold_with_secure_input: Option<Hold>,
    pub clipboard: BTreeMap<Kind, Returned>,
    pub notices: BTreeMap<String, Notices>,
    pub accept: Accept,
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppResult {
    pub insertion: Option<Insertion>,
    pub insertion_right: Option<bool>,
    pub grey_text: Option<GreyText>,
    pub grey_text_right: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Insertion {
    pub route: Route,
    pub landing: Landing,
    pub reason: Option<Reason>,
    /// Whether macOS said beforehand that Steno may control this app.
    pub allowed: bool,
    /// How long after Command+V some app first read the text.
    pub read_after_ms: Option<u64>,
    pub clipboard: Option<Returned>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GreyText {
    pub found_by: String,
    pub in_full_screen: bool,
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hold {
    pub longest_ms: u64,
    pub presses: u32,
    /// Apps that were in front.
    pub apps: BTreeSet<String>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notices {
    pub notices: usize,
    pub presses: usize,
    pub median_ms: f64,
    pub worst_ms: f64,
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Accept {
    pub registered: u32,
    pub accepted: u32,
    pub error: Option<String>,
    /// How each accepted suggestion got into the app.
    pub insertions: BTreeMap<String, Insertion>,
}

impl Results {
    fn path() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("STENO_RESULTS") {
            return Some(path.into());
        }
        let app = std::env::current_exe().ok()?.ancestors().find(|path| path.extension().is_some_and(|e| e == "app"))?.to_path_buf();
        Some(app.with_file_name("results.json"))
    }

    pub fn load() -> Self {
        let Some(text) = Self::path().and_then(|path| std::fs::read_to_string(path).ok()) else { return Self::default() };
        serde_json::from_str(&text).unwrap_or_else(|error| {
            crate::log(&format!("results.json could not be read, starting over: {error}"));
            Self::default()
        })
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        let text = serde_json::to_string_pretty(self).expect("results are plain data");
        if let Err(error) = std::fs::write(path, text) {
            crate::log(&format!("results.json could not be saved: {error}"));
        }
    }
}
