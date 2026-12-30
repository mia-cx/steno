//! What is where in the folder of a store, and who may change it.
//!
//! | Name | |
//! | --- | --- |
//! | `store/steno.db` | the database, with SQLite's `-wal` and `-shm` files beside it |
//! | `store/recordings/` | one file for each recording |
//! | `steno.lock` | held while a store is made, imported or exported, and while things are deleted |
//! | `recording.lock` | held by the one process that records and continues Calls |
//! | `recording.sure` | the number of the Call whose state in the database is what the owner wants, see [`Sure`] |
//! | `steno-temporary/` | stores and copies that aren't finished yet, and a mark that says that Steno made this folder |

use std::{
    collections::HashSet,
    fs::{self, File, TryLockError},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use rusqlite::{Connection, Transaction, TransactionBehavior};
use tempfile::{NamedTempFile, TempDir};

use crate::{CallId, Error, Result, Store, key::Id};

const STORE: &str = "store";
pub(crate) const DATABASE: &str = "steno.db";
pub(crate) const RECORDINGS: &str = "recordings";
const SURE: &str = "recording.sure";
/// Everything that isn't finished is in a folder with this name, or has a name that starts with it.
const TEMPORARY: &str = "steno-temporary";
/// A file in the folder above. Without it, that folder is somebody else's.
const MARK: &str = "made-by-steno";
const MARK_TEXT: &str = "Steno made this folder, and removes everything else in it.\n";

/// Every program that starts holds a copy of the locks of the one that starts it, for some milliseconds. And a Steno that
/// is just going still has them. So nobody gives up at the first try.
const ALMOST_FREE: Duration = Duration::from_millis(500);

/// Whether a file that is complete got its name.
pub(crate) enum Naming {
    Done,
    /// Something else has it.
    Taken,
    Unwanted,
}

/// Held by the one process that records and continues Calls.
pub(crate) struct RecordingLock {
    _file: File,
    /// The recordings that have a recorder.
    pub taken: Mutex<HashSet<Id>>,
}

pub(crate) fn store(folder: &Path) -> PathBuf {
    folder.join(STORE)
}

pub(crate) fn database(folder: &Path) -> PathBuf {
    store(folder).join(DATABASE)
}

pub(crate) fn recordings(folder: &Path) -> PathBuf {
    store(folder).join(RECORDINGS)
}

/// Waits until nobody else makes, imports, exports or deletes. The lock lasts until the file is dropped, or its process
/// dies.
pub(crate) fn lock(folder: &Path) -> Result<File> {
    let file = lock_file(folder, "steno.lock")?;
    file.lock()?;
    Ok(file)
}

fn lock_file(folder: &Path, name: &str) -> io::Result<File> {
    File::options().write(true).create(true).truncate(false).open(folder.join(name))
}

/// Whether this process has the file for itself now.
fn is_locked(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// A new folder for something unfinished. Needs the [`lock`], so everything that is there already was abandoned.
pub(crate) fn temporary(folder: &Path) -> Result<TempDir> {
    remove_temporary(folder)?;
    for name in private_names() {
        let private = folder.join(name);
        match fs::create_dir(&private) {
            Ok(()) => fs::write(private.join(MARK), MARK_TEXT)?,
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error.into()),
            Err(_) if !is_private(&private) => continue,
            Err(_) => {}
        }
        return Ok(tempfile::tempdir_in(private)?);
    }
    unreachable!("there is always a next number")
}

/// The next one is for when somebody else has a folder with that name.
fn private_names() -> impl Iterator<Item = String> {
    (1..).map(|number| if number == 1 { TEMPORARY.into() } else { format!("{TEMPORARY}-{number}") })
}

fn is_private(folder: &Path) -> bool {
    fs::read(folder.join(MARK)).is_ok_and(|text| text == MARK_TEXT.as_bytes())
}

fn remove_temporary(folder: &Path) -> io::Result<()> {
    let there = private_names().map(|name| folder.join(name)).take_while(|private| private.exists());
    for private in there.filter(|private| is_private(private)) {
        for entry in fs::read_dir(private)? {
            let entry = entry?;
            // Steno only puts folders in there, beside the mark.
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            }
        }
    }
    Ok(())
}

/// Puts the complete store of a temporary folder in its place in one step. Needs the [`lock`].
pub(crate) fn publish(temporary: &Path, folder: &Path) -> Result<()> {
    if store(folder).try_exists()? {
        return Err(Error::AlreadyExists);
    }
    sync_folder(&recordings(temporary))?;
    sync_folder(&store(temporary))?;
    fs::rename(store(temporary), store(folder))?;
    Ok(sync_folder(folder)?)
}

/// Makes sure that new names in a folder survive a power cut. Windows does that by itself.
pub(crate) fn sync_folder(folder: &Path) -> io::Result<()> {
    if cfg!(unix) { File::open(folder)?.sync_all() } else { Ok(()) }
}

/// The mark that says that the database knows what the owner wants of a Call now: whether it goes on, and whose mute is
/// on. It goes before any of that changes, and comes back once the change is stored. After a crash in between, or when the
/// disk was too full for the change, it isn't there, and then the microphone may not open again.
#[derive(Clone)]
pub struct Sure(PathBuf);

impl Sure {
    /// `is_still` says whether the owner wants the same as when this began. It is asked at the end, once the slow part is
    /// done. A [`doubt`](Self::doubt) from another thread wins at any moment: it also takes away what isn't in place yet.
    pub fn vouch(&self, call: CallId, is_still: impl FnOnce() -> bool) -> Result<()> {
        let new = self.unfinished();
        let mut file = File::create(&new)?;
        file.write_all(call.0.to_string().as_bytes())?;
        file.sync_all()?;
        if !is_still() {
            return Ok(crate::remove_if_there(&new)?);
        }
        match fs::rename(&new, &self.0) {
            // Somebody doubted it just now.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }

    /// This is quick, and also works on a full disk.
    pub fn doubt(&self) -> Result<()> {
        // Some file systems need room even to remove a file, but none to write over it.
        let clear = |path: &Path| {
            crate::remove_if_there(path).or_else(|_| File::options().write(true).open(path)?.write_all(b"-"))
        };
        // In this order, so that nothing gets into place behind its back.
        let new = clear(&self.unfinished());
        Ok(clear(&self.0).and(new)?)
    }

    fn unfinished(&self) -> PathBuf {
        self.0.with_extension("new")
    }

    pub fn is_sure(&self, call: CallId) -> bool {
        fs::read_to_string(&self.0).is_ok_and(|sure| sure == call.0.to_string())
    }
}

impl Store {
    /// Makes this the one process that records and continues Calls, until the store and its recorders are gone.
    pub(crate) fn lock_recording(&self) -> Result<Arc<RecordingLock>> {
        if let Some(lock) = self.recording_lock.get() {
            return Ok(lock.clone());
        }
        let file = lock_file(&self.folder, "recording.lock")?;
        let began = Instant::now();
        while !is_locked(&file)? {
            if began.elapsed() > ALMOST_FREE {
                return Err(Error::InUse);
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(self.recording_lock.get_or_init(|| Arc::new(RecordingLock { _file: file, taken: Mutex::default() })).clone())
    }

    /// See [`Sure`].
    pub fn sure(&self) -> Sure {
        Sure(self.folder.join(SURE))
    }

    /// Writes a file somewhere else than in the folder of the store. It only gets its name once it is complete and still
    /// `is_wanted`. What has that name already stays, unless this `replaces` it.
    pub(crate) fn write_file(
        &self,
        path: &Path,
        replaces: bool,
        is_wanted: impl FnOnce() -> bool,
        write: impl FnOnce(&mut File) -> Result<()>,
    ) -> Result<Naming> {
        let path = std::path::absolute(path)?;
        let (name, file, written) = self.write_beside(&path, write)?;
        let result = written.and_then(|()| {
            if !is_wanted() {
                return Ok(Naming::Unwanted);
            }
            let result = if replaces { file.persist(&path) } else { file.persist_noclobber(&path) };
            match result {
                Ok(_) => Ok(Naming::Done),
                Err(error) if !replaces && error.error.kind() == io::ErrorKind::AlreadyExists => Ok(Naming::Taken),
                Err(error) => Err(error.error.into()),
            }
        });
        let forgotten = self.forget_file(&name);
        let naming = result?;
        forgotten?;
        Ok(naming)
    }

    /// Puts a new file in the place of the one that is there, and asks what that one holds. When that isn't as it
    /// `was_expected`, the old one comes back and this gives `false`.
    pub(crate) fn swap_file(
        &self,
        path: &Path,
        write: impl FnOnce(&mut File) -> Result<()>,
        was_expected: impl Fn(&Path) -> bool,
    ) -> Result<bool> {
        let path = std::path::absolute(path)?;
        let (name, file, written) = self.write_beside(&path, write)?;
        // From here on it can be the only place of what somebody else wrote, so no start removes it.
        let forgotten = self.forget_file(&name);
        written?;
        forgotten?;
        if !was_expected(&path) {
            return Ok(false);
        }
        match swap(file.path(), &path) {
            Ok(()) => {}
            // Not every disk can do that. Then the look right before has to do.
            Err(error) if is_unable(&error) => return Ok(file.persist(&path).map(|_| true).map_err(|it| it.error)?),
            Err(error) => return Err(error.into()),
        }
        let is_done = was_expected(file.path());
        if !is_done && let Err(error) = swap(file.path(), &path) {
            // Better a strange file beside it than a change that is gone.
            let _ = file.keep();
            return Err(error.into());
        }
        Ok(is_done)
    }

    /// Writes a new file in the same folder, for the place of another one. Nobody else touches it while it is open.
    fn write_beside(
        &self,
        path: &Path,
        write: impl FnOnce(&mut File) -> Result<()>,
    ) -> Result<(String, NamedTempFile, Result<()>)> {
        let folder = path.parent().ok_or(io::Error::from(io::ErrorKind::InvalidFilename))?;
        loop {
            let (name, mut file) = self.unfinished_file(folder)?;
            // The lock says that somebody still works on it. The next start removes it when nobody does.
            file.as_file().lock()?;
            // Another connection can have taken it for abandoned before that.
            if file.path().exists() {
                self.db.execute("INSERT OR IGNORE INTO unfinished_files (path) VALUES (?1)", [&name])?;
                let written = write(file.as_file_mut()).and_then(|()| Ok(file.as_file().sync_all()?));
                return Ok((name, file, written));
            }
        }
    }

    /// Its name is known before it is there, so that a kill at any moment leaves nothing that the next start doesn't find.
    fn unfinished_file(&self, folder: &Path) -> Result<(String, NamedTempFile)> {
        let mut name = String::new();
        let mut noted = Ok(());
        let file = tempfile::Builder::new().prefix(TEMPORARY).make_in(folder, |path| {
            name = path.to_str().ok_or(io::ErrorKind::InvalidFilename)?.to_owned();
            noted = self.db.execute("INSERT INTO unfinished_files (path) VALUES (?1)", [&name]).map(drop);
            if noted.is_err() {
                return Err(io::ErrorKind::Other.into());
            }
            let mut options = File::options();
            // Nobody else on this Mac may read it.
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let file = options.read(true).write(true).create_new(true).open(path);
            file.inspect_err(|_| drop(self.forget_file(&name)))
        });
        noted?;
        Ok((name, file?))
    }

    fn forget_file(&self, name: &str) -> Result<()> {
        self.db.execute("DELETE FROM unfinished_files WHERE path = ?1", [name])?;
        Ok(())
    }

    /// Removes what killed processes left behind. It can hold text that was deleted since.
    pub(crate) fn remove_abandoned(&self) -> Result<()> {
        let file = lock_file(&self.folder, "steno.lock")?;
        if is_locked(&file)? {
            remove_temporary(&self.folder)?;
            self.finish_removals()?;
        }
        for name in unfinished_files(&self.db)? {
            let path = Path::new(&name);
            match File::open(path) {
                Ok(file) if is_locked(&file)? => {
                    crate::remove_if_there(path)?;
                    self.forget_file(&name)?;
                }
                // On a disk that isn't there now, it can still come back.
                Err(error) if error.kind() == io::ErrorKind::NotFound && path.parent().is_some_and(Path::exists) => {
                    // Somebody can just be making it. They note it once more when it is there, and that waits for this.
                    let step = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
                    if !path.exists() {
                        self.forget_file(&name)?;
                    }
                    step.commit()?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// Lets two files change places at once, so that neither is ever gone.
#[cfg(target_os = "macos")]
fn swap(one: &Path, other: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let [one, other] = [one, other].map(|path| CString::new(path.as_os_str().as_bytes()));
    // SAFETY: both are strings with a zero at the end.
    let result = unsafe { libc::renamex_np(one?.as_ptr(), other?.as_ptr(), libc::RENAME_SWAP) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(not(target_os = "macos"))]
fn swap(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

fn is_unable(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput)
}

fn unfinished_files(db: &Connection) -> Result<Vec<String>> {
    let mut query = db.prepare("SELECT path FROM unfinished_files")?;
    Ok(query.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::KeyStore;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Default)]
    pub(crate) struct Keys(Mutex<Option<Vec<u8>>>);

    impl KeyStore for Keys {
        fn read(&self, _: &str) -> Result<Vec<u8>> {
            self.0.lock().unwrap().clone().ok_or(Error::KeyMissing)
        }

        fn write(&self, _: &str, key: &[u8]) -> Result<()> {
            *self.0.lock().unwrap() = Some(key.into());
            Ok(())
        }
    }

    /// Without that, a crash would leave a part of a Call in the owner's folder.
    #[test]
    fn a_file_that_is_being_written_is_never_forgotten() {
        let folder = tempfile::tempdir().unwrap();
        let keys = Keys::default();
        let open = || Store::open(&folder.path().join("store"), &keys).unwrap();
        let (store, others, is_over) = (open(), [open(), open(), open()], AtomicBool::new(false));
        let mut forgotten = 0;
        thread::scope(|threads| {
            for other in others {
                threads.spawn(|| {
                    let other = other;
                    while !is_over.load(Ordering::Relaxed) {
                        other.remove_abandoned().unwrap();
                    }
                });
            }
            for _ in 0..1_000 {
                let count = || unfinished_files(&store.db).unwrap().len();
                let written = store.write_file(
                    &folder.path().join("call.md"),
                    true,
                    || true,
                    |_| {
                        forgotten += usize::from(count() == 0);
                        thread::sleep(Duration::from_micros(200));
                        forgotten += usize::from(count() == 0);
                        Ok(())
                    },
                );
                if written.is_err() {
                    is_over.store(true, Ordering::Relaxed);
                }
                written.unwrap();
            }
            is_over.store(true, Ordering::Relaxed);
        });
        assert_eq!(forgotten, 0);
    }
}
