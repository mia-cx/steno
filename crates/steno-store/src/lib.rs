//! Everything Steno remembers. Open a [`Store`] on a folder, and it keeps an encrypted database there with a folder of
//! encrypted recordings beside it.
//!
//! # What is protected, and against what
//!
//! Somebody who gets the files but not the key, from a stolen disk, a backup or a synced folder, can't read any text, name
//! or sound. SQLCipher encrypts and authenticates the database, its write-ahead log included (AES-256 and HMAC-SHA512).
//! SQLite's temporary files stay in memory. Recordings use XChaCha20-Poly1305, with a key for each recording. All keys come
//! from one random main key through HKDF-SHA256, and that one is in the system's password store.
//!
//! Somebody who changes the files can't make Steno read something else: a changed page or piece of sound gives an error,
//! and so does a piece that was moved to another place, recording or Source, or cut off the end.
//!
//! An [export](Store::export) is as safe as its password. Argon2id makes guessing slow, not impossible.
//!
//! Not protected:
//! - Against programs that run as the owner while the password store is open. They can ask for the key, or read memory.
//! - How many recordings there are, how long they are and when they changed. The sizes and dates of files show that.
//! - Against somebody who puts back an older copy of all files together.
//! - Files of Calls in Markdown, which are plain text on purpose.
//! - Deleted things on the disk itself. Steno overwrites deleted text inside the database, but an SSD or a backup can still
//!   hold old, encrypted blocks.

mod calls;
mod dictations;
mod export;
mod folder;
mod keep;
mod key;
mod markdown;
mod memos;
mod notes;
mod recording;
mod search;
mod stenotab;

use std::{
    cell::OnceCell,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, ErrorCode, OptionalExtension, ffi, functions::FunctionFlags};
use serde::{Serialize, de::DeserializeOwned};
use steno_core::word_lists::WordLists;

pub use calls::{Call, CallId, CallState, Gap, NewSource, Source, Speakers};
pub use dictations::{Dictation, DictationId, LearnedId};
use folder::RecordingLock;
pub use folder::Sure;
pub use keep::Keep;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub use key::PasswordStore;
use key::{Id, Key};
pub use key::{KeyStore, SecretStore};
pub use memos::{Delivery, Destination, Memo, StartedMemo};
pub use notes::{Artifact, NoteLine, NotesText};
pub use recording::{Audio, Listener, Piece, Recorder};
pub use search::{Found, Hit, find_words};
#[cfg(target_os = "macos")]
pub use stenotab::StenoTabKey;
pub use stenotab::{Part, StenoTab, Written};

/// Each one runs once, in order. Never change one that has shipped: add the next.
const MIGRATIONS: [&str; 13] = [
    include_str!("schema_1.sql"),
    include_str!("schema_2.sql"),
    include_str!("schema_3.sql"),
    include_str!("schema_4.sql"),
    include_str!("schema_5.sql"),
    include_str!("schema_6.sql"),
    include_str!("schema_7.sql"),
    include_str!("schema_8.sql"),
    include_str!("schema_9.sql"),
    include_str!("schema_10.sql"),
    include_str!("schema_11.sql"),
    include_str!("schema_12.sql"),
    include_str!("schema_13.sql"),
];

/// No message holds what somebody typed or said.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the key of this database is not in the password store")]
    KeyMissing,
    #[error("the password store is locked or can't be reached: {0}")]
    KeyLocked(String),
    #[error("the key in the password store is not the key of this database")]
    KeyWrong,
    #[error("the password is wrong")]
    PasswordWrong,
    #[error("the disk is full")]
    DiskFull,
    #[error("a file is damaged")]
    Damaged,
    #[error("a newer version of Steno made this database")]
    TooNew,
    #[error("a file of the store is missing")]
    Missing,
    #[error("this folder already has a store")]
    AlreadyExists,
    #[error("something else is recording with this store, or to this recording")]
    InUse,
    #[error("what was deleted is still in the log, because something reads the database: clear again later")]
    StillInLog,
    #[error("a Call is still running")]
    CallIsRunning,
    #[error("it doesn't exist, or not any more")]
    NotFound,
    #[error("the database failed: {0}")]
    Database(rusqlite::Error),
    #[error("a file failed: {0}")]
    File(io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        // SQLite says this when there is no room for the index of its write-ahead log.
        if error.sqlite_error().is_some_and(|error| error.extended_code.get() == ffi::SQLITE_IOERR_SHMSIZE) {
            return Self::DiskFull;
        }
        if error == rusqlite::Error::QueryReturnedNoRows {
            return Self::NotFound;
        }
        match error.sqlite_error_code() {
            Some(ErrorCode::DiskFull) => Self::DiskFull,
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => Self::Damaged,
            _ => Self::Database(error),
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::DiskFull,
            io::ErrorKind::UnexpectedEof => Self::Damaged,
            _ => Self::File(error),
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::Damaged
    }
}

/// The database and the recordings in one folder.
///
/// Several can be open on one folder, also in several processes. For slow work beside a running Call, such as an export or
/// clearing, open a second one in another thread. But only one records and continues Calls: the first that starts with
/// that, until it and its [`Recorder`]s are dropped. The others get [`Error::InUse`] for it, and can still read. Within one
/// app, [`share`](Store::share) gives a connection that may do it too.
pub struct Store {
    folder: PathBuf,
    key: Key,
    db: Connection,
    recording_lock: OnceCell<Arc<RecordingLock>>,
}

impl Store {
    /// Opens the database in this folder, or makes a new one with a new key when there is none. When its key is missing,
    /// locked or wrong, nothing in the folder changes.
    pub fn open(folder: &Path, keys: &dyn KeyStore) -> Result<Self> {
        if !folder::store(folder).try_exists()? {
            create(folder, keys)?;
        }
        let key = Key::read(keys, &id_of(&folder::database(folder))?)?;
        let store = Self::open_with(folder, key)?;
        store.remove_abandoned()?;
        Ok(store)
    }

    /// A second connection for another thread, which may record at the same time as this one. The first of the two to ask
    /// takes that right for both.
    pub fn share(&self) -> Result<Self> {
        let lock = self.lock_recording()?;
        let store = Self::open_with(&self.folder, self.key.clone())?;
        store.recording_lock.get_or_init(|| lock);
        Ok(store)
    }

    fn open_with(folder: &Path, key: Key) -> Result<Self> {
        let mut db = connect(&folder::database(folder), &key)?;
        if version(&db)? > MIGRATIONS.len() {
            return Err(Error::TooNew);
        }
        db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        migrate(&mut db)?;
        Ok(Self { folder: folder.to_owned(), key, db, recording_lock: OnceCell::new() })
    }

    /// `None` when it was never set.
    pub fn setting<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let query = "SELECT value FROM settings WHERE name = ?1";
        let value: Option<String> = self.db.query_row(query, [name], |row| row.get(0)).optional()?;
        Ok(value.map(|value| serde_json::from_str(&value)).transpose()?)
    }

    pub fn set_setting(&self, name: &str, value: &impl Serialize) -> Result<()> {
        let value = serde_json::to_string(value)?;
        self.db.execute("INSERT OR REPLACE INTO settings (name, value) VALUES (?1, ?2)", [name, &value])?;
        Ok(())
    }

    pub fn word_lists(&self) -> Result<WordLists> {
        Ok(self.setting("word_lists")?.unwrap_or_default())
    }

    pub fn set_word_lists(&self, lists: &WordLists) -> Result<()> {
        self.set_setting("word_lists", lists)
    }

    fn recording_path(&self, id: &Id) -> PathBuf {
        folder::recordings(&self.folder).join(key::hex(id))
    }
}

/// Makes the store in a place of its own first. So when it is there, it is complete and its key was saved.
fn create(folder: &Path, keys: &dyn KeyStore) -> Result<()> {
    fs::create_dir_all(folder)?;
    let _lock = folder::lock(folder)?;
    // Another process can have made one while this one waited.
    if folder::store(folder).try_exists()? {
        return Ok(());
    }
    let temporary = folder::temporary(folder)?;
    fs::create_dir_all(folder::recordings(temporary.path()))?;
    let key = Key::new();
    // This also turns on SQLite's log. Copies that did that at once later would get in each other's way.
    let store = Store::open_with(temporary.path(), key)?;
    store.empty_log()?;
    store.key.write(keys)?;
    drop(store);
    folder::publish(temporary.path(), folder)
}

fn id_of(database: &Path) -> Result<Id> {
    let mut id = Id::default();
    let mut file = File::open(database).map_err(missing)?;
    file.read_exact(&mut id)?;
    Ok(id)
}

/// For a file that has to be there.
fn missing(error: io::Error) -> Error {
    if error.kind() == io::ErrorKind::NotFound { Error::Missing } else { error.into() }
}

fn connect(path: &Path, key: &Key) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch(&key.pragma())?;
    db.execute_batch("PRAGMA temp_store = MEMORY; PRAGMA secure_delete = ON; PRAGMA foreign_keys = ON;")?;
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS;
    db.create_scalar_function("searchable", 1, flags, |context| {
        Ok(context.get::<Option<String>>(0)?.map(|text| search::searchable(&text)))
    })?;
    Ok(db)
}

fn version(db: &Connection) -> Result<usize> {
    Ok(db.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

fn migrate(db: &mut Connection) -> Result<()> {
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(version(db)?) {
        let step = db.transaction()?;
        step.execute_batch(sql)?;
        step.pragma_update(None, "user_version", index + 1)?;
        step.commit()?;
    }
    Ok(())
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// For a change that has to reach exactly one row.
fn found(rows: usize) -> Result<()> {
    if rows == 0 { Err(Error::NotFound) } else { Ok(()) }
}

fn to_millis(at: SystemTime) -> i64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as i64)
}

fn from_millis(at: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(at.max(0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In here because only this crate can make a database as an earlier version did.
    #[test]
    fn a_call_from_an_earlier_version_is_still_there() {
        let folder = tempfile::tempdir().unwrap();
        let mut db = connect(&folder.path().join("steno.db"), &Key::new()).unwrap();
        MIGRATIONS[..3].iter().for_each(|sql| db.execute_batch(sql).unwrap());
        db.pragma_update(None, "user_version", 3).unwrap();
        db.execute_batch(
            "INSERT INTO calls (title, started_at, mark, utc_offset) VALUES ('Plan', 0, x'00', 0);
            INSERT INTO sources (call, number, name) VALUES (1, 0, 'Mic'), (1, 1, 'Teams');
            INSERT INTO artifacts (call, name, content) VALUES (1, 'spec.md', x'01');",
        )
        .unwrap();
        migrate(&mut db).unwrap();
        let store = Store { folder: folder.path().to_owned(), key: Key::new(), db, recording_lock: OnceCell::new() };
        let call = store.calls().unwrap().remove(0);
        assert_eq!((call.title.as_str(), store.notes::<()>(call.id).unwrap()), ("Plan", None));
        assert!(!call.misses_words);
        assert_eq!(store.artifacts(call.id).unwrap().len(), 1);
        let sources: Vec<_> = call.sources.iter().map(|source| (source.is_owner, source.is_steady)).collect();
        assert_eq!(sources, [(true, true), (false, true)]);
        store.save_notes(call.id, &(), &NotesText { summary: "A zebra".into(), ..NotesText::default() }).unwrap();
        assert_eq!(store.search("zebra", 9).unwrap(), [Hit::Notes(call.id)]);
    }
}
