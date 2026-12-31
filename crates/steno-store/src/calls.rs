//! Calls, with their Sources, Speakers and turns.

use std::{
    collections::BTreeMap,
    ops::Range,
    path::{Path, PathBuf},
    time::SystemTime,
};

use jiff::{Timestamp, tz::TimeZone};
use rusqlite::{Row, params};
use steno_core::{
    call::{MutedBy, Recorded},
    transcript::{Checkpoint, SourceId, SpeakerId, Transcript, Turn, TurnChange, TurnId, Update},
};

use crate::{Audio, Error, Result, Store, found, from_millis, key::random, to_millis};

/// Never used for another Call, also after an export or when this one is deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CallId(pub i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub id: CallId,
    pub title: String,
    pub started_at: SystemTime,
    pub state: CallState,
    /// Whose mute was on last.
    pub muted_by: Option<MutedBy>,
    /// Some of its sound couldn't become text. The next start tries that again.
    pub misses_words: bool,
    /// Its Notes aren't done, also when everything else is.
    pub wants_notes: bool,
    /// The folder that its drafts may read.
    pub project: Option<PathBuf>,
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
    /// See [`NewSource`].
    pub key: String,
    pub name: String,
    /// See [`Recorded`] for both.
    pub is_owner: bool,
    pub is_steady: bool,
    /// For [`Turns::resume`](steno_core::turns::Turns::resume), and where to hear the recording again from.
    pub resume_from: Checkpoint,
}

/// A Source to add to a Call, at the start or while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewSource<'a> {
    /// What the app knows it by, such as a user on Discord. A Call has one Source with each key.
    pub key: &'a str,
    pub name: &'a str,
    /// See [`Recorded`] for both.
    pub is_owner: bool,
    pub is_steady: bool,
}

/// Where nothing was recorded, and not because of a mute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    /// `None` when the whole Call has it, because Steno wasn't there.
    pub source: Option<SourceId>,
    pub gap: Range<u64>,
}

/// What the owner said about the Speakers of a Call. It stays beside the turns, which keep their own Speakers for ever.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Speakers {
    names: BTreeMap<SpeakerId, String>,
    people: BTreeMap<SpeakerId, SpeakerId>,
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

    /// Gives the Source that is there already when the Call has one with this key, so somebody who comes back goes on as the
    /// same one.
    pub fn add_source(&self, call: CallId, source: NewSource) -> Result<SourceId> {
        let sql = "INSERT INTO sources (call, number, key, name, is_owner, is_steady)
            VALUES (?1, (SELECT coalesce(max(number) + 1, 0) FROM sources WHERE call = ?1), ?2, ?3, ?4, ?5)
            ON CONFLICT (call, key) DO UPDATE SET key = key RETURNING number";
        let NewSource { key, name, is_owner, is_steady } = source;
        let row = params![call.0, key, name, is_owner, is_steady];
        Ok(SourceId(self.db.query_row(sql, row, |row| row.get(0))?))
    }

    /// Keeps whose mute is on, so that a crash doesn't end it.
    pub fn set_muted_by(&self, call: CallId, muted_by: Option<MutedBy>) -> Result<()> {
        let number = muted_by.and_then(|by| match by {
            MutedBy::App => Some(1),
            MutedBy::Steno => Some(2),
            // A crash ends that as well.
            MutedBy::Dictation => None,
        });
        found(self.db.execute("UPDATE calls SET muted_by = ?2 WHERE id = ?1", params![call.0, number])?)
    }

    pub fn add_gap(&self, call: CallId, Gap { source, gap }: &Gap) -> Result<()> {
        let sql = "INSERT INTO gaps (call, source, start, stop) VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![call.0, source.map(|source| source.0), gap.start, gap.end])?;
        Ok(())
    }

    /// In the order in which they begin.
    pub fn gaps(&self, call: CallId) -> Result<Vec<Gap>> {
        let mut query = self.db.prepare("SELECT source, start, stop FROM gaps WHERE call = ?1 ORDER BY start, id")?;
        let gaps = query.query_map([call.0], |row| {
            Ok(Gap { source: row.get::<_, Option<_>>(0)?.map(SourceId), gap: row.get(1)?..row.get(2)? })
        })?;
        Ok(gaps.collect::<rusqlite::Result<_>>()?)
    }

    /// The Sources of a Call that goes on, with the sound that isn't in the transcript yet, for
    /// [`Plan`](steno_core::call::Plan). A damaged piece of sound is left out, and is one of the gaps.
    pub fn recorded(&self, call: CallId) -> Result<(Vec<Recorded>, Vec<Gap>)> {
        let mut damaged = Vec::new();
        let recorded = |source: Source| {
            let heard_until = source.resume_from.moment;
            let mut sound: Vec<Range<u64>> = Vec::new();
            if let Some(mut listener) = self.listen(Audio::Call(call, source.id))? {
                for piece in listener.sound_from(heard_until) {
                    let piece = match piece {
                        Ok(piece) => piece,
                        Err(gap) => {
                            damaged.push(Gap { source: Some(source.id), gap });
                            continue;
                        }
                    };
                    match sound.last_mut().filter(|last| last.end == piece.start) {
                        Some(last) => last.end = piece.end(),
                        None => sound.push(piece.start..piece.end()),
                    }
                }
                // The end counts too, also when nothing is left to hear.
                sound.push(listener.end()..listener.end());
            }
            let Source { id, is_owner, is_steady, .. } = source;
            Ok(Recorded { source: id, is_owner, is_steady, sound, heard_until })
        };
        let recorded = self.call(call)?.sources.into_iter().map(recorded).collect::<Result<_>>()?;
        Ok((recorded, damaged))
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

    /// Call this as soon as the owner ends a Call, before its last sound is on the disk. So a crash doesn't start to record
    /// again.
    pub fn stop_call(&self, call: CallId, at: SystemTime) -> Result<()> {
        self.lock_recording()?;
        found(self.db.execute("UPDATE calls SET stopped_at = ?2 WHERE id = ?1", params![call.0, to_millis(at)])?)
    }

    /// Call this once everything in the recordings of a stopped Call is in its transcript, and
    /// [`Turns::finish`](steno_core::turns::Turns::finish) was saved.
    pub fn complete_call(&self, call: CallId) -> Result<()> {
        self.lock_recording()?;
        let sql = "UPDATE calls SET is_complete = 1, misses_words = 0 WHERE id = ?1 AND stopped_at IS NOT NULL";
        found(self.db.execute(sql, [call.0])?)
    }

    /// Keeps that some of its sound couldn't become text. It isn't complete then, and
    /// [`resume_calls`](Self::resume_calls) gives it again.
    pub fn set_misses_words(&self, call: CallId) -> Result<()> {
        found(self.db.execute("UPDATE calls SET misses_words = 1 WHERE id = ?1", [call.0])?)
    }

    pub fn rename_call(&self, call: CallId, title: &str) -> Result<()> {
        found(self.db.execute("UPDATE calls SET title = ?2 WHERE id = ?1", params![call.0, title])?)
    }

    /// Keeps which folder its drafts may read. A path that is no text can't be kept.
    pub fn set_project(&self, call: CallId, project: Option<&Path>) -> Result<()> {
        let project = project.and_then(Path::to_str);
        found(self.db.execute("UPDATE calls SET project = ?2 WHERE id = ?1", params![call.0, project])?)
    }

    /// Keeps that the Notes are done.
    pub fn set_has_notes(&self, call: CallId) -> Result<()> {
        found(self.db.execute("UPDATE calls SET wants_notes = 0 WHERE id = ?1", [call.0])?)
    }

    /// The complete Calls whose Notes still have to be made, the newest first.
    pub fn calls_without_notes(&self) -> Result<Vec<CallId>> {
        Ok(self.calls_where("is_complete AND wants_notes")?.into_iter().map(|call| call.id).collect())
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
            "SELECT id, title, started_at, stopped_at, is_complete, muted_by, misses_words, wants_notes, project
                FROM calls
                WHERE {condition} ORDER BY started_at DESC, id DESC"
        ))?;
        let mut sources = self.db.prepare("SELECT * FROM sources WHERE call = ?1 ORDER BY number")?;
        let calls = calls.query_map([], |row| {
            let id = CallId(row.get(0)?);
            let sources = sources.query_map([id.0], |row| {
                Ok(Source {
                    id: SourceId(row.get("number")?),
                    key: row.get("key")?,
                    name: row.get("name")?,
                    is_owner: row.get("is_owner")?,
                    is_steady: row.get("is_steady")?,
                    resume_from: Checkpoint { moment: row.get("resume_from")?, words: row.get("resume_words")? },
                })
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
                muted_by: match row.get(5)? {
                    None => None,
                    Some(1) => Some(MutedBy::App),
                    // When in doubt, it is the mute that only the owner ends.
                    Some::<i64>(_) => Some(MutedBy::Steno),
                },
                misses_words: row.get(6)?,
                wants_notes: row.get(7)?,
                project: row.get::<_, Option<String>>(8)?.map(PathBuf::from),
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

    /// The finished turns without cleaned text.
    pub fn uncleaned(&self, call: CallId) -> Result<Vec<Turn>> {
        let sql =
            "SELECT * FROM turns WHERE call = ?1 AND is_finished AND cleaned IS NULL ORDER BY start, source, number";
        let mut query = self.db.prepare(sql)?;
        Ok(query.query_map([call.0], turn)?.collect::<rusqlite::Result<_>>()?)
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
}

impl Source {
    /// Whether everything in it is one person: the owner beside an app, or somebody with sound of their own.
    pub fn is_alone(&self, sources: &[Source]) -> bool {
        !self.is_steady || self.is_owner && sources.len() > 1
    }
}

impl Speakers {
    /// What somebody is called, in the window, the Notes and the files: the name that the owner gave, or else "You" or
    /// something like "Speaker 2". A number belongs to one person for ever, also when others turn out to be the same one.
    pub fn shown(&self, speaker: SpeakerId, sources: &[Source]) -> String {
        if speaker.is_open() {
            return "Someone".into();
        }
        if let Some(name) = self.name(speaker) {
            return name.into();
        }
        let person = self.person(speaker);
        let source = sources.iter().find(|source| source.id == person.source);
        match source.filter(|source| source.is_alone(sources)) {
            Some(source) if source.is_owner => return "You".into(),
            Some(source) => return source.name.clone(),
            None => {}
        }
        let is_only = sources.iter().filter(|source| !source.is_alone(sources)).count() < 2;
        let place = source.filter(|_| !is_only).map_or(String::new(), |source| format!(" ({})", source.name));
        format!("Speaker {}{place}", person.number + 1)
    }

    /// The same as [`Store::name_speaker`], without a store. An empty name takes the last one away.
    pub fn with_name(mut self, speaker: SpeakerId, name: &str) -> Self {
        self.names.insert(self.person(speaker), name.to_owned());
        self
    }

    /// The same as [`Store::join_speakers`], or without a person as [`Store::split_speaker`], without a store.
    pub fn with_person(mut self, speaker: SpeakerId, person: Option<SpeakerId>) -> Self {
        match person.map(|person| self.person(person)) {
            Some(person) if person == speaker => {}
            Some(person) => drop(self.people.insert(speaker, person)),
            None => drop(self.people.remove(&speaker)),
        }
        self
    }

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
        self.names.get(&person).or_else(of_another).map(String::as_str).filter(|name| !name.is_empty())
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
