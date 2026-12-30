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

use crate::{
    CallId, Error, Gap, Result, Store,
    folder::Naming,
    key::{Id, hex},
};

/// In characters. File systems allow 255 bytes, and one character can take four.
const LONGEST_TITLE: usize = 50;

impl Store {
    /// Writes a Call to its file in this folder, and gives the path. The file only changes when the Call did.
    ///
    /// The first lines hold a fingerprint of the rest. A file whose fingerprint doesn't fit is somebody else's, or the
    /// owner changed it, so it stays as it is and the Call goes to a new file beside it.
    ///
    /// A folder on a server can take hours to answer, so `is_wanted` is asked again before anything is written, and right
    /// before the file gets its name. `None` when it isn't.
    pub fn write_markdown(&self, call: CallId, folder: &Path, is_wanted: impl Fn() -> bool) -> Result<Option<PathBuf>> {
        let query = "SELECT mark, markdown_file FROM calls WHERE id = ?1";
        let (mark, last_name): (Id, Option<String>) =
            self.db.query_row(query, [call.0], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let (text, new_name) = self.markdown(call)?;
        let text = format!("---\nsteno: {}\n{text}", fingerprint(&text, &mark));
        let new_names = (1..).map(|number| match number {
            1 => format!("{new_name}.md"),
            _ => format!("{new_name} {number}.md"),
        });
        for name in last_name.into_iter().chain(new_names) {
            let path = folder.join(&name);
            let is_new = match fs::read(&path) {
                Ok(there) if there == text.as_bytes() => return Ok(Some(path)),
                Ok(there) if !is_ours(&there, &mark) => continue,
                Ok(_) => false,
                Err(error) if error.kind() == io::ErrorKind::NotFound => true,
                Err(error) => return Err(error.into()),
            };
            if !is_wanted() {
                return Ok(None);
            }
            match self.write_file(&path, !is_new, &is_wanted, |file| Ok(file.write_all(text.as_bytes())?))? {
                Naming::Done => {}
                Naming::Taken => continue,
                Naming::Unwanted => return Ok(None),
            }
            self.db.execute("UPDATE calls SET markdown_file = ?2 WHERE id = ?1", params![call.0, name])?;
            return Ok(Some(path));
        }
        unreachable!("there is always a next number")
    }

    /// A name for the file of a Call without ".md". It begins with the day and the time.
    pub(crate) fn file_name(&self, call: CallId) -> Result<String> {
        Ok(self.markdown(call)?.1)
    }

    /// The content of the file without its first two lines, and a name for it without ".md".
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
        let notes = self.notes_text(id)?.unwrap_or_default();
        if !notes.summary.trim().is_empty() {
            let _ = write!(text, "\n{}\n", one_line(&notes.summary));
        }
        for (heading, lines) in
            [("Decisions", notes.decisions), ("To-dos", notes.todos), ("Open questions", notes.questions)]
        {
            if !lines.is_empty() {
                let _ = write!(text, "\n## {heading}\n\n");
            }
            for line in lines {
                let said = line.at.map_or(String::new(), |at| format!(" ({})", clock(at)));
                let _ = writeln!(text, "- {}{said}", one_line(&line.text));
            }
        }

        let transcripts =
            call.sources.iter().map(|source| self.transcript(id, source.id)).collect::<Result<Vec<_>>>()?;
        let turns = transcript::in_order(&transcripts);
        let gaps = self.gaps(id)?;
        if !turns.is_empty() || !gaps.is_empty() {
            text += "\n## Transcript\n";
        }
        let (speakers, cleaned) = (self.speakers(id)?, self.cleaned(id)?);
        let source_name = |id| call.sources.iter().find(|source| source.id == id).map_or("", |source| &source.name);
        let mut lines: Vec<_> = turns
            .iter()
            .map(|turn| {
                let name = speakers.shown(turn.speaker, &call.sources);
                let words = cleaned.get(&turn.id).unwrap_or(&turn.text);
                (turn.start, format!("**{}** ({}): {}", one_line(&name), clock(turn.start), one_line(words)))
            })
            .collect();
        lines.extend(gaps.into_iter().map(|Gap { source, gap }| {
            let what = source.map_or("Nothing was recorded".into(), |id| format!("No sound from {}", source_name(id)));
            (gap.start, format!("*{} between {} and {}.*", one_line(&what), clock(gap.start), clock(gap.end)))
        }));
        lines.sort_by_key(|(start, _)| *start);
        for (_, line) in lines {
            let _ = write!(text, "\n{line}\n");
        }

        let name = format!("{} {}", started_at.strftime("%Y-%m-%d %H.%M"), file_name(title));
        Ok((text, name))
    }
}

/// Whether Steno wrote this for the same Call, and nobody changed it since.
fn is_ours(file: &[u8], mark: &Id) -> bool {
    let parts = || str::from_utf8(file).ok()?.strip_prefix("---\nsteno: ")?.split_once('\n');
    parts().is_some_and(|(there, rest)| there == fingerprint(rest, mark))
}

fn fingerprint(text: &str, mark: &Id) -> String {
    hex(&Sha256::new().chain_update(mark).chain_update(text).finalize())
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
