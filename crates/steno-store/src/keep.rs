//! How long things stay.

use std::time::{Duration, SystemTime};

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{CallId, DictationId, Result, Store, found, remove_if_there, to_millis};

/// How many days each kind of thing stays. `None` keeps it for ever. Audio goes with its text at the latest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keep {
    pub dictations: Option<u32>,
    pub dictation_audio: Option<u32>,
    /// A Call as a whole, with its transcripts, Notes and Artifacts.
    pub calls: Option<u32>,
    pub call_audio: Option<u32>,
}

impl Default for Keep {
    fn default() -> Self {
        Self { dictations: Some(90), dictation_audio: Some(7), calls: None, call_audio: Some(30) }
    }
}

impl Store {
    pub fn keep(&self) -> Result<Keep> {
        Ok(self.setting("keep")?.unwrap_or_default())
    }

    pub fn set_keep(&self, keep: &Keep) -> Result<()> {
        self.set_setting("keep", keep)
    }

    /// Removes everything that has been here for longer than [`Keep`] says. A Call counts from when it stopped, so a
    /// running one always stays. Markdown files belong to the owner and stay too.
    pub fn clear(&mut self, now: SystemTime) -> Result<()> {
        let keep = self.keep()?;
        // Nothing is from before 1970, so what stays for ever compares with that.
        let before = |days: Option<u32>| {
            let age = days.map(|days| Duration::from_secs(u64::from(days) * 24 * 60 * 60));
            age.and_then(|age| now.checked_sub(age)).map_or(0, to_millis)
        };
        let dictations = before(keep.dictations);
        let calls = before(keep.calls);
        self.remove_recordings("dictations.at < ?1", dictations.max(before(keep.dictation_audio)))?;
        self.remove_recordings("calls.stopped_at < ?1", calls.max(before(keep.call_audio)))?;
        self.db.execute("DELETE FROM dictations WHERE at < ?1", [dictations])?;
        self.db.execute("DELETE FROM calls WHERE stopped_at < ?1", [calls])?;
        self.empty_log()
    }

    pub fn delete_dictation(&mut self, id: DictationId) -> Result<()> {
        self.remove_recordings("dictations.id = ?1", id.0)?;
        found(self.db.execute("DELETE FROM dictations WHERE id = ?1", [id.0])?)?;
        self.empty_log()
    }

    pub fn delete_call(&mut self, id: CallId) -> Result<()> {
        self.remove_recordings("calls.id = ?1", id.0)?;
        found(self.db.execute("DELETE FROM calls WHERE id = ?1", [id.0])?)?;
        self.empty_log()
    }

    /// Each file goes before its row. When this stops halfway, the row is still there to find the file with next time.
    fn remove_recordings(&self, which: &str, value: i64) -> Result<()> {
        let mut query = self.db.prepare(&format!(
            "SELECT recordings.id FROM recordings
                LEFT JOIN dictations ON dictations.id = dictation LEFT JOIN calls ON calls.id = call WHERE {which}"
        ))?;
        let ids = query.query_map([value], |row| row.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            remove_if_there(&self.recording_path(&id))?;
            self.db.execute("DELETE FROM recordings WHERE id = ?1", params![id])?;
        }
        Ok(())
    }

    /// The write-ahead log still holds deleted text, until this moves it into the database and empties it.
    pub(crate) fn empty_log(&self) -> Result<()> {
        Ok(self.db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::{Error, KeyStore};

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
