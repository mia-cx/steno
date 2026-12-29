//! A Markdown document that the owner asked for, made from a Call.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    Call, Error, Notes, Request, Result,
    call::Reader,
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

/// An Artifact in Markdown. The owner can edit it at any moment, and no model changes the lines that they wrote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    /// The owner's words: "a mail to Sam".
    asked: String,
    lines: Vec<Line>,
    /// What the owner threw away, so that no model brings it back.
    removed: Vec<String>,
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
        Self { asked: asked.into(), lines: Vec::new(), removed: Vec::new(), reader: Reader::default() }
    }

    /// The document. Empty until the first answer.
    pub fn text(&self) -> String {
        self.lines.iter().map(|line| format!("{}\n", line.text)).collect()
    }

    /// Takes over the document as the owner changed it.
    pub fn edit(&mut self, text: &str) {
        let old = std::mem::take(&mut self.lines);
        let is_from_owner = |text: &str| !old.iter().any(|line| line.text == text && !line.is_from_owner);
        self.lines = text.lines().map(|text| Line { text: text.into(), is_from_owner: is_from_owner(text) }).collect();
        let is_gone = |line: &Line| !line.text.trim().is_empty() && !self.lines.iter().any(|new| new.text == line.text);
        self.removed.extend(old.into_iter().filter(is_gone).map(|line| line.text));
        // Its line numbers would be wrong now.
        self.reader.ask_again();
    }

    /// Reads the whole transcript once more, for the last pass after the Call.
    pub fn read_again(&mut self) {
        self.reader.restart();
    }

    /// What to ask next: first for the document, and then for changes to it from every further part of the transcript.
    /// `None` when all of it is read.
    pub fn next(&self, call: &Call, notes: &Notes) -> Option<Request> {
        let (asked, language) = (&self.asked, call.language());
        let notes = notes.show(call.space() / 3);
        let is_new = self.text().trim().is_empty();
        let system = if is_new { WRITE } else { REVISE };
        let lines = self.lines.iter().enumerate().filter(|(_, line)| !line.text.trim().is_empty());
        let numbers: Vec<_> = lines.clone().map(|(index, _)| index + 1).collect();
        let document: String = lines.map(|(index, line)| format!("{}| {}\n", index + 1, line.text)).collect();
        let used = system.len() + asked.len() + notes.len() + document.len();
        let part = self.reader.next(call, call.space().saturating_sub(used))?;
        let part_text = part.show();
        if is_new {
            let text =
                format!("Notes:\n{notes}\nTranscript:\n{part_text}\nThe document to write, in {language}: {asked}");
            return Some(call.request(&self.reader, system.into(), text, None, part));
        }
        let text = format!(
            "The document is: {asked}\n\n{document}\nNotes:\n{notes}\nTranscript:\n{part_text}\nReturn the changes, in {language}."
        );
        let change = object(json!({
            "how": { "type": "string", "enum": ["replace", "add"] },
            "line": { "type": "integer", "enum": numbers },
            "text": { "type": "string" },
        }));
        Some(call.request(&self.reader, system.into(), text, Some(object(json!({ "changes": array(change) }))), part))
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
            self.lines = lines(document).collect();
            return Ok(());
        }
        let mut changes = request.parse::<Changes>(answer)?.changes;
        // From the end to the start, so that the numbers of the lines stay right.
        changes.sort_by_key(|change| std::cmp::Reverse(change.line));
        for Change { how, line, text } in changes {
            let Some(old) = line.checked_sub(1).and_then(|index| self.lines.get(index)) else { continue };
            let others = self.lines.iter().enumerate().filter(|(index, _)| how == How::Add || index + 1 != line);
            let known: Vec<_> =
                others.map(|(_, line)| &line.text).chain(&self.removed).map(|text| words(text)).collect();
            let is_new = |line: &Line| words(&line.text).is_empty() || !known.contains(&words(&line.text));
            let new: Vec<_> = lines(&text).filter(is_new).collect();
            if new.is_empty() && !text.is_empty() {
                continue;
            }
            match how {
                How::Replace if !old.is_from_owner => drop(self.lines.splice(line - 1..line, new)),
                How::Add => drop(self.lines.splice(line..line, new)),
                How::Replace => {}
            }
        }
        Ok(())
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
