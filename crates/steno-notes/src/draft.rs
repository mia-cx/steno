//! A Markdown document that the owner asked for, made from a Call.

use std::{cmp::Reverse, collections::HashSet};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    Call, Error, Notes, Request, Result,
    call::{NUMBER, Reader},
    notes::{array, object},
    words::words,
};

const WRITE: &str = "\
You write a document in Markdown, from the notes of a conversation and its transcript. Use only what is in them. Where the speakers changed their mind, use where they ended up. Where something important is missing, leave it open and say so. Return only the document, without the numbers of the transcript lines.";

const REVISE: &str = "\
You check a document that was made from a conversation. You get its lines, the notes and a part of the transcript. Return only changes that it really needs: something important is missing, or something is wrong because of what was said in the end. If the document is right already, return an empty list.
- replace: text takes the place of that line. An empty text removes it.
- add: text comes after that line.
The text is Markdown, exactly as it has to stand in the document, in its style. Never write a remark about a change, plans that were dropped, or something that the document says already.";

/// The document takes at most one part in this many of the text in a request, and so do the Notes.
const SHARE: usize = 3;

/// An Artifact in Markdown. The owner can edit it at any moment. No model changes the lines that they wrote, or brings back
/// what they deleted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    /// The owner's words: "a mail to Sam".
    asked: String,
    lines: Vec<Line>,
    /// What the owner threw away.
    removed: Vec<String>,
    /// Whether a model has written it at some moment.
    is_written: bool,
    /// Whether the owner threw everything away. A model can also leave nothing, and then it writes anew.
    is_emptied: bool,
    reader: Reader,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Line {
    text: String,
    is_from_owner: bool,
}

/// What models answer.
#[derive(Deserialize)]
struct Changes {
    changes: Vec<Change>,
}

#[derive(Deserialize)]
struct Change {
    how: How,
    line: usize,
    text: String,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum How {
    Replace,
    Add,
}

impl Draft {
    pub fn new(asked: &str) -> Self {
        Self {
            asked: asked.into(),
            lines: Vec::new(),
            removed: Vec::new(),
            is_written: false,
            is_emptied: false,
            reader: Reader::default(),
        }
    }

    /// The document as the model gave it. Empty until the first answer.
    pub fn text(&self) -> String {
        self.lines.iter().map(|line| format!("{}\n", line.text)).collect()
    }

    /// Takes over the document as the owner changed it.
    pub fn edit(&mut self, text: &str) {
        self.edit_shown(text, str::to_owned);
    }

    /// The same when private details are hidden from the model. `shown` gives what the owner sees of a line. Lines that they
    /// left alone stay as the model gave them, so the real details don't get into the next request.
    pub fn edit_shown(&mut self, text: &str, shown: impl Fn(&str) -> String) {
        let raw = std::mem::take(&mut self.lines);
        let old: Vec<_> = raw.iter().map(|line| Line { text: shown(&line.text), ..*line }).collect();
        let is_blank = text.trim().is_empty();
        self.is_emptied = is_blank && (self.is_emptied || self.is_written && !old.iter().all(Line::is_blank));
        let count = |text: &str| old.iter().filter(|line| line.text == text).count();
        let new_count = |of: &str| text.lines().filter(|text| *text == of).count();
        // When the owner adds a line that is there already, nothing tells the two apart, so both are theirs.
        let is_from_owner = |text: &str| {
            new_count(text) > count(text) || old.iter().any(|line| line.is_from_owner && line.text == text)
        };
        let line = |text: &str| match old.iter().position(|line| line.text == text) {
            Some(place) if !is_from_owner(text) => raw[place].clone(),
            _ => Line { text: text.into(), is_from_owner: true },
        };
        self.lines = text.lines().map(line).collect();
        let is_gone = |line: &Line| !line.is_blank() && new_count(&line.text) < count(&line.text);
        let gone = raw.into_iter().zip(&old).filter(|(_, line)| is_gone(line));
        self.removed.extend(gone.flat_map(|(raw, line)| [raw.text, line.text.clone()]));
        // Its line numbers would be wrong now.
        self.reader.ask_again();
    }

    /// Reads the whole transcript once more, for the last pass after the Call.
    pub fn read_again(&mut self) {
        self.reader.restart();
    }

    /// What to ask next: first for the document, and then for changes to it from every further part of the transcript.
    /// `None` when all of it is read, or when the owner emptied the document.
    pub fn next(&self, call: &Call, notes: &Notes) -> Option<Request> {
        if self.is_emptied {
            return None;
        }
        let is_new = self.lines.iter().all(Line::is_blank);
        let (asked, language, share) = (&self.asked, call.language(), call.space() / SHARE);
        let notes = notes.show(share);
        let system = if is_new { WRITE } else { REVISE };
        let size = self.lines.iter().map(Line::size).sum::<usize>().min(share);
        let used = system.len() + asked.len() + notes.len() + size;
        let part = self.reader.next(call, call.space().saturating_sub(used))?;
        let part_text = part.show();
        if is_new {
            let text =
                format!("Notes:\n{notes}\nTranscript:\n{part_text}\nThe document to write, in {language}: {asked}");
            return Some(call.request(&self.reader, system.into(), text, None, part));
        }
        let lines = self.lines_about(&part_text, share);
        let document: String = lines.iter().map(|at| format!("{}| {}\n", at + 1, self.lines[*at].text)).collect();
        let text = format!(
            "The document is: {asked}\n\n{document}\nNotes:\n{notes}\nTranscript:\n{part_text}\nReturn the changes, in {language}."
        );
        // When no line fits, the model can still add something at the end.
        let numbers = if lines.is_empty() { vec![self.lines.len()] } else { lines.iter().map(|at| at + 1).collect() };
        let change = object(json!({
            "how": { "type": "string", "enum": ["replace", "add"] },
            "line": { "type": "integer", "enum": numbers },
            "text": { "type": "string" },
        }));
        let schema = object(json!({ "changes": array(change) }));
        let mut request = call.request(&self.reader, system.into(), text, Some(schema), part);
        request.lines = lines;
        Some(request)
    }

    /// The lines that fit in this many bytes, in order. Those that share the most words with `text` go first.
    fn lines_about(&self, text: &str, space: usize) -> Vec<usize> {
        let said: HashSet<_> = words(text).into_iter().collect();
        let mut lines: Vec<_> = (0..self.lines.len()).filter(|at| !self.lines[*at].is_blank()).collect();
        lines.sort_by_cached_key(|at| {
            let words: HashSet<_> = words(&self.lines[*at].text).into_iter().collect();
            Reverse(words.intersection(&said).count())
        });
        let mut size = 0;
        lines.retain(|at| {
            let fits = size + self.lines[*at].size() <= space;
            size += if fits { self.lines[*at].size() } else { 0 };
            fits
        });
        lines.sort_unstable();
        lines
    }

    /// Takes the answer of a model. Nothing changes when it is broken or late. Give an empty one when the model said that
    /// the request was too long. `is_cut_off` says that the model reached the longest answer it was allowed to give.
    pub fn take(&mut self, request: &Request, answer: &str, is_cut_off: bool) -> Result<()> {
        if self.reader.is_late(request) {
            return Err(Error::Late);
        }
        let taken = self.apply(request, answer, is_cut_off);
        match taken {
            // The next request adds what is missing, from the same part.
            Ok(()) if is_cut_off => self.reader.ask_again(),
            Ok(()) => self.reader.read(request),
            Err(_) => self.reader.failed(request),
        }
        taken
    }

    fn apply(&mut self, request: &Request, answer: &str, is_cut_off: bool) -> Result<()> {
        if request.schema.is_none() {
            let document = unwrap(answer.trim());
            // The last line is only half there.
            let document =
                if is_cut_off { document.rsplit_once('\n').map_or("", |(whole, _)| whole) } else { document };
            if document.trim().is_empty() {
                return Err(Error::Broken);
            }
            let removed: HashSet<_> = self.removed.iter().map(|text| words(text)).collect();
            let stays_away = |line: &Line| !words(&line.text).is_empty() && removed.contains(&words(&line.text));
            self.lines = lines(document).filter(|line| !stays_away(line)).collect();
            self.is_written = true;
            return Ok(());
        }
        let changes = request.parse::<Changes>(answer)?.changes;
        // A replacement with nothing new in it is refused, so its line stays. That line can then be what another change
        // wanted to write, so everything is done again.
        let mut refused = HashSet::new();
        loop {
            match self.changed(request, &changes, &refused) {
                Ok(lines) => break self.lines = lines,
                Err(at) => refused.insert(at),
            };
        }
        Ok(())
    }

    /// The document with these changes, or the line whose replacement has nothing new in it.
    fn changed(
        &self,
        request: &Request,
        changes: &[Change],
        refused: &HashSet<usize>,
    ) -> std::result::Result<Vec<Line>, usize> {
        // The first replacement of each line that the model saw. The owner's lines stay.
        let replacement = |at: usize, line: &Line| {
            let mut changes = changes.iter().filter(|change| change.how == How::Replace && change.line == at + 1);
            let can_change = !line.is_from_owner && request.lines.contains(&at) && !refused.contains(&at);
            changes.next().filter(|_| can_change)
        };
        let stays = self.lines.iter().enumerate().filter(|(at, line)| replacement(*at, line).is_none());
        let known = stays.map(|(_, line)| &line.text).chain(&self.removed);
        let mut known: HashSet<_> = known.map(|text| words(text)).collect();
        let mut new = |text: &str| -> Vec<Line> {
            lines(text).filter(|line| words(&line.text).is_empty() || known.insert(words(&line.text))).collect()
        };
        let mut result = Vec::new();
        for (at, line) in self.lines.iter().enumerate() {
            match replacement(at, line) {
                None => result.push(line.clone()),
                Some(change) => {
                    let new = new(&change.text);
                    if new.is_empty() && !change.text.is_empty() {
                        return Err(at);
                    }
                    result.extend(new);
                }
            }
            let added = changes.iter().filter(|change| change.how == How::Add && change.line == at + 1);
            added.for_each(|change| result.extend(new(&change.text)));
        }
        Ok(result)
    }
}

impl Line {
    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn size(&self) -> usize {
        self.text.len() + NUMBER
    }
}

fn lines(text: &str) -> impl Iterator<Item = Line> {
    text.lines().map(|text| Line { text: text.trim_end().into(), is_from_owner: false })
}

/// Takes the document out of the code block that some models put around it.
fn unwrap(answer: &str) -> &str {
    let inside = answer.strip_prefix("```markdown").or_else(|| answer.strip_prefix("```md"));
    inside.map_or(answer, |inside| inside.trim_end().trim_end_matches("```").trim())
}
