//! What the owner set, as the store keeps it.
use crate::{
    models::{self, Job},
    state::{AppRule, AppSwitch, Cloud, Context, Detail, Kept, Mode, Pairs, Server, Service, State, Switch, TalkKey},
};
use gpui_kit::base::dock::PanelState;
use serde::{Deserialize, Deserializer, Serialize};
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
    #[serde(deserialize_with = "known")]
    on: BTreeSet<Switch>,
    apps: Vec<AppRule>,
    chosen: BTreeMap<Job, String>,
    server: Server,
    about_me: String,
    call_folder: Option<PathBuf>,
    call_panes: Option<PanelState>,
    sentence: Option<String>,
    drafts: Option<Service>,
    cloud: Option<Cloud>,
    has_cloud_notes: bool,
    talk_key: TalkKey,
    agent_key: Option<String>,
    removed_words: BTreeMap<String, f64>,
    /// Whether this was saved by a version that has Calls. An older one has them neither on nor off.
    #[serde(default)]
    knows_calls: bool,
    /// The same for the text in the window around a field, which is on until the owner turns it off.
    #[serde(default)]
    knows_screen: bool,
    /// How many days to keep what Tab learned from. Before Tab came, this was the place for it.
    #[serde(skip_serializing)]
    keep_writing: Option<u16>,
}

/// Leaves out the switches that this version doesn't have, or else nothing of the store opens.
fn known<'de, D: Deserializer<'de>>(from: D) -> std::result::Result<BTreeSet<Switch>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(from)?;
    Ok(all.into_iter().filter_map(|switch| serde_json::from_value(switch).ok()).collect())
}

impl Default for Saved {
    fn default() -> Self {
        let hidden = [Detail::Passwords, Detail::Bank, Detail::Cards, Detail::Identity].map(Switch::Hide);
        let on = [
            Switch::Mode(Mode::Talk),
            Switch::CleanUp,
            Switch::RemindInCall,
            Switch::LearnSuggestions,
            Switch::LearnTyping,
            Switch::OtherApps(AppSwitch::Suggest),
            Switch::OtherApps(AppSwitch::CleanUp),
            Switch::Read(Context::Place),
            Switch::Read(Context::Screen),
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
            cloud: None,
            has_cloud_notes: false,
            talk_key: TalkKey::default(),
            agent_key: None,
            removed_words: BTreeMap::new(),
            knows_calls: false,
            knows_screen: false,
            keep_writing: None,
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
    (state.agent_key, state.talk_key) = (saved.agent_key, saved.talk_key);
    (state.cloud, state.has_cloud_notes) = (saved.cloud, saved.has_cloud_notes);
    state.removed_words = saved.removed_words;
    if !saved.knows_calls {
        state.on.insert(Switch::Mode(Mode::Call));
        let is_for_calls = |job: &Job| matches!(job, Job::CallLive | Job::CallVoices | Job::CallNotes);
        // Without any choice, the Engine picks all of them.
        if !state.chosen.is_empty() {
            state.chosen.extend(models::pick(state.memory).into_iter().filter(|(job, _)| is_for_calls(job)));
        }
    }
    if !saved.knows_screen {
        state.on.insert(Switch::Read(Context::Screen));
    }
    let mut keep = store.map(Store::keep).transpose()?.unwrap_or_default();
    if let (Some(days), Some(store)) = (saved.keep_writing, store) {
        keep.learned = Some(days).filter(|days| *days > 0).map(u32::from);
        store.set_keep(&keep)?;
    }
    let days = |days: Option<u32>| days.map_or(0, |days| days as u16);
    state.keep = [
        (Kept::DictatedText, days(keep.dictations)),
        (Kept::DictatedSound, days(keep.dictation_audio)),
        (Kept::CallSound, days(keep.call_audio)),
        (Kept::Writing, days(keep.learned)),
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
        cloud: state.cloud.clone(),
        has_cloud_notes: state.has_cloud_notes,
        talk_key: state.talk_key,
        agent_key: state.agent_key.clone(),
        removed_words: state.removed_words.clone(),
        knows_calls: true,
        knows_screen: true,
        keep_writing: None,
    };
    store.set_setting(NAME, &saved)?;
    store.set_word_lists(&word_lists(state))?;
    let days = |what| state.keep.get(&what).copied().filter(|days| *days > 0).map(u32::from);
    store.set_keep(&Keep {
        dictations: days(Kept::DictatedText),
        dictation_audio: days(Kept::DictatedSound),
        call_audio: days(Kept::CallSound),
        learned: days(Kept::Writing),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{engine::new_installation, made_up::Keys};
    use core::prelude::v1::test;

    /// With every switch on, as the version of commit 69ad234 wrote it. That one had two more switches for Tab, and kept
    /// the days for its writing in here.
    const OLDER: &str = r#"{"on":[{"Mode":"Talk"},{"Mode":"Call"},{"Mode":"Tab"},"CleanUp","RemindInCall","LearnSuggestions","LearnTyping",{"OtherApps":"Suggest"},{"OtherApps":"CleanUp"},{"Read":"Place"},{"Read":"Screen"},{"Read":"Clipboard"},{"Read":"Recent"},{"Read":"Similar"},{"Read":"Voice"},{"Hide":"Passwords"},{"Hide":"Bank"},{"Hide":"Cards"},{"Hide":"Identity"}],"apps":[{"id":"com.apple.mail","name":"Mail","path":"/System/Applications/Mail.app","set":{"Suggest":false}}],"chosen":{"talk_speech":"Nemotron Labs Unified 0.6B","talk_cleanup":"Apple On-Device","call_live":"Nemotron Labs Unified 0.6B","call_second_pass":"Cohere Transcribe 2.0","call_voices":"Nemotron 3 Diarization","call_notes":"Ministral 3 3B 2512","tab":"Qwen3 1.7B Base"},"server":"Automatic","about_me":"I grow dahlias.","call_folder":null,"call_panes":null,"sentence":null,"drafts":null,"knows_calls":true,"keep_writing":7}"#;

    #[test]
    fn settings_of_an_older_or_a_newer_version_still_open() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("store"), &Keys::new(folder.path().join("keys"))).unwrap();
        let newer = OLDER.replace(r#""CleanUp","#, r#""CleanUp",{"Mode":"Dance"},"Sing","#);
        for saved in [OLDER, &newer] {
            store.set_setting(NAME, &serde_json::from_str::<serde_json::Value>(saved).unwrap()).unwrap();
            let mut state = new_installation(16);
            load(&mut state, Some(&store)).unwrap();
            let is_on = |switch| state.on.contains(&switch);
            assert!(
                is_on(Switch::Mode(Mode::Tab)) && is_on(Switch::LearnTyping) && is_on(Switch::Read(Context::Recent))
            );
            assert!(!state.app("com.apple.mail").unwrap().set[&AppSwitch::Suggest]);
            assert_eq!((state.about_me.as_str(), state.keep[&Kept::Writing]), ("I grow dahlias.", 7));
            assert_eq!(state.talk_key, TalkKey::Globe);
            assert_eq!(store.keep().unwrap().learned, Some(7), "whoever clears the store goes by this");
            // From now on the store has the days, also when they change.
            state.keep.insert(Kept::Writing, 30);
            state.talk_key = TalkKey::OptionSpace;
            save(&state, &store).unwrap();
            load(&mut state, Some(&store)).unwrap();
            assert_eq!((state.keep[&Kept::Writing], state.talk_key), (30, TalkKey::OptionSpace));
        }
    }

    /// Whoever had Steno before there was a switch for it gets it turned on, once.
    #[test]
    fn tab_reads_the_window_until_the_owner_turns_that_off() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("store"), &Keys::new(folder.path().join("keys"))).unwrap();
        let switch = Switch::Read(Context::Screen);
        let older = OLDER.replace(r#"{"Read":"Screen"},"#, "");
        store.set_setting(NAME, &serde_json::from_str::<serde_json::Value>(&older).unwrap()).unwrap();
        let mut state = new_installation(16);
        assert!(state.on.remove(&switch));
        load(&mut state, Some(&store)).unwrap();
        assert!(state.on.remove(&switch));
        save(&state, &store).unwrap();
        load(&mut state, Some(&store)).unwrap();
        assert!(!state.on.contains(&switch));
    }

    #[test]
    fn a_new_steno_learns_from_typing_and_whoever_turned_that_off_keeps_it_off() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("store"), &Keys::new(folder.path().join("keys"))).unwrap();
        let mut state = new_installation(16);
        assert!(state.on.contains(&Switch::LearnTyping));
        state.on.remove(&Switch::LearnTyping);
        save(&state, &store).unwrap();
        load(&mut state, Some(&store)).unwrap();
        assert!(!state.on.contains(&Switch::LearnTyping));
    }
}
