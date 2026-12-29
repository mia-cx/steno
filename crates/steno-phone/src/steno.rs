use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};
use steno_core::{
    SAMPLE_RATE,
    transcript::{SpeakerId, Turn, TurnId},
    word_lists,
};
use steno_store::{Audio, CallId, CallState, Store};

use crate::{Line, Recording, Result, StenoError, hearing::MIC, lock};

/// Where the app keeps keys: its Keychain.
#[uniffi::export(with_foreign)]
pub trait KeyStore: Send + Sync {
    fn read(&self, name: String) -> std::result::Result<Vec<u8>, KeyError>;
    fn write(&self, name: String, key: Vec<u8>) -> std::result::Result<(), KeyError>;
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum KeyError {
    #[error("there is no key with this name")]
    Missing,
    #[error("the Keychain can't be used now: {status}")]
    Locked { status: i32 },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for KeyError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Locked { status: 0 }
    }
}

impl From<KeyError> for steno_store::Error {
    fn from(error: KeyError) -> Self {
        match error {
            KeyError::Missing => Self::KeyMissing,
            KeyError::Locked { .. } => Self::KeyLocked(error.to_string()),
        }
    }
}

struct Keys(Arc<dyn KeyStore>);

impl steno_store::KeyStore for Keys {
    fn read(&self, name: &str) -> steno_store::Result<Vec<u8>> {
        Ok(self.0.read(name.into())?)
    }

    fn write(&self, name: &str, key: &[u8]) -> steno_store::Result<()> {
        Ok(self.0.write(name.into(), key.to_vec())?)
    }
}

/// Where a Memo goes once it is clean.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
pub enum Place {
    /// A new note in Obsidian.
    #[default]
    NewNote,
    /// Today's daily note in Obsidian.
    DailyNote,
    /// The cursor in Obsidian.
    Cursor,
    /// Nowhere by itself. Shortcuts takes it, to Apple Notes for example, or the owner does.
    Elsewhere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
pub enum Delivery {
    /// It still has to go to Obsidian for the first time.
    Waiting,
    /// It went to Obsidian, which didn't answer yet.
    Sent,
    /// Obsidian answered, or it didn't have to go there.
    Done,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Memo {
    pub id: String,
    pub at: SystemTime,
    pub raw: String,
    pub cleaned: String,
    pub place: Place,
    pub delivery: Delivery,
    /// Whether everything is heard and clean.
    pub is_finished: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Call {
    pub id: u32,
    pub at: SystemTime,
    pub seconds: f64,
    /// Whether everything is heard and clean.
    pub is_finished: bool,
    /// The first few, for a list.
    pub first_lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Entry {
    Memo { memo: Memo },
    Call { call: Call },
}

/// What is heard, and what to write instead.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Pair {
    pub from: String,
    pub to: String,
}

/// The owner's own words, see `steno_core::word_lists`.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct WordLists {
    pub dictionary: Vec<String>,
    pub corrections: Vec<Pair>,
    pub replacements: Vec<Pair>,
}

/// What the store doesn't know about a dictation. It lies in a setting, with the dictation's `app` as its name, because the
/// store has no room for it yet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MemoState {
    id: String,
    place: Place,
    delivery: Delivery,
    pub is_finished: bool,
}

const MEMOS: &str = "phone_memos";
const PLACE: &str = "phone_memo_place";
const FIRST_LINES: usize = 3;

/// Everything Steno remembers on this phone, encrypted.
#[derive(uniffi::Object)]
pub struct Steno {
    pub(crate) store: Mutex<Store>,
    /// What an earlier run of the app didn't finish.
    left: Mutex<Vec<(Audio, Option<String>)>>,
    /// The store keeps the numbers of its Calls to itself, so a Call has its place in this list as its number.
    calls: Mutex<Vec<CallId>>,
}

#[uniffi::export]
impl Steno {
    /// Opens the store in this folder, or makes it. A Call that is still running was cut off by a crash or by iOS, so that
    /// one ends where its sound does.
    #[uniffi::constructor]
    pub fn open(folder: String, keys: Arc<dyn KeyStore>) -> Result<Arc<Self>> {
        let store = Store::open(Path::new(&folder), &Keys(keys))?;
        let mut left = Vec::new();
        for call in store.resume_calls()? {
            if call.state == CallState::Running {
                store.stop_call(call.id, call.started_at + Recording::length(&store, call.id)?)?;
            }
            left.push((Audio::Call(call.id, MIC), None));
        }
        let unfinished: Vec<_> = memos(&store)?.into_iter().filter(|memo| !memo.is_finished).collect();
        for dictation in store.dictations(u32::MAX as usize)? {
            if unfinished.iter().any(|memo| memo.id == dictation.app) {
                left.push((Audio::Dictation(dictation.id), Some(dictation.app)));
            }
        }
        Ok(Arc::new(Self { store: Mutex::new(store), left: Mutex::new(left), calls: Mutex::default() }))
    }

    /// The Memos and Calls that an earlier run of the app left behind, for the models to finish. It gives them once.
    pub fn unfinished(self: Arc<Self>) -> Vec<Arc<Recording>> {
        let left = std::mem::take(&mut *lock(&self.left));
        left.into_iter().map(|(audio, memo)| Recording::new(self.clone(), audio, memo, None)).collect()
    }

    /// `None` when there is a Memo with this name already, because a link can come twice.
    pub fn start_memo(self: Arc<Self>, id: String, place: Place) -> Result<Option<Arc<Recording>>> {
        let store = lock(&self.store);
        let mut all = memos(&store)?;
        if all.iter().any(|memo| memo.id == id) {
            return Ok(None);
        }
        let delivery = if place == Place::Elsewhere { Delivery::Done } else { Delivery::Waiting };
        all.push(MemoState { id: id.clone(), place, delivery, is_finished: false });
        store.set_setting(MEMOS, &all)?;
        let audio = Audio::Dictation(store.start_dictation(&id, SystemTime::now())?);
        let recorder = store.record(audio)?;
        drop(store);
        Ok(Some(Recording::new(self, audio, Some(id), Some(recorder))))
    }

    pub fn start_call(self: Arc<Self>) -> Result<Arc<Recording>> {
        let store = lock(&self.store);
        let call = store.start_call("Call", SystemTime::now())?;
        let audio = Audio::Call(call, store.add_source(call, "iPhone")?);
        let recorder = store.record(audio)?;
        drop(store);
        Ok(Recording::new(self, audio, None, Some(recorder)))
    }

    /// Every Memo and Call, the newest first.
    pub fn history(&self) -> Result<Vec<Entry>> {
        let store = lock(&self.store);
        let states = memos(&store)?;
        let mut entries = Vec::new();
        for dictation in store.dictations(u32::MAX as usize)? {
            if let Some(state) = states.iter().find(|state| state.id == dictation.app) {
                entries.push((dictation.at, Entry::Memo { memo: memo_from(dictation, state) }));
            }
        }
        let lists = store.word_lists()?;
        for call in store.calls()? {
            let end = match call.state {
                CallState::Running => SystemTime::now(),
                CallState::Stopped(at) | CallState::Complete(at) => at,
            };
            let mut first_lines = lines(&store, call.id, &lists)?;
            first_lines.truncate(FIRST_LINES);
            let call = Call {
                id: self.number_of(call.id),
                at: call.started_at,
                seconds: end.duration_since(call.started_at).unwrap_or(Duration::ZERO).as_secs_f64(),
                is_finished: matches!(call.state, CallState::Complete(_)),
                first_lines,
            };
            entries.push((call.at, Entry::Call { call }));
        }
        entries.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        Ok(entries.into_iter().map(|(_, entry)| entry).collect())
    }

    pub fn memo(&self, id: String) -> Result<Option<Memo>> {
        let store = lock(&self.store);
        let state = memos(&store)?.into_iter().find(|memo| memo.id == id);
        let dictation = store.dictations(u32::MAX as usize)?.into_iter().find(|dictation| dictation.app == id);
        Ok(state.zip(dictation).map(|(state, dictation)| memo_from(dictation, &state)))
    }

    /// The whole transcript of a Call.
    pub fn call_lines(&self, call: u32) -> Result<Vec<Line>> {
        let store = lock(&self.store);
        lines(&store, self.call_at(call)?, &store.word_lists()?)
    }

    pub fn name_speaker(&self, call: u32, speaker: u32, name: String) -> Result<()> {
        let speaker = SpeakerId { source: MIC, number: speaker };
        Ok(lock(&self.store).name_speaker(self.call_at(call)?, speaker, name.trim())?)
    }

    pub fn delete_memo(&self, id: String) -> Result<()> {
        let mut store = lock(&self.store);
        if let Some(dictation) = store.dictations(u32::MAX as usize)?.into_iter().find(|dictation| dictation.app == id)
        {
            store.delete_dictation(dictation.id)?;
        }
        let mut memos = memos(&store)?;
        memos.retain(|memo| memo.id != id);
        Ok(store.set_setting(MEMOS, &memos)?)
    }

    pub fn delete_call(&self, call: u32) -> Result<()> {
        let call = self.call_at(call)?;
        Ok(lock(&self.store).delete_call(call)?)
    }

    /// Call this when a Memo goes to Obsidian. The answer can come later than anybody waits, so [`Delivery::Done`] stays.
    pub fn sent(&self, id: String) -> Result<()> {
        change_memo(&lock(&self.store), &id, |memo| {
            if memo.delivery == Delivery::Waiting {
                memo.delivery = Delivery::Sent;
            }
        })
    }

    /// Call this when Obsidian answers. Any website can open that link too, so it only counts for a Memo that was sent.
    pub fn delivered(&self, id: String) -> Result<()> {
        change_memo(&lock(&self.store), &id, |memo| {
            if memo.delivery == Delivery::Sent {
                memo.delivery = Delivery::Done;
            }
        })
    }

    /// Where new Memos go.
    pub fn place(&self) -> Result<Place> {
        Ok(lock(&self.store).setting(PLACE)?.unwrap_or_default())
    }

    pub fn set_place(&self, place: Place) -> Result<()> {
        Ok(lock(&self.store).set_setting(PLACE, &place)?)
    }

    pub fn word_lists(&self) -> Result<WordLists> {
        let word_lists::WordLists { dictionary, corrections, replacements } = lock(&self.store).word_lists()?;
        let pairs = |pairs: Vec<word_lists::Pair>| pairs.into_iter().map(|pair| Pair { from: pair.from, to: pair.to });
        let (corrections, replacements) = (pairs(corrections).collect(), pairs(replacements).collect());
        Ok(WordLists { dictionary, corrections, replacements })
    }

    pub fn set_word_lists(&self, lists: WordLists) -> Result<()> {
        let pairs =
            |pairs: Vec<Pair>| pairs.into_iter().map(|Pair { from, to }| word_lists::Pair { from, to }).collect();
        let (corrections, replacements) = (pairs(lists.corrections), pairs(lists.replacements));
        let lists = word_lists::WordLists { dictionary: lists.dictionary, corrections, replacements };
        Ok(lock(&self.store).set_word_lists(&lists)?)
    }

    /// Removes what has been here for long enough. Call it once in a while.
    pub fn clear_old(&self) -> Result<()> {
        let mut store = lock(&self.store);
        store.clear(SystemTime::now())?;
        let left = store.dictations(u32::MAX as usize)?;
        let mut memos = memos(&store)?;
        memos.retain(|memo| left.iter().any(|dictation| dictation.app == memo.id));
        Ok(store.set_setting(MEMOS, &memos)?)
    }
}

impl Steno {
    pub(crate) fn number_of(&self, call: CallId) -> u32 {
        let mut calls = lock(&self.calls);
        let known = calls.iter().position(|known| *known == call);
        known.unwrap_or_else(|| {
            calls.push(call);
            calls.len() - 1
        }) as u32
    }

    fn call_at(&self, number: u32) -> Result<CallId> {
        lock(&self.calls).get(number as usize).copied().ok_or(StenoError::NotFound)
    }
}

fn memos(store: &Store) -> Result<Vec<MemoState>> {
    Ok(store.setting(MEMOS)?.unwrap_or_default())
}

pub(crate) fn change_memo(store: &Store, id: &str, change: impl FnOnce(&mut MemoState)) -> Result<()> {
    let mut all = memos(store)?;
    if let Some(memo) = all.iter_mut().find(|memo| memo.id == id) {
        change(memo);
        store.set_setting(MEMOS, &all)?;
    }
    Ok(())
}

fn memo_from(dictation: steno_store::Dictation, state: &MemoState) -> Memo {
    Memo {
        id: dictation.app,
        at: dictation.at,
        raw: dictation.raw,
        cleaned: dictation.cleaned,
        place: state.place,
        delivery: state.delivery,
        is_finished: state.is_finished,
    }
}

/// A Memo keeps its text and not its turns.
pub(crate) fn only_turn(text: String) -> Turn {
    let (id, speaker) = (TurnId { source: MIC, number: 0 }, SpeakerId { source: MIC, number: 0 });
    Turn { id, speaker, start: 0, end: 0, text }
}

fn lines(store: &Store, call: CallId, lists: &word_lists::WordLists) -> Result<Vec<Line>> {
    let (names, mut cleaned) = (store.speakers(call)?, store.cleaned(call)?);
    let transcript = store.transcript(call, MIC)?;
    let turns = transcript.turns.into_iter().chain(transcript.growing).enumerate();
    let line = |(place, turn): (usize, Turn)| Line {
        number: place as u32,
        speaker: turn.speaker.number,
        name: names.name(turn.speaker).map(str::to_owned),
        start: turn.start as f64 / f64::from(SAMPLE_RATE),
        cleaned: cleaned.remove(&turn.id).unwrap_or_else(|| lists.correct(&turn.text)),
        raw: turn.text,
    };
    Ok(turns.map(line).collect())
}
