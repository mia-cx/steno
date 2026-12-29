//! Memos: dictations from the iPhone that go somewhere.

use std::time::SystemTime;

use rusqlite::{
    Row, params,
    types::{FromSql, FromSqlError, FromSqlResult, ValueRef},
};

use crate::{Dictation, DictationId, Result, Store, dictations::dictation, found, to_millis};

/// What a dictation has more when it is a Memo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Memo {
    /// From outside, such as the link that started it.
    pub id: String,
    pub destination: Destination,
    pub delivery: Delivery,
    /// Whether everything in it is heard and clean.
    pub is_finished: bool,
}

/// Where a Memo goes once it is finished. The database holds these numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    /// A new note in Obsidian.
    NewNote = 0,
    /// Today's daily note in Obsidian.
    DailyNote = 1,
    /// The cursor in Obsidian.
    Cursor = 2,
    /// Steno doesn't bring it there itself. Shortcuts or the owner takes it.
    OtherApp = 3,
}

/// How far a Memo is on its way. The database holds these numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Waiting = 0,
    /// Nobody answered yet that it arrived.
    Sent = 1,
    Delivered = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartedMemo {
    New(DictationId),
    /// There was a Memo with this id already, because a link can come twice.
    Existing(DictationId),
}

impl Store {
    /// Like [`start_dictation`](Self::start_dictation), so call this before recording. A Memo for
    /// [another app](Destination::OtherApp) counts as delivered from the start.
    pub fn start_memo(&self, id: &str, destination: Destination, at: SystemTime) -> Result<StartedMemo> {
        let delivery = if destination == Destination::OtherApp { Delivery::Delivered } else { Delivery::Waiting };
        let sql = "INSERT INTO dictations (app, at, memo_id, destination, delivery) VALUES ('', ?1, ?2, ?3, ?4)
            ON CONFLICT (memo_id) DO NOTHING";
        let row = params![to_millis(at), id, destination as i64, delivery as i64];
        if self.db.execute(sql, row)? == 0 {
            return Ok(StartedMemo::Existing(self.memo(id)?.id));
        }
        Ok(StartedMemo::New(DictationId(self.db.last_insert_rowid())))
    }

    pub fn memo(&self, id: &str) -> Result<Dictation> {
        let mut query = self.db.prepare("SELECT * FROM dictations WHERE memo_id = ?1")?;
        Ok(query.query_row([id], dictation)?)
    }

    /// The Memos that nobody confirmed yet, the oldest first. Some may not be finished.
    pub fn undelivered_memos(&self) -> Result<Vec<Dictation>> {
        let mut query = self.db.prepare("SELECT * FROM dictations WHERE delivery < ?1 ORDER BY at, id")?;
        Ok(query.query_map([Delivery::Delivered as i64], dictation)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Call this once everything in a Memo is heard, clean and saved.
    pub fn finish_memo(&self, id: &str) -> Result<()> {
        found(self.db.execute("UPDATE dictations SET is_finished = 1 WHERE memo_id = ?1", [id])?)
    }

    /// Takes a Memo one step further: from waiting to sent, or from sent to delivered. Anything else changes nothing,
    /// because an answer can come late or twice, and any website can claim that a Memo arrived which was never sent.
    pub fn set_delivery(&self, id: &str, delivery: Delivery) -> Result<()> {
        self.memo(id)?;
        let sql = "UPDATE dictations SET delivery = ?2 WHERE memo_id = ?1 AND delivery = ?2 - 1";
        self.db.execute(sql, params![id, delivery as i64])?;
        Ok(())
    }
}

impl Memo {
    pub(crate) fn of(row: &Row) -> rusqlite::Result<Option<Self>> {
        let Some(id) = row.get("memo_id")? else { return Ok(None) };
        Ok(Some(Self {
            id,
            destination: row.get("destination")?,
            delivery: row.get("delivery")?,
            is_finished: row.get("is_finished")?,
        }))
    }
}

impl FromSql for Destination {
    fn column_result(value: ValueRef) -> FromSqlResult<Self> {
        one_of(value, [Self::NewNote, Self::DailyNote, Self::Cursor, Self::OtherApp])
    }
}

impl FromSql for Delivery {
    fn column_result(value: ValueRef) -> FromSqlResult<Self> {
        one_of(value, [Self::Waiting, Self::Sent, Self::Delivered])
    }
}

fn one_of<T: Copy, const N: usize>(value: ValueRef, all: [T; N]) -> FromSqlResult<T> {
    let number = value.as_i64()?;
    let found = usize::try_from(number).ok().and_then(|number| all.get(number).copied());
    found.ok_or(FromSqlError::OutOfRange(number))
}
