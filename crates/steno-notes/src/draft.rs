//! A Markdown document that the owner asked for, made from a Call.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    Call, Error, Notes, Request, Result,
    artifact::{self, SHARE},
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
    /// The owner has it in an editor, with this text so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    typing: Option<String>,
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
            typing: None,
            reader: Reader::default(),
        }
    }

    /// The document as the owner has it now. Empty until the first answer.
    pub fn text(&self) -> String {
        self.typing.clone().unwrap_or_else(|| self.settled())
    }

    /// The same without what the owner is still typing. Nobody can tell yet that a part of a card number is private, so this is
    /// all that anybody else may see.
    pub fn settled(&self) -> String {
        self.lines.iter().map(|line| format!("{}\n", line.text)).collect()
    }

    /// The owner opens it in an editor. Until [`Self::end`], no model works on it, and what they write counts as one change then.
    pub fn begin(&mut self) {
        self.typing = Some(self.text());
        // The answer to an earlier question would change what the owner has in front of them.
        self.reader.ask_again();
    }

    /// What the owner has in the editor now.
    pub fn type_in(&mut self, text: &str) {
        self.typing = Some(text.into());
    }

    /// The owner is done. Nothing else ends it.
    pub fn end(&mut self) {
        self.typing.take().into_iter().for_each(|text| self.edit(&text));
    }

    pub fn is_written_in(&self) -> bool {
        self.typing.is_some()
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
    /// `None` when all of it is read, when the owner emptied the document, or while they have it in an editor.
    pub fn next(&self, call: &Call, notes: &Notes) -> Option<Request> {
        if self.is_emptied || self.typing.is_some() {
            return None;
        }
        let is_new = self.lines.iter().all(Line::is_blank);
        let (asked, language, share) = (&self.asked, call.language(), call.space() / SHARE);
        let system = if is_new { WRITE } else { REVISE };
        let size = self.lines.iter().map(Line::size).sum::<usize>().min(share);
        let (notes, part) = artifact::next(call, notes, &self.reader, system.len() + asked.len() + size)?;
        let part_text = part.show();
        if is_new {
            let text =
                format!("Notes:\n{notes}\nTranscript:\n{part_text}\nThe document to write, in {language}: {asked}");
            return Some(call.request(&self.reader, system.into(), text, None, part));
        }
        let texts: Vec<_> = self.lines.iter().map(|line| line.text.as_str()).collect();
        let lines = artifact::about(&texts, &part_text, share);
        let document: String = lines.iter().map(|at| format!("{}| {}\n", at + 1, self.lines[*at].text)).collect();
        let text = artifact::changes("document", asked, &document, &notes, &part_text, language);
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
