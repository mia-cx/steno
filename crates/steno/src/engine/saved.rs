//! What the owner set, as the store keeps it.
use crate::{
    models::{self, Job},
    state::{AppRule, AppSwitch, Context, Detail, Kept, Mode, Pairs, Server, Service, State, Switch},
};
use gpui_kit::base::dock::PanelState;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
use steno_core::word_lists::{Pair, WordLists};
use steno_store::{Keep, Result, Store};

/// Everything except the word lists and how long things stay, which the store has a place for.
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    on: BTreeSet<Switch>,
    apps: Vec<AppRule>,
    chosen: BTreeMap<Job, String>,
    server: Server,
    about_me: String,
    call_folder: Option<PathBuf>,
    call_panes: Option<PanelState>,
    sentence: Option<String>,
    drafts: Option<Service>,
    /// Whether this was saved by a version that has Calls. An older one has them neither on nor off.
    #[serde(default)]
    knows_calls: bool,
    /// How many days to keep what Tab learned from. 0 is forever.
    keep_writing: u16,
}

impl Default for Saved {
    fn default() -> Self {
        let hidden = [Detail::Passwords, Detail::Bank, Detail::Cards, Detail::Identity].map(Switch::Hide);
        let on = [
            Switch::Mode(Mode::Talk),
            Switch::CleanUp,
            Switch::RemindInCall,
            Switch::LearnSuggestions,
            Switch::OtherApps(AppSwitch::Suggest),
            Switch::OtherApps(AppSwitch::CleanUp),
            Switch::Read(Context::Place),
            Switch::Read(Context::Recent),
        ];
        Self {
            on: on.into_iter().chain(hidden).collect(),
            apps: Vec::new(),
            chosen: BTreeMap::new(),
            server: Server::default(),
            about_me: String::new(),
            call_folder: None,
            call_panes: None,
            sentence: None,
            drafts: None,
            knows_calls: false,
            keep_writing: 90,
        }
    }
}

const NAME: &str = "app";

/// Puts what was saved in the state. Without a store, that is what a new installation has.
pub fn load(state: &mut State, store: Option<&Store>) -> Result<()> {
    let saved = store.map(|store| store.setting::<Saved>(NAME)).transpose()?.flatten().unwrap_or_default();
    (state.on, state.apps, state.chosen) = (saved.on, saved.apps, saved.chosen);
    (state.server, state.about_me, state.call_folder) = (saved.server, saved.about_me, saved.call_folder);
    (state.call_panes, state.drafts, state.sentence) = (saved.call_panes, saved.drafts, saved.sentence);
    if !saved.knows_calls {
        state.on.insert(Switch::Mode(Mode::Call));
        let is_for_calls = |job: &Job| matches!(job, Job::CallLive | Job::CallVoices | Job::CallNotes);
        // Without any choice, the Engine picks all of them.
        if !state.chosen.is_empty() {
            state.chosen.extend(models::pick(state.memory).into_iter().filter(|(job, _)| is_for_calls(job)));
        }
    }
    let keep = store.map(Store::keep).transpose()?.unwrap_or_default();
    let days = |days: Option<u32>| days.map_or(0, |days| days as u16);
    state.keep = [
        (Kept::DictatedText, days(keep.dictations)),
        (Kept::DictatedSound, days(keep.dictation_audio)),
        (Kept::CallSound, days(keep.call_audio)),
        (Kept::Writing, saved.keep_writing),
    ]
    .into();
    let lists = store.map(Store::word_lists).transpose()?.unwrap_or_default();
    let pairs = |pairs: Vec<Pair>| pairs.into_iter().map(|Pair { from, to }| (from, to)).collect();
    state.dictionary = lists.dictionary.into_iter().collect();
    state.pairs =
        [(Pairs::Corrections, pairs(lists.corrections)), (Pairs::Replacements, pairs(lists.replacements))].into();
    Ok(())
}

pub fn save(state: &State, store: &Store) -> Result<()> {
    let saved = Saved {
        on: state.on.clone(),
        apps: state.apps.clone(),
        chosen: state.chosen.clone(),
        server: state.server.clone(),
        about_me: state.about_me.clone(),
        call_folder: state.call_folder.clone(),
        call_panes: state.call_panes.clone(),
        sentence: state.sentence.clone(),
        drafts: state.drafts,
        knows_calls: true,
        keep_writing: state.keep.get(&Kept::Writing).copied().unwrap_or_default(),
    };
    store.set_setting(NAME, &saved)?;
    store.set_word_lists(&word_lists(state))?;
    let days = |what| state.keep.get(&what).copied().filter(|days| *days > 0).map(u32::from);
    store.set_keep(&Keep {
        dictations: days(Kept::DictatedText),
        dictation_audio: days(Kept::DictatedSound),
        call_audio: days(Kept::CallSound),
        ..store.keep()?
    })
}

pub fn word_lists(state: &State) -> WordLists {
    let pairs = |list| {
        let pairs = state.pairs.get(&list).into_iter().flatten();
        pairs.map(|(from, to)| Pair { from: from.clone(), to: to.clone() }).collect()
    };
    WordLists {
        dictionary: state.dictionary.iter().cloned().collect(),
        corrections: pairs(Pairs::Corrections),
        replacements: pairs(Pairs::Replacements),
    }
}

/// What a speech model should recognise.
pub fn terms(state: &State) -> Vec<String> {
    let corrected = state.pairs.get(&Pairs::Corrections).into_iter().flat_map(|pairs| pairs.values());
    state.dictionary.iter().chain(corrected).cloned().collect()
}
