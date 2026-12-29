//! A Call as a Markdown file, in a folder of the owner's.

use std::{
    fmt::Write as _,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use jiff::{Timestamp, tz::Offset};
use rusqlite::params;
use sha2::{Digest, Sha256};
use steno_core::{SAMPLE_RATE, transcript};

use crate::{CallId, Error, Result, Store, key::hex};

/// In characters. File systems allow 255 bytes, and one character can take four.
const LONGEST_TITLE: usize = 50;

impl Store {
    /// Writes a Call to its file in this folder, and gives the path. The file only changes when the Call did.
    ///
    /// The first lines hold a fingerprint of the rest. A file whose fingerprint doesn't fit is somebody else's, or the
    /// owner changed it, so it stays as it is and the Call goes to a new file beside it.
    pub fn write_markdown(&self, call: CallId, folder: &Path) -> Result<PathBuf> {
        let (text, new_name) = self.markdown(call)?;
        let query = "SELECT markdown_file FROM calls WHERE id = ?1";
        let last_name: Option<String> = self.db.query_row(query, [call.0], |row| row.get(0))?;
        let new_names = (1..).map(|number| match number {
            1 => format!("{new_name}.md"),
            _ => format!("{new_name} {number}.md"),
        });
        for name in last_name.into_iter().chain(new_names) {
            let path = folder.join(&name);
            let is_new = match fs::read(&path) {
                Ok(there) if there == text.as_bytes() => return Ok(path),
                Ok(there) if !is_ours(&there, call) => continue,
                Ok(_) => false,
                Err(error) if error.kind() == io::ErrorKind::NotFound => true,
                Err(error) => return Err(error.into()),
            };
            let mut file = tempfile::NamedTempFile::new_in(folder)?;
            file.write_all(text.as_bytes())?;
            file.as_file().sync_all()?;
            let result = if is_new { file.persist_noclobber(&path) } else { file.persist(&path) };
            match result {
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => continue,
                result => result.map_err(|error| error.error)?,
            };
            self.db.execute("UPDATE calls SET markdown_file = ?2 WHERE id = ?1", params![call.0, name])?;
            return Ok(path);
        }
        unreachable!("there is always a next number")
    }

    /// The content of the file, and a name for it without ".md".
    fn markdown(&self, id: CallId) -> Result<(String, String)> {
        let call = self.call(id)?;
        let query = "SELECT utc_offset FROM calls WHERE id = ?1";
        let offset = Offset::from_seconds(self.db.query_row(query, [id.0], |row| row.get(0))?);
        let (Ok(started_at), Ok(offset)) = (Timestamp::try_from(call.started_at), offset) else {
            return Err(Error::Damaged);
        };
        let started_at = offset.to_datetime(started_at);
        let title = if call.title.trim().is_empty() { "Call" } else { call.title.trim() };

        let mut text = format!("---\n\n# {}\n\n{}\n", one_line(title), started_at.strftime("%Y-%m-%d %H:%M"));
        let transcripts =
            call.sources.iter().map(|source| self.transcript(id, source.id)).collect::<Result<Vec<_>>>()?;
        let turns = transcript::in_order(&transcripts);

        let notes = self.notes(id)?;
        if !notes.is_empty() {
            text += "\n## Notes\n\n";
        }
        for note in notes {
            let said = turns.iter().find(|turn| Some(turn.id) == note.turn);
            let said = said.map_or(String::new(), |turn| format!(" ({})", clock(turn.start)));
            let _ = writeln!(text, "{}{said}", note.text);
        }

        if !turns.is_empty() {
            text += "\n## Transcript\n";
        }
        let (speakers, cleaned) = (self.speakers(id)?, self.cleaned(id)?);
        for turn in turns {
            let name = speakers.name(turn.speaker).map(str::to_owned).unwrap_or_else(|| {
                let person = speakers.person(turn.speaker);
                let source = call.sources.iter().find(|source| source.id == person.source);
                format!("Speaker {} ({})", person.number + 1, source.map_or("", |source| source.name.as_str()))
            });
            let words = cleaned.get(&turn.id).unwrap_or(&turn.text);
            let _ = write!(text, "\n**{}** ({}): {}\n", one_line(&name), clock(turn.start), one_line(words));
        }

        let name = format!("{} {}", started_at.strftime("%Y-%m-%d %H.%M"), file_name(title));
        Ok((format!("---\nsteno: {}\n{text}", fingerprint(&text, id)), name))
    }
}

/// Whether Steno wrote this for the same Call, and nobody changed it since.
fn is_ours(file: &[u8], call: CallId) -> bool {
    let parts = || str::from_utf8(file).ok()?.strip_prefix("---\nsteno: ")?.split_once('\n');
    parts().is_some_and(|(mark, rest)| mark == fingerprint(rest, call))
}

fn fingerprint(text: &str, call: CallId) -> String {
    hex(&Sha256::new().chain_update(call.0.to_le_bytes()).chain_update(text).finalize())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Leaves out what Windows doesn't allow in a file name, and what Obsidian doesn't allow in a link.
fn file_name(title: &str) -> String {
    let title = title.replace(|char: char| char.is_control() || r#"/\:*?"<>|#^[]"#.contains(char), " ");
    let title: String = one_line(&title).chars().take(LONGEST_TITLE).collect();
    title.trim_matches([' ', '.']).to_owned()
}

fn clock(moment: u64) -> String {
    let seconds = moment / u64::from(SAMPLE_RATE);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}
