//! What the owner dictated, and what Tab learned from.

use std::time::SystemTime;

use rusqlite::{Row, Transaction, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::{Memo, Result, Store, found, from_millis, to_millis};

/// Never used for another dictation, also after an export or when this one is deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DictationId(pub i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dictation {
    pub id: DictationId,
    /// The app that the text was for. Empty for a Memo, which has a destination.
    pub app: String,
    pub at: SystemTime,
    /// As the speech model heard it. Empty until it is saved, so after a crash the sound can still become text.
    pub raw: String,
    pub cleaned: String,
    /// Whether the text was seen in the field that it was for.
    pub is_inserted: bool,
    /// Only for a Memo.
    pub memo: Option<Memo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LearnedId(i64);

impl Store {
    /// Call this before recording, so that the sound of a dictation that crashes can be found again.
    pub fn start_dictation(&self, app: &str, at: SystemTime) -> Result<DictationId> {
        self.db.execute("INSERT INTO dictations (app, at) VALUES (?1, ?2)", params![app, to_millis(at)])?;
        Ok(DictationId(self.db.last_insert_rowid()))
    }

    pub fn save_dictation(&self, id: DictationId, raw: &str, cleaned: &str) -> Result<()> {
        let sql = "UPDATE dictations SET raw = ?2, cleaned = ?3 WHERE id = ?1";
        found(self.db.execute(sql, params![id.0, raw, cleaned])?)
    }

    /// Call this once the text is in its field.
    pub fn mark_inserted(&self, id: DictationId) -> Result<()> {
        found(self.db.execute("UPDATE dictations SET is_inserted = 1 WHERE id = ?1", [id.0])?)
    }

    /// Throws dictations away at once, or takes that back. After this they are in no list and no search, whatever happens to
    /// the app. Follow it with [`delete_dictation`](Self::delete_dictation) for each, which takes longer. The ones that are
    /// gone already don't matter.
    pub fn set_discarded(&self, dictations: &[DictationId], is_discarded: bool) -> Result<()> {
        let step = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        for id in dictations {
            let sql = "UPDATE dictations SET is_discarded = ?2 WHERE id = ?1";
            step.prepare_cached(sql)?.execute(params![id.0, is_discarded])?;
        }
        Ok(step.commit()?)
    }

    /// The ones that the app didn't get to delete before it stopped.
    pub fn discarded(&self) -> Result<Vec<DictationId>> {
        let mut query = self.db.prepare("SELECT id FROM dictations WHERE is_discarded")?;
        Ok(query.query_map([], |row| Ok(DictationId(row.get(0)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    /// The newest ones first.
    pub fn dictations(&self, most: usize) -> Result<Vec<Dictation>> {
        let mut query =
            self.db.prepare("SELECT * FROM dictations WHERE NOT is_discarded ORDER BY at DESC, id DESC LIMIT ?1")?;
        Ok(query.query_map([most], dictation)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn dictation(&self, id: DictationId) -> Result<Dictation> {
        let mut query = self.db.prepare("SELECT * FROM dictations WHERE id = ?1")?;
        Ok(query.query_row([id.0], dictation)?)
    }

    /// Keeps something that Tab learned from, and when that was written. What it looks like is up to `steno-tab`.
    pub fn add_learned(&self, at: SystemTime, learned: &impl Serialize) -> Result<LearnedId> {
        let sql = "INSERT INTO learned (at, value) VALUES (?1, ?2)";
        self.db.execute(sql, params![to_millis(at), serde_json::to_string(learned)?])?;
        Ok(LearnedId(self.db.last_insert_rowid()))
    }

    /// Keeps many of them, all or none, and says how many are new. The same text from the same moment is there only once.
    pub fn add_all_learned<T: Serialize>(&mut self, all: impl IntoIterator<Item = (SystemTime, T)>) -> Result<usize> {
        let step = self.db.transaction()?;
        let mut count = 0;
        for (at, learned) in all {
            let sql = "INSERT INTO learned (at, value) SELECT ?1, ?2
                WHERE NOT EXISTS (SELECT 1 FROM learned WHERE at = ?1 AND value = ?2)";
            count += step.prepare_cached(sql)?.execute(params![to_millis(at), serde_json::to_string(&learned)?])?;
        }
        step.commit()?;
        Ok(count)
    }

    /// Everything Tab learned from, the oldest first.
    pub fn learned<T: DeserializeOwned>(&self) -> Result<Vec<(LearnedId, T)>> {
        self.last_learned(usize::MAX)
    }

    /// The last that was written of it, no more than this many, the oldest first.
    pub fn last_learned<T: DeserializeOwned>(&self, most: usize) -> Result<Vec<(LearnedId, T)>> {
        let last = "SELECT id, value, at FROM learned ORDER BY at DESC, id DESC LIMIT ?1";
        let mut query = self.db.prepare(&format!("SELECT * FROM ({last}) ORDER BY at, id"))?;
        // A number below zero is no limit.
        let mut rows = query.query([i64::try_from(most).unwrap_or(-1)])?;
        let mut learned = Vec::new();
        while let Some(row) = rows.next()? {
            learned.push((LearnedId(row.get(0)?), serde_json::from_str(&row.get::<_, String>(1)?)?));
        }
        Ok(learned)
    }

    pub fn count_learned(&self) -> Result<usize> {
        Ok(self.db.query_row("SELECT count(*) FROM learned", [], |row| row.get(0))?)
    }

    pub fn delete_learned(&self, id: LearnedId) -> Result<()> {
        found(self.db.execute("DELETE FROM learned WHERE id = ?1", [id.0])?)?;
        self.empty_log()
    }

    pub fn delete_all_learned(&self) -> Result<()> {
        self.db.execute("DELETE FROM learned", [])?;
        self.empty_log()
    }
}

pub(crate) fn dictation(row: &Row) -> rusqlite::Result<Dictation> {
    Ok(Dictation {
        id: DictationId(row.get("id")?),
        app: row.get("app")?,
        at: from_millis(row.get("at")?),
        raw: row.get("raw")?,
        cleaned: row.get("cleaned")?,
        is_inserted: row.get("is_inserted")?,
        memo: Memo::of(row)?,
    })
}
