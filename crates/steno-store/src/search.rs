//! Search over dictations and Calls, by words.

use rusqlite::params;
use steno_core::transcript::{SourceId, TurnId};

use unicode_normalization::char::is_combining_mark;

use crate::{CallId, DictationId, Result, Store};

/// Where words were found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Dictation(DictationId),
    Turn(CallId, TurnId),
    /// The summary or the lines of the Notes.
    Notes(CallId),
}

impl Store {
    /// Dictations, finished turns and Notes with all these words, or words that start with them. For dictations and turns
    /// that is in the raw or the cleaned text. Capitals, accents and punctuation don't matter. The newest ones come first,
    /// and Notes count from when their Call began.
    pub fn search(&self, words: &str, most: usize) -> Result<Vec<Hit>> {
        // At the same places as the index does, because it finds words that are left together only side by side.
        let words = words.split(|char: char| !char.is_alphanumeric() && !is_combining_mark(char));
        let words = words.filter(|word| word.contains(char::is_alphanumeric));
        // Quotes keep SQLite from reading a word as one of its own search operators.
        let words: Vec<String> = words.map(|word| format!("\"{}\"*", searchable(word))).collect();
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
}

/// Puts spaces around each Chinese and Japanese character. Those languages don't write spaces between words, so without
/// this a whole sentence would count as one word.
pub(crate) fn searchable(text: &str) -> String {
    let mut spaced = String::with_capacity(text.len());
    for char in text.chars() {
        if matches!(char, '\u{3005}'..='\u{3007}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}')
        {
            spaced.extend([' ', char, ' ']);
        } else {
            spaced.push(char);
        }
    }
    spaced
}
