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
//! and so does a piece that was moved to another place, recording or Source.
//!
//! An [export](Store::export) is as safe as its password. Argon2id makes guessing slow, not impossible.
//!
//! Not protected:
//! - Against programs that run as the owner while the password store is open. They can ask for the key, or read memory.
//! - How many recordings there are, how long they are and when they changed. The sizes and dates of files show that.
//! - Against somebody who puts back an older copy of a file, or cuts whole pieces off the end of a recording.
//! - Files of Calls in Markdown, which are plain text on purpose.
//! - Deleted things on the disk itself. Steno overwrites deleted text inside the database, but an SSD or a backup can still
//!   hold old, encrypted blocks.

mod calls;
mod dictations;
mod export;
mod keep;
mod key;
mod markdown;
mod recording;
mod search;

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, ErrorCode, OptionalExtension, ffi, functions::FunctionFlags};
use serde::{Serialize, de::DeserializeOwned};
use steno_core::word_lists::WordLists;

pub use calls::{Artifact, Call, CallId, Note, Source, Speakers};
pub use dictations::{Dictation, DictationId, LearnedId};
pub use keep::Keep;
use key::{Id, Key};
pub use key::{KeyStore, PasswordStore};
pub use recording::{Audio, Listener, Piece, Recorder};
pub use search::Hit;

const DATABASE: &str = "steno.db";
const RECORDINGS: &str = "recordings";
/// Each one runs once, in order. Never change one that has shipped: add the next.
const MIGRATIONS: [&str; 1] = [include_str!("schema_1.sql")];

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
    #[error("this folder already has a database")]
    AlreadyExists,
    #[error("another Call is still running")]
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

/// The database and the recordings in one folder. For slow work beside a running Call, such as an export, open a second
/// one on the same folder in another thread.
pub struct Store {
    folder: PathBuf,
    key: Key,
    db: Connection,
}

impl Store {
    /// Opens the database in this folder, or makes a new one with a new key when there is none. When its key is missing,
    /// locked or wrong, nothing in the folder changes.
    pub fn open(folder: &Path, keys: &dyn KeyStore) -> Result<Self> {
        let path = folder.join(DATABASE);
        if !path.try_exists()? {
            create(folder, keys)?;
        }
        let key = Key::read(keys, &id_of(&path)?)?;
        let mut db = connect(&path, &key)?;
        if version(&db)? > MIGRATIONS.len() {
            return Err(Error::TooNew);
        }
        db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        migrate(&mut db)?;
        Ok(Self { folder: folder.to_owned(), key, db })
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
        self.folder.join(RECORDINGS).join(key::hex(id))
    }
}

/// Makes the database under another name first. So when `steno.db` exists, it is complete and its key was saved.
fn create(folder: &Path, keys: &dyn KeyStore) -> Result<()> {
    fs::create_dir_all(folder.join(RECORDINGS))?;
    let unfinished = folder.join("new.db");
    remove_if_there(&unfinished)?;
    remove_if_there(&folder.join("new.db-journal"))?;
    let key = Key::new();
    migrate(&mut connect(&unfinished, &key)?)?;
    key.write(keys)?;
    Ok(fs::rename(unfinished, folder.join(DATABASE))?)
}

fn id_of(database: &Path) -> Result<Id> {
    let mut id = Id::default();
    File::open(database)?.read_exact(&mut id)?;
    Ok(id)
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
