//! A whiteboard as a file in a folder of the owner's, where they can change it with another program.

use std::{fs, io, path::Path, thread, time::Duration};

use rusqlite::{OptionalExtension, params};

use crate::{CallId, Result, Store, folder::Naming};

/// A program that opened the file before Steno wrote it can still write into the old one for a moment.
const LAST_WORDS: Duration = Duration::from_millis(if cfg!(debug_assertions) { 20 } else { 100 });

/// What became of a whiteboard and its file.
#[derive(Debug, PartialEq)]
pub enum Exchange {
    /// Both are the same.
    Same,
    /// Somebody changed the file. Nothing is written until [`Store::took_board`] says that this is on the board.
    Changed { before: String, now: String },
    /// The file isn't a whiteboard now, such as when somebody is just writing it. It stays as it is.
    Unreadable,
    /// The folder isn't wanted any more.
    Unwanted,
}

struct Row {
    file: String,
    known: String,
    next: Option<String>,
}

impl Store {
    /// The whiteboards of a Call that have a file.
    pub fn board_files(&self, call: CallId) -> Result<Vec<String>> {
        let mut query = self.db.prepare("SELECT name FROM board_files WHERE call = ?1 ORDER BY name")?;
        let names = query.query_map([call.0], |row| row.get(0))?;
        Ok(names.collect::<rusqlite::Result<_>>()?)
    }

    /// Looks whether somebody changed the file of this whiteboard, and writes `content` when nobody did. Without `content`
    /// it only looks. `is_wanted` is asked again before anything is written, as in
    /// [`write_markdown`](Self::write_markdown).
    pub fn exchange_board(
        &self,
        call: CallId,
        name: &str,
        content: Option<&str>,
        folder: &Path,
        is_board: impl Fn(&str) -> bool,
        is_wanted: impl Fn() -> bool,
    ) -> Result<Exchange> {
        let query = "SELECT file, known, next FROM board_files WHERE call = ?1 AND name = ?2";
        let row = |row: &rusqlite::Row| Ok(Row { file: row.get(0)?, known: row.get(1)?, next: row.get(2)? });
        let row = self.db.query_row(query, params![call.0, name], row).optional()?;
        let Some(Row { file, known, next }) = row else {
            let Some(content) = content else { return Ok(Exchange::Same) };
            return self.new_board_file(call, name, content, folder, is_wanted);
        };
        let path = folder.join(&file);
        let there = match fs::read(&path) {
            Ok(there) => Some(String::from_utf8_lossy(&there).into_owned()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        // Steno died right after it wrote the file.
        let known = next.filter(|next| Some(next) == there.as_ref()).unwrap_or(known);
        if let Some(now) = there.clone().filter(|there| *there != known) {
            return Ok(if is_board(&now) { Exchange::Changed { before: known, now } } else { Exchange::Unreadable });
        }
        let Some(content) = content.filter(|content| there.as_deref() != Some(*content)) else {
            return Ok(Exchange::Same);
        };
        if !is_wanted() {
            return Ok(Exchange::Unwanted);
        }
        let sql = "UPDATE board_files SET known = ?3, next = ?4 WHERE call = ?1 AND name = ?2";
        self.db.execute(sql, params![call.0, name, known, content])?;
        if !self.replace_file(&path, there.as_deref(), content, is_wanted)? {
            // Somebody was faster by a hair. The next look finds what they did, or that nobody wants it.
            return Ok(Exchange::Unreadable);
        }
        self.took_board(call, name, content)?;
        Ok(Exchange::Same)
    }

    /// What is in the file is on the board now.
    pub fn took_board(&self, call: CallId, name: &str, content: &str) -> Result<()> {
        let sql = "UPDATE board_files SET known = ?3, next = NULL WHERE call = ?1 AND name = ?2";
        self.db.execute(sql, params![call.0, name, content])?;
        Ok(())
    }

    fn new_board_file(
        &self,
        call: CallId,
        name: &str,
        content: &str,
        folder: &Path,
        is_wanted: impl Fn() -> bool,
    ) -> Result<Exchange> {
        let moment = self.file_name(call)?.chars().take("2026-01-01 00.00".len()).collect::<String>();
        let first = format!("{moment} {}", name.trim_end_matches(".canvas"));
        for number in 1.. {
            let file = if number == 1 { format!("{first}.canvas") } else { format!("{first} {number}.canvas") };
            let path = folder.join(&file);
            if path.try_exists()? {
                continue;
            }
            if !is_wanted() {
                return Ok(Exchange::Unwanted);
            }
            // Before the file is there, so that it isn't somebody else's after a crash.
            let sql = "INSERT INTO board_files (call, name, file, known, next) VALUES (?1, ?2, ?3, ?4, ?4)";
            self.db.execute(sql, params![call.0, name, file, content])?;
            match self.replace_file(&path, None, content, &is_wanted) {
                Ok(true) => return Ok(Exchange::Same),
                result => {
                    let sql = "DELETE FROM board_files WHERE call = ?1 AND name = ?2";
                    self.db.execute(sql, params![call.0, name])?;
                    result?;
                }
            }
        }
        unreachable!("there is always a next number")
    }

    /// Writes a file in place of one that holds `expected`, or a new one. Gives `false`, and changes nothing, when it holds
    /// something else by then or isn't wanted any more.
    fn replace_file(
        &self,
        path: &Path,
        expected: Option<&str>,
        content: &str,
        is_wanted: impl Fn() -> bool,
    ) -> Result<bool> {
        let write = |file: &mut fs::File| Ok(io::Write::write_all(file, content.as_bytes())?);
        let Some(expected) = expected else {
            return Ok(matches!(self.write_file(path, false, is_wanted, write)?, Naming::Done));
        };
        self.swap_file(path, write, |other| {
            // Both files are there now, and nobody can take away what this one gets.
            thread::sleep(LAST_WORDS);
            is_wanted() && fs::read(other).is_ok_and(|there| there == expected.as_bytes())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::folder::tests::Keys;

    /// Between the last look and the write there is always a moment.
    #[test]
    fn what_somebody_writes_right_after_the_last_look_comes_back() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("store"), &Keys::default()).unwrap();
        let path = folder.path().join("a.canvas");
        for theirs in ["{mine}", "{other}"] {
            fs::write(&path, "{known}").unwrap();
            let is_first = Cell::new(true);
            let look = |path_now: &Path| {
                let is_known = fs::read_to_string(path_now).unwrap() == "{known}";
                if is_first.replace(false) && theirs == "{mine}" {
                    fs::write(&path, theirs).unwrap();
                }
                is_known
            };
            let write = |file: &mut fs::File| Ok(io::Write::write_all(file, b"{new}")?);
            let is_done = store.swap_file(&path, write, look).unwrap();
            let there = fs::read_to_string(&path).unwrap();
            assert_eq!((is_done, there.as_str()), if theirs == "{mine}" { (false, theirs) } else { (true, "{new}") });
            assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2, "nothing stays beside it");
        }
    }
}
