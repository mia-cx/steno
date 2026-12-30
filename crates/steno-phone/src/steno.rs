use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use steno_core::{
    SAMPLE_RATE,
    transcript::{SpeakerId, Turn, TurnId},
    word_lists,
};
use steno_store::{Audio, CallId, CallState, Delivery, Destination, Dictation, NewSource, StartedMemo, Store};

use crate::{Line, Recording, Result, hearing::MIC, lock};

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

#[uniffi::remote(Enum)]
pub enum Destination {
    NewNote,
    DailyNote,
    Cursor,
    OtherApp,
}

#[uniffi::remote(Enum)]
pub enum Delivery {
    Waiting,
    Sent,
    Delivered,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Memo {
    pub id: String,
    pub at: SystemTime,
    pub raw: String,
    pub cleaned: String,
    pub destination: Destination,
    pub delivery: Delivery,
    /// Whether everything is heard and clean.
    pub is_finished: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Call {
    pub id: i64,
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

/// Where the owner wants new Memos, as the number that the store has for it.
const DESTINATION: &str = "phone_memo_destination";
const FIRST_LINES: usize = 3;

/// Everything Steno remembers on this phone, encrypted.
#[derive(uniffi::Object)]
pub struct Steno {
    pub(crate) store: Mutex<Store>,
    /// What an earlier run of the app didn't finish.
    left: Mutex<Vec<(Audio, Option<String>)>>,
}

#[uniffi::export]
impl Steno {
    /// Opens the store in this folder, or makes it. A Call that is still running was cut off by a crash or by iOS, so that
    /// one ends where its sound does.
    #[uniffi::constructor]
    pub fn open(folder: String, keys: Arc<dyn KeyStore>) -> Result<Arc<Self>> {
        let mut store = Store::open(Path::new(&folder), &Keys(keys))?;
        remove_failed_starts(&mut store)?;
        let mut left = Vec::new();
        for call in store.resume_calls()? {
            if call.state == CallState::Running {
                store.stop_call(call.id, call.started_at + Recording::length(&store, call.id)?)?;
            }
            left.push((Audio::Call(call.id, MIC), None));
        }
        for dictation in store.dictations(u32::MAX as usize)? {
            if let Some(memo) = dictation.memo.filter(|memo| !memo.is_finished) {
                left.push((Audio::Dictation(dictation.id), Some(memo.id)));
            }
        }
        Ok(Arc::new(Self { store: Mutex::new(store), left: Mutex::new(left) }))
    }

    /// The Memos and Calls that an earlier run of the app left behind, for the models to finish. It gives them once.
    pub fn unfinished(self: Arc<Self>) -> Vec<Arc<Recording>> {
        let left = std::mem::take(&mut *lock(&self.left));
        left.into_iter().map(|(audio, memo)| Recording::new(self.clone(), audio, memo, None)).collect()
    }

    /// `None` when there is a Memo with this name already, because a link can come twice.
    pub fn start_memo(self: Arc<Self>, id: String, destination: Destination) -> Result<Option<Arc<Recording>>> {
        let started = start(&mut lock(&self.store), |store| {
            let StartedMemo::New(memo) = store.start_memo(&id, destination, SystemTime::now())? else {
                return Ok(None);
            };
            let audio = Audio::Dictation(memo);
            Ok(Some((audio, store.record(audio)?)))
        })?;
        Ok(started.map(|(audio, recorder)| Recording::new(self, audio, Some(id), Some(recorder))))
    }

    pub fn start_call(self: Arc<Self>) -> Result<Arc<Recording>> {
        let (audio, recorder) = start(&mut lock(&self.store), |store| {
            let call = store.start_call("Call", SystemTime::now())?;
            // Everybody around the phone is in this one Source, so it isn't the owner's own voice.
            let phone = NewSource { key: "iphone", name: "iPhone", is_owner: false, is_steady: true };
            let audio = Audio::Call(call, store.add_source(call, phone)?);
            Ok((audio, store.record(audio)?))
        })?;
        Ok(Recording::new(self, audio, None, Some(recorder)))
    }

    /// Every Memo and Call, the newest first.
    pub fn history(&self) -> Result<Vec<Entry>> {
        let store = lock(&self.store);
        let mut entries = Vec::new();
        for dictation in store.dictations(u32::MAX as usize)? {
            entries.extend(memo_from(dictation).map(|memo| (memo.at, Entry::Memo { memo })));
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
                id: call.id.0,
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

    /// `None` when it doesn't exist, or not any more.
    pub fn memo(&self, id: String) -> Result<Option<Memo>> {
        match lock(&self.store).memo(&id) {
            Err(steno_store::Error::NotFound) => Ok(None),
            dictation => Ok(memo_from(dictation?)),
        }
    }

    /// The whole transcript of a Call.
    pub fn call_lines(&self, call: i64) -> Result<Vec<Line>> {
        let store = lock(&self.store);
        lines(&store, CallId(call), &store.word_lists()?)
    }

    pub fn name_speaker(&self, call: i64, speaker: u32, name: String) -> Result<()> {
        let speaker = SpeakerId { source: MIC, number: speaker };
        Ok(lock(&self.store).name_speaker(CallId(call), speaker, name.trim())?)
    }

    pub fn delete_memo(&self, id: String) -> Result<()> {
        let mut store = lock(&self.store);
        let memo = store.memo(&id)?;
        Ok(store.delete_dictation(memo.id)?)
    }

    pub fn delete_call(&self, call: i64) -> Result<()> {
        Ok(lock(&self.store).delete_call(CallId(call))?)
    }

    /// Takes a Memo one step further, when it goes to Obsidian and when Obsidian answers. Every other step changes nothing.
    pub fn set_delivery(&self, id: String, delivery: Delivery) -> Result<()> {
        Ok(lock(&self.store).set_delivery(&id, delivery)?)
    }

    /// Where new Memos go.
    pub fn destination(&self) -> Result<Destination> {
        let number: Option<i64> = lock(&self.store).setting(DESTINATION)?;
        let all = [Destination::NewNote, Destination::DailyNote, Destination::Cursor, Destination::OtherApp];
        Ok(all.into_iter().find(|known| number == Some(*known as i64)).unwrap_or(Destination::NewNote))
    }

    pub fn set_destination(&self, destination: Destination) -> Result<()> {
        Ok(lock(&self.store).set_setting(DESTINATION, &(destination as i64))?)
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
        Ok(lock(&self.store).clear(SystemTime::now())?)
    }
}

/// Starting takes several writes. When one fails, this takes back the ones before it, because a Call that seems to run keeps
/// the next one from starting. On a full disk that can fail too, and then the next start or the next launch does it.
fn start<T>(store: &mut Store, begin: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
    remove_failed_starts(store)?;
    let started = begin(store);
    if started.is_err() {
        let _ = remove_failed_starts(store);
    }
    started
}

fn remove_failed_starts(store: &mut Store) -> Result<()> {
    for call in store.calls()?.into_iter().filter(|call| !matches!(call.state, CallState::Complete(_))) {
        if is_failed_start(store, Audio::Call(call.id, MIC)) && store.transcript(call.id, MIC)?.turns.is_empty() {
            // Only a stopped Call can be deleted.
            store.stop_call(call.id, SystemTime::now())?;
            store.delete_call(call.id)?;
        }
    }
    for Dictation { id, raw, memo, .. } in store.dictations(u32::MAX as usize)? {
        let is_empty = raw.is_empty() && memo.is_some_and(|memo| !memo.is_finished);
        if is_empty && is_failed_start(store, Audio::Dictation(id)) {
            store.delete_dictation(id)?;
        }
    }
    Ok(())
}

/// Whether this recording has no sound, and nobody records it. One that can't be read isn't empty.
fn is_failed_start(store: &Store, audio: Audio) -> bool {
    let is_empty = store.listen(audio).is_ok_and(|listener| listener.is_none_or(|listener| listener.end() == 0));
    is_empty && !matches!(store.record(audio), Err(steno_store::Error::InUse))
}

/// `None` for a dictation that isn't a Memo.
fn memo_from(Dictation { at, raw, cleaned, memo, .. }: Dictation) -> Option<Memo> {
    let steno_store::Memo { id, destination, delivery, is_finished } = memo?;
    Some(Memo { id, at, raw, cleaned, destination, delivery, is_finished })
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
