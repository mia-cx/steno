//! The writing history of StenoTab, the Swift app that Tab replaces. Its format comes from StenoTab's own source:
//! `PersonalizationDatabase.swift` and `PersonalizationKeyProvider.swift`.
//!
//! Its files are only copied, and only the copy is opened. SQLite can already change files by opening them: it makes and
//! removes `-wal` and `-shm`, and finishes or undoes what an app was doing when it stopped.

use std::{
    collections::HashSet,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};

use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Deserializer};
use tempfile::TempDir;
use zeroize::Zeroizing;

use crate::{Error, KeyStore, Result, from_millis, to_millis};

const ACCEPTED: &str = "accepted_suggestion";
const TYPED: &str = "writing_episode";
const FEEDBACK: &str = "completion_feedback";
/// What StenoTab mixes into every encrypted value, so that a value from elsewhere doesn't open.
const PURPOSE: &[u8] = b"cx.mia.stenotab.personalization:v1";
/// How often to copy again when StenoTab writes meanwhile, and how long to wait in between.
const TRIES: u32 = 40;
const WAIT: Duration = Duration::from_millis(50);

/// StenoTab's key in the Keychain. macOS asks the owner before Steno gets it, and that waits for their answer.
#[cfg(target_os = "macos")]
pub struct StenoTabKey;

#[cfg(target_os = "macos")]
impl KeyStore for StenoTabKey {
    fn read(&self, name: &str) -> Result<Vec<u8>> {
        Ok(keyring::Entry::new("cx.mia.stenotab.personalization", name)?.get_secret()?)
    }

    fn write(&self, _: &str, _: &[u8]) -> Result<()> {
        Err(Error::KeyLocked("this key belongs to StenoTab".into()))
    }
}

/// Text that the owner wrote in one field with StenoTab.
#[derive(Debug, PartialEq)]
pub struct Written {
    pub at: SystemTime,
    /// The bundle ID of the app.
    pub app: Option<String>,
    pub website: Option<String>,
    /// What StenoTab took the field for, such as "comment".
    pub kind: Option<String>,
    /// Whether the owner typed it. Otherwise it is one suggestion that they accepted.
    pub is_typed: bool,
    pub parts: Vec<Part>,
}

/// Text that came in at one place.
#[derive(Debug, PartialEq)]
pub struct Part {
    /// Everything in the field before it.
    pub before: String,
    pub text: String,
    pub at: SystemTime,
}

/// StenoTab's database.
#[derive(Clone)]
pub struct StenoTab(PathBuf);

impl StenoTab {
    pub fn new(database: PathBuf) -> Self {
        Self(database)
    }

    /// How many texts there are at most, and the number of the last one. Only those count that are from after this moment
    /// and have a higher number than `after`. This needs no key.
    pub fn count(&self, since: SystemTime, after: i64) -> Result<(usize, i64)> {
        let Some(copy) = Copy::of(&self.0)? else { return Ok((0, after)) };
        let query = "SELECT count(*), coalesce(max(sequence), ?2) FROM personalization_event
            WHERE captured_at_ms >= ?1 AND sequence > ?2 AND kind IN (?3, ?4)";
        let found = (to_millis(since), after, ACCEPTED, TYPED);
        Ok(copy.db.query_row(query, found, |row| Ok((row.get(0)?, row.get(1)?)))?)
    }

    /// Everything that the owner typed or accepted after this moment, the oldest first, and the number of the last event.
    /// What came into a field in another way isn't theirs, and what they took back at once was a mistake.
    ///
    /// Gives [`Error::Damaged`] when nothing of it can be read. An event that can't be read is left out.
    pub fn read(&self, keys: &dyn KeyStore, since: SystemTime) -> Result<(i64, Vec<Written>)> {
        let Some(copy) = Copy::of(&self.0)? else { return Ok((0, Vec::new())) };
        let key = Zeroizing::new(keys.read("corpus-key-v1")?);
        // The second half is for finding things without opening them.
        let cipher = key.get(..32).filter(|_| key.len() == 64).and_then(|key| Aes256Gcm::new_from_slice(key).ok());
        let cipher = cipher.ok_or(Error::KeyWrong)?;
        let mut query = copy.db.prepare(
            "SELECT sequence, kind, payload_sealed FROM personalization_event
                WHERE captured_at_ms >= ?1 AND kind IN (?2, ?3, ?4) ORDER BY captured_at_ms, sequence",
        )?;
        let mut rows = query.query((to_millis(since), ACCEPTED, TYPED, FEEDBACK))?;
        let (mut last, mut failed, mut accepted, mut undone) = (0, 0, Vec::new(), HashSet::new());
        while let Some(row) = rows.next()? {
            last = last.max(row.get(0)?);
            let kind: String = row.get(1)?;
            let Some(event) = open(&cipher, row.get_ref(2)?.as_blob().unwrap_or_default()) else {
                failed += 1;
                continue;
            };
            let event = match kind.as_str() {
                ACCEPTED => serde_json::from_slice::<Accepted>(&event).ok().map(|event| {
                    let part = Part { before: event.field.before(), text: event.insertion, at: event.captured_at };
                    (Some(event.id), event.context.written(event.captured_at, false, vec![part]))
                }),
                TYPED => serde_json::from_slice::<Episode>(&event).ok().map(|event| {
                    let parts = event.edits.into_iter().filter_map(Edit::part).collect();
                    (None, event.context.written(event.ended_at, true, parts))
                }),
                _ => {
                    if let Ok(Feedback { acceptance_id: Some(id), kind }) = serde_json::from_slice(&event)
                        && kind == "reverted"
                    {
                        undone.insert(id);
                    }
                    continue;
                }
            };
            match event {
                Some(event) => accepted.push(event),
                None => failed += 1,
            }
        }
        if accepted.is_empty() && failed > 0 {
            return Err(Error::Damaged);
        }
        let is_kept = |id: &Option<String>| id.as_ref().is_none_or(|id| !undone.contains(id));
        let texts = accepted.into_iter().filter(|(id, _)| is_kept(id)).map(|(_, written)| written);
        Ok((last, texts.filter(|written| !written.parts.is_empty()).collect()))
    }
}

/// CryptoKit puts the nonce in front.
fn open(cipher: &Aes256Gcm, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let (nonce, sealed) = sealed.split_at_checked(12)?;
    let nonce = Nonce::try_from(nonce).ok()?;
    cipher.decrypt(&nonce, Payload { msg: sealed, aad: PURPOSE }).ok().map(Zeroizing::new)
}

/// A copy of the database as it was at one moment, in a folder that only the owner can read. Its texts are encrypted as
/// they were. It goes away together with this.
struct Copy {
    db: Connection,
    _folder: TempDir,
}

impl Copy {
    /// `None` when there is no database.
    fn of(database: &Path) -> Result<Option<Self>> {
        let folder = tempfile::tempdir()?;
        let copy = folder.path().join("copy.sqlite");
        for _ in 0..TRIES {
            // When nothing changed while they were copied, the copies are from one moment. That can be in the middle of a
            // change. Then the copy of the log says how SQLite undoes or finishes it, as after a crash.
            let before = looks(database)?;
            if before[0].is_none() {
                return Ok(None);
            }
            for (end, look) in ENDS.iter().zip(&before) {
                let (from, to) = (with(database, end), with(&copy, end));
                crate::remove_if_there(&to)?;
                if look.is_some() && !is_copied(&from, &to)? {
                    break;
                }
            }
            if looks(database)? == before {
                let db = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
                return Ok(Some(Self { db, _folder: folder }));
            }
            thread::sleep(WAIT);
        }
        Err(Error::InUse)
    }
}

/// The database, and the two kinds of log that SQLite can have beside it. The index of the second one isn't needed.
const ENDS: [&str; 3] = ["", "-journal", "-wal"];

fn with(database: &Path, end: &str) -> PathBuf {
    let mut path = OsString::from(database);
    path.push(end);
    path.into()
}

/// When each file changed last, and how long it is.
fn looks(database: &Path) -> io::Result<[Option<(SystemTime, u64)>; 3]> {
    let mut looks = [None; 3];
    for (look, end) in looks.iter_mut().zip(ENDS) {
        *look = match fs::metadata(with(database, end)) {
            Ok(file) => Some((file.modified()?, file.len())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
    }
    Ok(looks)
}

/// Whether the file was still there.
fn is_copied(from: &Path, to: &Path) -> io::Result<bool> {
    match fs::copy(from, to) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

// What StenoTab writes, without what Steno doesn't need.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accepted {
    id: String,
    field: Field,
    insertion: String,
    context: Context,
    #[serde(deserialize_with = "moment")]
    captured_at: SystemTime,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Episode {
    edits: Vec<Edit>,
    context: Context,
    #[serde(deserialize_with = "moment")]
    ended_at: SystemTime,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Edit {
    inserted_text: String,
    provenance: String,
    field_before: Option<Field>,
    #[serde(deserialize_with = "moment")]
    ended_at: SystemTime,
}

#[derive(Deserialize)]
struct Feedback {
    kind: String,
    #[serde(rename = "acceptanceID")]
    acceptance_id: Option<String>,
}

#[derive(Deserialize)]
struct Field {
    text: String,
    selection: Selection,
}

#[derive(Deserialize)]
struct Selection {
    location: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Context {
    application_bundle_identifier: Option<String>,
    website: Option<String>,
    input_kind: Option<String>,
}

impl Edit {
    /// `None` when the owner didn't type it.
    fn part(self) -> Option<Part> {
        let is_typed = self.provenance == "directly_typed" && !self.inserted_text.is_empty();
        let before = self.field_before.map(|field| field.before()).unwrap_or_default();
        is_typed.then_some(Part { before, text: self.inserted_text, at: self.ended_at })
    }
}

impl Field {
    /// The text before the cursor. Swift counts in UTF-16 there.
    fn before(&self) -> String {
        String::from_utf16_lossy(&self.text.encode_utf16().take(self.selection.location).collect::<Vec<_>>())
    }
}

impl Context {
    fn written(self, at: SystemTime, is_typed: bool, parts: Vec<Part>) -> Written {
        let Self { application_bundle_identifier: app, website, input_kind: kind } = self;
        Written { at, app, website, kind, is_typed, parts }
    }
}

/// Milliseconds since 1970, with a fraction.
fn moment<'de, D: Deserializer<'de>>(from: D) -> std::result::Result<SystemTime, D::Error> {
    f64::deserialize(from).map(|at| from_millis(at as i64))
}
