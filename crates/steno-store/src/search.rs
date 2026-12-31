//! Search over dictations and Calls, by words.

use std::{ops::Range, time::SystemTime};

use rusqlite::{OptionalExtension, params};
use steno_core::transcript::{SourceId, SpeakerId, TurnId};

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::{CallId, DictationId, Result, Store, from_millis};

/// Where words were found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Dictation(DictationId),
    Turn(CallId, TurnId),
    /// The summary or the lines of the Notes.
    Notes(CallId),
}

/// What was said or written there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// When. For Notes this is the moment that the line is about, or else the start of the Call.
    pub at: SystemTime,
    /// The dictation, the turn or the line of the Notes that has the words.
    pub text: String,
    /// Where they are in it.
    pub words: Vec<Range<usize>>,
    /// The turn that it is or comes from, and who said that.
    pub turn: Option<(TurnId, SpeakerId)>,
}

impl Store {
    /// Dictations, finished turns and Notes with all these words, or words that start with them. For dictations and turns
    /// that is in the raw or the cleaned text. Capitals, accents and punctuation don't matter. The newest ones come first,
    /// and Notes count from when their Call began.
    pub fn search(&self, words: &str, most: usize) -> Result<Vec<Hit>> {
        // At the same places as the index does, because it finds words that are left together only side by side.
        // Quotes keep SQLite from reading a word as one of its own search operators.
        let words: Vec<String> = split(words).map(|word| format!("\"{}\"*", searchable(word))).collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let mut query = self.db.prepare(
            "SELECT at, 0, dictations.id, NULL, NULL
                FROM dictation_words JOIN dictations ON dictations.id = dictation_words.rowid
                WHERE dictation_words MATCH ?1 AND NOT is_discarded
            UNION ALL
            SELECT started_at + start / 16 /* samples in a millisecond */, 1, call, source, number
                FROM turn_words JOIN turns ON turns.id = turn_words.rowid JOIN calls ON calls.id = call
                WHERE turn_words MATCH ?1
            UNION ALL
            SELECT started_at, 2, id, NULL, NULL
                FROM note_words JOIN calls ON calls.id = note_words.rowid
                WHERE note_words MATCH ?1
            ORDER BY 1 DESC LIMIT ?2",
        )?;
        let hits = query.query_map(params![words.join(" "), most], |row| {
            Ok(match row.get(1)? {
                0 => Hit::Dictation(DictationId(row.get(2)?)),
                1 => {
                    let turn = TurnId { source: SourceId(row.get(3)?), number: row.get(4)? };
                    Hit::Turn(CallId(row.get(2)?), turn)
                }
                _ => Hit::Notes(CallId(row.get(2)?)),
            })
        })?;
        Ok(hits.collect::<rusqlite::Result<_>>()?)
    }

    /// What a [`search`](Self::search) for these words found there.
    pub fn found(&self, hit: Hit, words: &str) -> Result<Found> {
        match hit {
            Hit::Dictation(id) => {
                let dictation = self.dictation(id)?;
                let (text, words) = best([dictation.cleaned, dictation.raw], words);
                Ok(Found { at: dictation.at, text, words, turn: None })
            }
            Hit::Turn(call, id) => {
                let sql = "SELECT started_at + start / 16, speaker, cleaned, raw
                    FROM turns JOIN calls ON calls.id = call WHERE call = ?1 AND source = ?2 AND number = ?3";
                let row = params![call.0, id.source.0, id.number];
                let (at, speaker, cleaned, raw) = self.db.query_row(sql, row, |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get::<_, Option<String>>(2)?, row.get(3)?))
                })?;
                let (text, words) = best(cleaned.into_iter().chain([raw]), words);
                let speaker = SpeakerId { source: id.source, number: speaker };
                Ok(Found { at: from_millis(at), text, words, turn: Some((id, speaker)) })
            }
            Hit::Notes(call) => {
                let notes = self.notes_text(call)?.unwrap_or_default();
                let lines = [notes.decisions, notes.todos, notes.questions].into_iter().flatten();
                let lines: Vec<_> = lines.map(|line| (line.text, line.at)).chain([(notes.summary, None)]).collect();
                let (text, words) = best(lines.iter().map(|line| line.0.clone()), words);
                let start = lines.into_iter().find(|line| line.0 == text).and_then(|line| line.1);
                let sql = "SELECT source, number, speaker FROM turns WHERE call = ?1 AND start = ?2";
                let turn = self.db.query_row(sql, params![call.0, start], |row| {
                    let source = SourceId(row.get(0)?);
                    let turn = TurnId { source, number: row.get(1)? };
                    Ok((turn, SpeakerId { source, number: row.get(2)? }))
                });
                let sql = "SELECT started_at + ?2 / 16 FROM calls WHERE id = ?1";
                let at = self.db.query_row(sql, params![call.0, start.unwrap_or(0)], |row| row.get(0))?;
                Ok(Found { at: from_millis(at), text, words, turn: turn.optional()? })
            }
        }
    }
}

/// The words that somebody searches for, at the same places as the index splits them: it finds words that are left together only
/// side by side.
fn split(words: &str) -> impl Iterator<Item = &str> {
    let words = words.split(|char: char| !char.is_alphanumeric() && !is_combining_mark(char));
    words.filter(|word| word.contains(char::is_alphanumeric))
}

/// The first of these texts with the most of the words, and where they are.
fn best(texts: impl IntoIterator<Item = String>, words: &str) -> (String, Vec<Range<usize>>) {
    let mut best = (0, String::new(), Vec::new());
    for text in texts {
        let each: Vec<_> = split(words).map(|word| find(&text, word)).collect();
        let count = each.iter().filter(|places| !places.is_empty()).count();
        if count > best.0 || best.1.is_empty() {
            let mut places: Vec<_> = each.into_iter().flatten().collect();
            places.sort_by_key(|place| (place.start, place.end));
            // Two of the words can begin the same one.
            places.dedup_by(|next, last| {
                let is_in = next.start < last.end;
                last.end = if is_in { last.end.max(next.end) } else { last.end };
                is_in
            });
            best = (count, text, places);
        }
    }
    (best.1, best.2)
}

/// Where all these words are in a text, or `None` when one is missing. For what isn't in the store, such as the name of an app.
pub fn find_words(text: &str, words: &str) -> Option<Vec<Range<usize>>> {
    let count = split(words).count();
    let is_whole = count > 0 && split(words).all(|word| !find(text, word).is_empty());
    is_whole.then(|| best([text.to_owned()], words).1)
}

/// Every place of a word, or of a phrase in a language without spaces. The index knows the same ones.
fn find(text: &str, word: &str) -> Vec<Range<usize>> {
    let all = |text: &str| -> Vec<(Range<usize>, String)> {
        let mut all: Vec<Range<usize>> = Vec::new();
        let mut is_alone = true;
        for (at, char) in text.char_indices() {
            let place = at..at + char.len_utf8();
            if !char.is_alphanumeric() && !is_combining_mark(char) {
                is_alone = true;
                continue;
            }
            match all.last_mut().filter(|last| last.end == at && !is_alone && !stands_alone(char)) {
                Some(last) => last.end = place.end,
                None => all.push(place),
            }
            is_alone = stands_alone(char);
        }
        all.into_iter().map(|place| (place.clone(), plain(&text[place]))).collect()
    };
    let (there, wanted) = (all(text), all(word));
    let Some(last) = wanted.len().checked_sub(1) else { return Vec::new() };
    let is_it = |at: usize, (_, there): &(Range<usize>, String)| {
        if at == last { there.starts_with(&wanted[at].1) } else { *there == wanted[at].1 }
    };
    let phrases = there.windows(wanted.len());
    let phrases = phrases.filter(|phrase| phrase.iter().enumerate().all(|(at, word)| is_it(at, word)));
    phrases.map(|phrase| phrase[0].0.start..phrase[last].0.end).collect()
}

/// Without capitals and accents.
fn plain(word: &str) -> String {
    word.nfd().filter(|char| !is_combining_mark(*char)).flat_map(char::to_lowercase).collect()
}

/// Puts spaces around each Chinese and Japanese character. Those languages don't write spaces between words, so without
/// this a whole sentence would count as one word.
pub(crate) fn searchable(text: &str) -> String {
    let mut spaced = String::with_capacity(text.len());
    for char in text.chars() {
        if stands_alone(char) {
            spaced.extend([' ', char, ' ']);
        } else {
            spaced.push(char);
        }
    }
    spaced
}

fn stands_alone(char: char) -> bool {
    matches!(char, '\u{3005}'..='\u{3007}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}')
}
