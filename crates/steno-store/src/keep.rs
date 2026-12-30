//! How long things stay.

use std::{
    fs::{self, File},
    io,
    time::{Duration, Instant, SystemTime},
};

use serde::{Deserialize, Serialize};

use crate::{CallId, CallState, DictationId, Error, Result, Store, folder, found, key::hex, to_millis};

/// The end of the name of a recording that is on its way out.
const REMOVED: &str = "removed";
/// How long to wait for readers before giving up on emptying the log.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// How many days each kind of thing stays. `None` keeps it for ever. Audio goes with its text at the latest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keep {
    pub dictations: Option<u32>,
    pub dictation_audio: Option<u32>,
    /// A Call as a whole, with its transcripts, Notes and Artifacts.
    pub calls: Option<u32>,
    pub call_audio: Option<u32>,
    /// What Tab learned from.
    pub learned: Option<u32>,
}

impl Default for Keep {
    fn default() -> Self {
        Self { dictations: Some(90), dictation_audio: Some(7), calls: None, call_audio: Some(30), learned: Some(90) }
    }
}

impl Store {
    pub fn keep(&self) -> Result<Keep> {
        Ok(self.setting("keep")?.unwrap_or_default())
    }

    pub fn set_keep(&self, keep: &Keep) -> Result<()> {
        self.set_setting("keep", keep)
    }

    /// Removes everything that has been here for longer than [`Keep`] says. A Call counts from when it stopped, and stays as
    /// long as its transcript isn't complete. Markdown files belong to the owner and stay too.
    ///
    /// This and deleting one thing wait while an export runs.
    pub fn clear(&mut self, now: SystemTime) -> Result<()> {
        let _lock = folder::lock(&self.folder)?;
        let keep = self.keep()?;
        // Nothing is from before 1970, so what stays for ever compares with that.
        let before = |days: Option<u32>| {
            let age = days.map(|days| Duration::from_secs(u64::from(days) * 24 * 60 * 60));
            age.and_then(|age| now.checked_sub(age)).map_or(0, to_millis)
        };
        let dictations = before(keep.dictations);
        let calls = before(keep.calls);
        self.remove_recordings("dictations.at < ?1", dictations.max(before(keep.dictation_audio)))?;
        self.remove_recordings("calls.is_complete AND calls.stopped_at < ?1", calls.max(before(keep.call_audio)))?;
        self.db.execute("DELETE FROM dictations WHERE at < ?1", [dictations])?;
        self.db.execute("DELETE FROM calls WHERE is_complete AND stopped_at < ?1", [calls])?;
        self.db.execute("DELETE FROM learned WHERE at < ?1", [before(keep.learned)])?;
        self.empty_log()
    }

    pub fn delete_dictation(&mut self, id: DictationId) -> Result<()> {
        let _lock = folder::lock(&self.folder)?;
        self.remove_recordings("dictations.id = ?1", id.0)?;
        found(self.db.execute("DELETE FROM dictations WHERE id = ?1", [id.0])?)?;
        self.empty_log()
    }

    /// A running Call has to be stopped first.
    pub fn delete_call(&mut self, id: CallId) -> Result<()> {
        let _lock = folder::lock(&self.folder)?;
        if self.call(id)?.state == CallState::Running {
            return Err(Error::CallIsRunning);
        }
        self.remove_recordings("calls.id = ?1", id.0)?;
        found(self.db.execute("DELETE FROM calls WHERE id = ?1", [id.0])?)?;
        self.empty_log()
    }

    /// Each file goes before its row, because on a full disk the row needs the room of the file. The new name says that a
    /// missing recording isn't an accident, when this stops halfway. Needs the lock of the folder.
    fn remove_recordings(&self, which: &str, value: i64) -> Result<()> {
        let mut query = self.db.prepare(&format!(
            "SELECT recordings.id FROM recordings
                LEFT JOIN dictations ON dictations.id = dictation LEFT JOIN calls ON calls.id = call WHERE {which}"
        ))?;
        let ids = query.query_map([value], |row| row.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            let path = self.recording_path(&id);
            match fs::rename(&path, path.with_extension(REMOVED)) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => self.forget_recording(&hex(&id))?,
                result => result?,
            }
        }
        self.finish_removals()
    }

    /// Needs the lock of the folder.
    pub(crate) fn finish_removals(&self) -> Result<()> {
        let recordings = folder::recordings(&self.folder);
        if !recordings.try_exists()? {
            return Ok(());
        }
        for entry in fs::read_dir(recordings)? {
            let path = entry?.path();
            if path.extension().is_some_and(|end| end == REMOVED) {
                File::options().write(true).open(&path)?.set_len(0)?;
                self.forget_recording(&path.file_stem().unwrap_or_default().to_string_lossy())?;
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    fn forget_recording(&self, id: &str) -> Result<()> {
        self.db.execute("DELETE FROM recordings WHERE id = unhex(?1)", [id])?;
        Ok(())
    }

    /// The write-ahead log still holds deleted text, until this moves it into the database and empties it. That has to
    /// wait for whoever still reads what was there before.
    pub(crate) fn empty_log(&self) -> Result<()> {
        let start = Instant::now();
        // SQLite waits a few seconds by itself each time.
        while self.db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get::<_, bool>(0))? {
            if start.elapsed() > LONGEST_WAIT {
                return Err(Error::StillInLog);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::KeyStore;

    struct Memory(Mutex<Vec<u8>>);

    impl KeyStore for Memory {
        fn read(&self, _: &str) -> Result<Vec<u8>> {
            self.0.lock().map(|key| key.clone()).map_err(|_| Error::KeyMissing)
        }

        fn write(&self, _: &str, key: &[u8]) -> Result<()> {
            *self.0.lock().unwrap() = key.to_vec();
            Ok(())
        }
    }

    /// In here because only a connection can read for so long that emptying the log has to wait.
    #[test]
    fn deleted_text_leaves_the_log_once_nobody_reads_any_more() {
        let folder = tempfile::tempdir().unwrap();
        let keys = Memory(Mutex::default());
        let mut store = Store::open(folder.path(), &keys).unwrap();
        let id = store.start_dictation("Mail", SystemTime::now()).unwrap();
        store.save_dictation(id, "zebra", "zebra").unwrap();
        store.db.busy_timeout(Duration::from_millis(20)).unwrap();
        let reader = Store::open(folder.path(), &keys).unwrap();
        reader.db.execute_batch("BEGIN; SELECT count(*) FROM dictations").unwrap();
        let reading = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            reader.db.execute_batch("COMMIT").unwrap();
            reader
        });
        store.delete_dictation(id).unwrap();
        let log = std::path::PathBuf::from(store.db.path().unwrap().to_owned() + "-wal");
        assert_eq!(log.metadata().unwrap().len(), 0);
        reading.join().unwrap();
    }

    /// In here because a search can't show it: SQLite normally only hides deleted words, and leaves them in its index.
    #[test]
    fn no_deleted_word_stays_in_the_search_index() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::open(folder.path(), &Memory(Mutex::default())).unwrap();
        let is_there = |store: &Store, word: &str| -> bool {
            // The index as SQLite stores it.
            let query = "SELECT count(*) FROM dictation_words_data WHERE instr(block, CAST(?1 AS BLOB))";
            store.db.query_row(query, [word], |row| row.get::<_, i64>(0)).unwrap() > 0
        };
        let ids = ["zebra", "giraffe"].map(|text| {
            let id = store.start_dictation("Mail", SystemTime::now()).unwrap();
            store.save_dictation(id, text, text).unwrap();
            id
        });
        assert!(is_there(&store, "zebra") && is_there(&store, "giraffe"));
        store.delete_dictation(ids[0]).unwrap();
        assert!(!is_there(&store, "zebra") && is_there(&store, "giraffe"));
    }
}
