//! Calls, with everything that belongs to them.

use std::{collections::BTreeMap, time::SystemTime};

use jiff::{Timestamp, tz::TimeZone};
use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};
use steno_core::transcript::{Checkpoint, SourceId, SpeakerId, Transcript, Turn, TurnChange, TurnId, Update};

use crate::{Error, Result, Store, found, from_millis, key::random, to_millis};

/// Never used for another Call, also after an export or when this one is deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CallId(pub i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub id: CallId,
    pub title: String,
    pub started_at: SystemTime,
    pub state: CallState,
    pub sources: Vec<Source>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallState {
    /// Nobody stopped it. When the app starts, that means that a crash cut it off.
    Running,
    /// The owner stopped it, and its transcript hasn't caught up with the recording yet.
    Stopped(SystemTime),
    Complete(SystemTime),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub id: SourceId,
    pub name: String,
    /// For [`Turns::resume`](steno_core::turns::Turns::resume), and where to hear the recording again from.
    pub resume_from: Checkpoint,
}

/// What the owner said about the Speakers of a Call. It stays beside the turns, which keep their own Speakers for ever.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Speakers {
    names: BTreeMap<SpeakerId, String>,
    people: BTreeMap<SpeakerId, SpeakerId>,
}

/// One line of the Notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// In Markdown.
    pub text: String,
    /// Where it was said.
    pub turn: Option<TurnId>,
    /// The owner changed this line, so Steno leaves it alone.
    pub is_from_owner: bool,
}

/// A document made from a Call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    /// A file name, such as "spec.md". A Call has one Artifact with each name.
    pub name: String,
    pub content: Vec<u8>,
}

impl Store {
    /// One Call runs at a time. After a crash the last one still does, until [`resume_calls`](Self::resume_calls) finds it
    /// and it is stopped.
    pub fn start_call(&self, title: &str, at: SystemTime) -> Result<CallId> {
        self.lock_recording()?;
        if !self.calls_where("stopped_at IS NULL")?.is_empty() {
            return Err(Error::CallIsRunning);
        }
        let offset = Timestamp::try_from(at).map_or(0, |at| TimeZone::system().to_offset(at).seconds());
        let sql = "INSERT INTO calls (title, started_at, utc_offset, mark) VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![title, to_millis(at), offset, random::<16>()])?;
        Ok(CallId(self.db.last_insert_rowid()))
    }

    pub fn add_source(&self, call: CallId, name: &str) -> Result<SourceId> {
        let sql = "INSERT INTO sources (call, number, name)
            VALUES (?1, (SELECT coalesce(max(number) + 1, 0) FROM sources WHERE call = ?1), ?2) RETURNING number";
        Ok(SourceId(self.db.query_row(sql, params![call.0, name], |row| row.get(0))?))
    }

    /// The Calls whose transcript isn't complete: the one that a crash cut off, and stopped ones that still have to catch up.
    /// The newest comes first. Ask this when the app starts, and not while a Call is transcribed: turns that could still
    /// grow are finished now, because [`Turns::resume`](steno_core::turns::Turns::resume) goes on with new ones.
    pub fn resume_calls(&self) -> Result<Vec<Call>> {
        self.lock_recording()?;
        let sql = "UPDATE turns SET is_finished = 1
            WHERE NOT is_finished AND call IN (SELECT id FROM calls WHERE NOT is_complete)";
        self.db.execute(sql, [])?;
        self.calls_where("NOT is_complete")
    }

    /// Only for a Call that ends on purpose, when its recordings are finished.
    pub fn stop_call(&self, call: CallId, at: SystemTime) -> Result<()> {
        self.lock_recording()?;
        found(self.db.execute("UPDATE calls SET stopped_at = ?2 WHERE id = ?1", params![call.0, to_millis(at)])?)
    }

    /// Call this once everything in the recordings of a stopped Call is in its transcript, and
    /// [`Turns::finish`](steno_core::turns::Turns::finish) was saved.
    pub fn complete_call(&self, call: CallId) -> Result<()> {
        self.lock_recording()?;
        let sql = "UPDATE calls SET is_complete = 1 WHERE id = ?1 AND stopped_at IS NOT NULL";
        found(self.db.execute(sql, [call.0])?)
    }

    pub fn rename_call(&self, call: CallId, title: &str) -> Result<()> {
        found(self.db.execute("UPDATE calls SET title = ?2 WHERE id = ?1", params![call.0, title])?)
    }

    /// The newest ones first.
    pub fn calls(&self) -> Result<Vec<Call>> {
        self.calls_where("true")
    }

    pub fn call(&self, id: CallId) -> Result<Call> {
        self.calls_where(&format!("id = {}", id.0))?.pop().ok_or(Error::NotFound)
    }

    fn calls_where(&self, condition: &str) -> Result<Vec<Call>> {
        let mut calls = self.db.prepare(&format!(
            "SELECT id, title, started_at, stopped_at, is_complete FROM calls WHERE {condition} ORDER BY started_at DESC, id DESC"
        ))?;
        let mut sources =
            self.db.prepare("SELECT number, name, resume_from, resume_words FROM sources WHERE call = ?1")?;
        let calls = calls.query_map([], |row| {
            let id = CallId(row.get(0)?);
            let sources = sources.query_map([id.0], |row| {
                let resume_from = Checkpoint { moment: row.get(2)?, words: row.get(3)? };
                Ok(Source { id: SourceId(row.get(0)?), name: row.get(1)?, resume_from })
            })?;
            Ok(Call {
                id,
                title: row.get(1)?,
                started_at: from_millis(row.get(2)?),
                state: match (row.get(3)?, row.get(4)?) {
                    (None, _) => CallState::Running,
                    (Some(at), false) => CallState::Stopped(from_millis(at)),
                    (Some(at), true) => CallState::Complete(from_millis(at)),
                },
                sources: sources.collect::<rusqlite::Result<_>>()?,
            })
        })?;
        Ok(calls.collect::<rusqlite::Result<_>>()?)
    }

    /// Saves what [`Turns`](steno_core::turns::Turns) gave for a Source, in one step, so that after a crash the turns and the
    /// moment to go on from always fit together. Every update has to come here, in order.
    pub fn save_heard(&mut self, call: CallId, source: SourceId, update: &Update) -> Result<()> {
        self.lock_recording()?;
        let step = self.db.transaction()?;
        let Checkpoint { moment, words } = update.resume_from;
        let sql = "UPDATE sources SET resume_from = ?3, resume_words = ?4 WHERE call = ?1 AND number = ?2";
        found(step.prepare_cached(sql)?.execute(params![call.0, source.0, moment, words])?)?;
        for change in &update.changes {
            match change {
                TurnChange::Started(Turn { id, speaker, start, end, text }) => {
                    let sql = "INSERT INTO turns (call, source, number, speaker, start, stop, raw)
                        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
                    let row = params![call.0, id.source.0, id.number, speaker.number, start, end, text];
                    step.prepare_cached(sql)?.execute(row)?;
                }
                TurnChange::Grew { id, end, text } => {
                    let sql = "UPDATE turns SET raw = raw || ?4, stop = ?5
                        WHERE call = ?1 AND source = ?2 AND number = ?3 AND NOT is_finished";
                    let row = params![call.0, id.source.0, id.number, text, end];
                    found(step.prepare_cached(sql)?.execute(row)?)?;
                }
                TurnChange::Finished(id) => {
                    let sql = "UPDATE turns SET is_finished = 1 WHERE call = ?1 AND source = ?2 AND number = ?3";
                    found(step.prepare_cached(sql)?.execute(params![call.0, id.source.0, id.number])?)?;
                }
            }
        }
        Ok(step.commit()?)
    }

    /// The Raw Transcript of one Source.
    pub fn transcript(&self, call: CallId, source: SourceId) -> Result<Transcript> {
        let mut query = self
            .db
            .prepare("SELECT * FROM turns WHERE call = ?1 AND source = ?2 AND is_finished = ?3 ORDER BY number")?;
        let mut turns = |is_finished: bool| {
            query.query_map(params![call.0, source.0, is_finished], turn)?.collect::<rusqlite::Result<Vec<_>>>()
        };
        Ok(Transcript { turns: turns(true)?, growing: turns(false)?.pop(), pending: String::new() })
    }

    /// Saves the cleaned text of a finished turn.
    pub fn save_cleaned(&self, call: CallId, turn: TurnId, text: &str) -> Result<()> {
        let sql = "UPDATE turns SET cleaned = ?4 WHERE call = ?1 AND source = ?2 AND number = ?3 AND is_finished";
        found(self.db.execute(sql, params![call.0, turn.source.0, turn.number, text])?)
    }

    /// The Cleaned Transcript, as far as it is there.
    pub fn cleaned(&self, call: CallId) -> Result<BTreeMap<TurnId, String>> {
        let mut query =
            self.db.prepare("SELECT source, number, cleaned FROM turns WHERE call = ?1 AND cleaned IS NOT NULL")?;
        let turns = query.query_map([call.0], |row| {
            Ok((TurnId { source: SourceId(row.get(0)?), number: row.get(1)? }, row.get(2)?))
        })?;
        Ok(turns.collect::<rusqlite::Result<_>>()?)
    }

    /// Names the person that this Speaker is.
    pub fn name_speaker(&self, call: CallId, speaker: SpeakerId, name: &str) -> Result<()> {
        let person = self.speakers(call)?.person(speaker);
        let sql = "INSERT OR REPLACE INTO names (call, source, number, name) VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![call.0, person.source.0, person.number, name])?;
        Ok(())
    }

    /// Says that two Speakers are the same person. The turns keep the Speakers they have.
    pub fn join_speakers(&self, call: CallId, speaker: SpeakerId, person: SpeakerId) -> Result<()> {
        let person = self.speakers(call)?.person(person);
        if person != speaker {
            let sql = "INSERT OR REPLACE INTO same_people (call, source, number, person_source, person_number)
                VALUES (?1, ?2, ?3, ?4, ?5)";
            let row = params![call.0, speaker.source.0, speaker.number, person.source.0, person.number];
            self.db.execute(sql, row)?;
        }
        Ok(())
    }

    /// Takes back what [`join_speakers`](Self::join_speakers) said about its first Speaker.
    pub fn split_speaker(&self, call: CallId, speaker: SpeakerId) -> Result<()> {
        let sql = "DELETE FROM same_people WHERE call = ?1 AND source = ?2 AND number = ?3";
        found(self.db.execute(sql, params![call.0, speaker.source.0, speaker.number])?)
    }

    pub fn speakers(&self, call: CallId) -> Result<Speakers> {
        let mut query = self.db.prepare("SELECT source, number, name FROM names WHERE call = ?1")?;
        let names = query.query_map([call.0], |row| Ok((speaker(row, 0)?, row.get(2)?)))?;
        let sql = "SELECT source, number, person_source, person_number FROM same_people WHERE call = ?1";
        let mut query = self.db.prepare(sql)?;
        let people = query.query_map([call.0], |row| Ok((speaker(row, 0)?, speaker(row, 2)?)))?;
        Ok(Speakers {
            names: names.collect::<rusqlite::Result<_>>()?,
            people: people.collect::<rusqlite::Result<_>>()?,
        })
    }

    pub fn notes(&self, call: CallId) -> Result<Vec<Note>> {
        let notes: String = self.db.query_row("SELECT notes FROM calls WHERE id = ?1", [call.0], |row| row.get(0))?;
        Ok(serde_json::from_str(&notes)?)
    }

    /// Replaces the whole page.
    pub fn save_notes(&self, call: CallId, notes: &[Note]) -> Result<()> {
        let notes = serde_json::to_string(notes)?;
        found(self.db.execute("UPDATE calls SET notes = ?2 WHERE id = ?1", params![call.0, notes])?)
    }

    /// Replaces the Artifact with the same name.
    pub fn save_artifact(&self, call: CallId, artifact: &Artifact) -> Result<()> {
        let sql = "INSERT OR REPLACE INTO artifacts (call, name, content) VALUES (?1, ?2, ?3)";
        self.db.execute(sql, params![call.0, artifact.name, artifact.content])?;
        Ok(())
    }

    pub fn artifacts(&self, call: CallId) -> Result<Vec<Artifact>> {
        let mut query = self.db.prepare("SELECT name, content FROM artifacts WHERE call = ?1 ORDER BY name")?;
        let artifacts = query.query_map([call.0], |row| Ok(Artifact { name: row.get(0)?, content: row.get(1)? }))?;
        Ok(artifacts.collect::<rusqlite::Result<_>>()?)
    }
}

impl Speakers {
    /// The one Speaker that stands for this person.
    pub fn person(&self, mut speaker: SpeakerId) -> SpeakerId {
        // This ends, because `join_speakers` never makes a circle.
        while let Some(person) = self.people.get(&speaker) {
            speaker = *person;
        }
        speaker
    }

    /// `None` when nobody named this person yet.
    pub fn name(&self, speaker: SpeakerId) -> Option<&str> {
        let person = self.person(speaker);
        let of_another = || self.names.iter().find(|(named, _)| self.person(**named) == person).map(|(_, name)| name);
        self.names.get(&person).or_else(of_another).map(String::as_str)
    }
}

/// From two columns, the Source and the number.
fn speaker(row: &Row, column: usize) -> rusqlite::Result<SpeakerId> {
    Ok(SpeakerId { source: SourceId(row.get(column)?), number: row.get(column + 1)? })
}

fn turn(row: &Row) -> rusqlite::Result<Turn> {
    let source = SourceId(row.get("source")?);
    Ok(Turn {
        id: TurnId { source, number: row.get("number")? },
        speaker: SpeakerId { source, number: row.get("speaker")? },
        start: row.get("start")?,
        end: row.get("stop")?,
        text: row.get("raw")?,
    })
}
