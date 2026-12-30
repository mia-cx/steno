//! The Notes of a Call, and the documents made from it.

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{CallId, Result, Store, found};

/// What the Notes of a Call say, for search and the Markdown file. Their title is the one of the Call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesText {
    pub summary: String,
    pub decisions: Vec<NoteLine>,
    pub todos: Vec<NoteLine>,
    pub questions: Vec<NoteLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteLine {
    pub text: String,
    /// The moment in the recording when it was said. `None` for a line that the owner added.
    pub at: Option<u64>,
}

/// A document made from a Call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    /// A file name, such as "spec.md". A Call has one Artifact with each name.
    pub name: String,
    pub content: Vec<u8>,
}

impl Store {
    /// Replaces the Notes. Call this after every change. `state` is what their maker needs to go on after a restart, and
    /// the store doesn't look into it. So `text` says what they hold.
    pub fn save_notes(&self, call: CallId, state: &impl Serialize, text: &NotesText) -> Result<()> {
        let sql = "UPDATE calls SET notes_state = ?2, notes_text = ?3 WHERE id = ?1";
        let row = params![call.0, serde_json::to_string(state)?, serde_json::to_string(text)?];
        found(self.db.execute(sql, row)?)
    }

    /// The state of the Notes. `None` when there are none yet.
    pub fn notes<T: DeserializeOwned>(&self, call: CallId) -> Result<Option<T>> {
        self.json("SELECT notes_state FROM calls WHERE id = ?1", params![call.0])
    }

    pub(crate) fn notes_text(&self, call: CallId) -> Result<Option<NotesText>> {
        self.json("SELECT notes_text FROM calls WHERE id = ?1", params![call.0])
    }

    /// Replaces the Artifact with the same name. It is finished, so it has no state any more.
    pub fn save_artifact(&self, call: CallId, artifact: &Artifact) -> Result<()> {
        let sql = "INSERT OR REPLACE INTO artifacts (call, name, content) VALUES (?1, ?2, ?3)";
        self.db.execute(sql, params![call.0, artifact.name, artifact.content])?;
        Ok(())
    }

    /// Saves an Artifact that a model still works on, with its state, like [`save_notes`](Self::save_notes). While the owner
    /// writes in it, the content is without that, and [`written_in`](Self::written_in) finds it after a crash.
    pub fn save_draft(
        &self,
        call: CallId,
        artifact: &Artifact,
        state: &impl Serialize,
        is_written_in: bool,
    ) -> Result<()> {
        let sql = "INSERT OR REPLACE INTO artifacts (call, name, content, state, is_written_in)
            VALUES (?1, ?2, ?3, ?4, ?5)";
        let state = serde_json::to_string(state)?;
        self.db.execute(sql, params![call.0, artifact.name, artifact.content, state, is_written_in])?;
        Ok(())
    }

    /// The Calls with a draft that the owner was writing in when everything stopped.
    pub fn written_in(&self) -> Result<Vec<CallId>> {
        let mut query = self.db.prepare("SELECT DISTINCT call FROM artifacts WHERE is_written_in ORDER BY call")?;
        let calls = query.query_map([], |row| Ok(CallId(row.get(0)?)))?;
        Ok(calls.collect::<rusqlite::Result<_>>()?)
    }

    /// Keeps an image of a whiteboard, unless this Call has it already.
    pub fn save_image(&self, call: CallId, name: &str, content: &str) -> Result<()> {
        let sql = "INSERT INTO images (call, name, content) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING";
        self.db.execute(sql, params![call.0, name, content])?;
        Ok(())
    }

    pub fn image(&self, call: CallId, name: &str) -> Result<Option<String>> {
        let query = "SELECT content FROM images WHERE call = ?1 AND name = ?2";
        Ok(self.db.query_row(query, params![call.0, name], |row| row.get(0)).optional()?)
    }

    /// Deletes all images of a Call except these.
    pub fn keep_images(&self, call: CallId, names: &[String]) -> Result<()> {
        let sql = "DELETE FROM images WHERE call = ?1 AND name NOT IN (SELECT value FROM json_each(?2))";
        self.db.execute(sql, params![call.0, serde_json::to_string(names)?])?;
        Ok(())
    }

    /// Deletes the Artifact with this name, when there is one.
    pub fn delete_artifact(&self, call: CallId, name: &str) -> Result<()> {
        self.db.execute("DELETE FROM artifacts WHERE call = ?1 AND name = ?2", params![call.0, name])?;
        Ok(())
    }

    /// The state of the draft with this name. `None` when that Artifact isn't a draft.
    pub fn draft<T: DeserializeOwned>(&self, call: CallId, name: &str) -> Result<Option<T>> {
        self.json("SELECT state FROM artifacts WHERE call = ?1 AND name = ?2", params![call.0, name])
    }

    /// Drafts too.
    pub fn artifacts(&self, call: CallId) -> Result<Vec<Artifact>> {
        let mut query = self.db.prepare("SELECT name, content FROM artifacts WHERE call = ?1 ORDER BY name")?;
        let artifacts = query.query_map([call.0], |row| Ok(Artifact { name: row.get(0)?, content: row.get(1)? }))?;
        Ok(artifacts.collect::<rusqlite::Result<_>>()?)
    }

    /// What agents know the private details of this Call by, each with the detail.
    pub fn stand_ins(&self, call: CallId) -> Result<Vec<(String, String)>> {
        let mut query = self.db.prepare_cached("SELECT stand_in, detail FROM stand_ins WHERE call = ?1")?;
        let all = query.query_map([call.0], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds those that are new. When one of them means something else already, nothing changes and this is
    /// [`Error::NotFound`](crate::Error::NotFound).
    pub fn save_stand_ins<'a>(&self, call: CallId, all: impl Iterator<Item = (&'a str, &'a str)>) -> Result<()> {
        let step = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        for (stand_in, detail) in all {
            let sql = "INSERT INTO stand_ins (call, stand_in, detail) VALUES (?1, ?2, ?3)
                ON CONFLICT DO UPDATE SET detail = detail WHERE detail = excluded.detail";
            found(step.prepare_cached(sql)?.execute(params![call.0, stand_in, detail])?)?;
        }
        Ok(step.commit()?)
    }

    fn json<T: DeserializeOwned>(&self, query: &str, which: impl rusqlite::Params) -> Result<Option<T>> {
        let value: Option<String> = self.db.query_row(query, which, |row| row.get(0))?;
        Ok(value.map(|value| serde_json::from_str(&value)).transpose()?)
    }
}
