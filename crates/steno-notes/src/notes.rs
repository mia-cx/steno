//! The running page of decisions, to-dos and open questions in a Call.

use std::{
    collections::{BTreeMap, HashSet},
    fmt,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use steno_core::{SAMPLE_RATE, transcript::TurnId};

use crate::{
    Call, Error, Request, Result,
    call::{FRAME, NUMBER, Part, Reader, has_words_of},
    words::words,
};

/// How long the Notes stay as they are, at least.
const PAUSE: u64 = 60 * SAMPLE_RATE as u64;
/// Fewer new letters than this are "yes", "okay" and the like. They wait for what comes next.
const FEWEST_LETTERS: usize = 20;
/// The Notes take at most one part in this many of the text in a request. The oldest lines are left out first.
const SHARE: usize = 3;
/// How many lines the last pass goes through in one request, so that the answer fits.
const MOST_LINES: usize = 20;
/// Fewer lines of a kind than this are quickly read. They stay as they are, because a small model sometimes throws away a
/// right one.
const FEWEST_LINES: usize = 5;

const READ: &str = r#"You keep the notes of a conversation, in {language}. You get the notes so far and new lines of its transcript, made by speech recognition. Return only what the new lines add or change:
- todos: a task for after the conversation that one of the speakers takes on or is given, with who and when in the words of the speakers. Leave who or when empty if nobody said it.
- decisions: a choice that the speakers made together. What one person will do is a todo, not a decision.
- open: a question that one of the speakers asked and that nobody could answer yet. Never make up a question yourself. A question that got an answer is not open.
Leave out small talk, stories, opinions, plans that were dropped, and what only happens in the conversation itself, such as a presentation. Most lines need no note, and empty lists are fine.
First write in outcome what the new lines lead to, in one or two sentences.
from holds the numbers of the lines where it was said. The text is one short sentence in your own words.
When a new line changes a note, replaces is the number of that note and the text is what holds now. Otherwise replaces is "new". Never repeat a note.
When there are notes already, settled holds the ones that are over: a question that got its answer, or a todo that was cancelled. If the answer is worth keeping, write it as a decision that replaces the question instead.

Example of new lines, in French:
1. Kim: On chante sur la place ?
2. Lee: Trop de vent. Prenons plutôt l'église.
3. Kim: L'église, d'accord. Je demande au curé lundi.
4. Lee: Et qui apporte les chaises ?
5. Kim: Aucune idée. On verra.
Answer:
{"outcome in French": "La chorale chante dans l'église, et Kim demande au curé. On ne sait pas encore qui apporte les chaises.", "todos": [{"from": [3], "replaces": "new", "text in French": "Demander l'église au curé.", "who": "Kim", "when": "lundi"}], "decisions": [{"from": [2, 3], "replaces": "new", "text in French": "La chorale chante dans l'église."}], "open": [{"from": [4, 5], "replaces": "new", "text in French": "Qui apporte les chaises ?"}]}"#;

const SUM_UP: &str = "\
You get the notes of a conversation, the summary so far and what happened next. Return a title of at most eight words that says what the conversation is about, and a summary of the whole conversation in two to four sentences. Use only what is there, and where the speakers ended up.";

/// The Notes of one Call, with its title and summary.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Notes {
    /// Empty until the last pass.
    pub title: String,
    /// Empty until the last pass.
    pub summary: String,
    lines: Vec<Line>,
    /// What each part of the transcript led to, for the summary.
    #[serde(default)]
    outcomes: Vec<String>,
    /// The lines that the last pass still has to go through.
    #[serde(default)]
    untidy: Vec<LineId>,
    line_count: u32,
    reader: Reader,
    /// The start of the Call counts too, because a model that only gets a greeting makes something up.
    asked_at: u64,
    step: Step,
}

/// One line of the Notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub id: LineId,
    pub kind: Kind,
    pub text: String,
    /// Who does it. Empty when nobody said so, and so is `when`.
    pub who: String,
    pub when: String,
    /// Where it was said. When people changed their mind, it holds the turns from before too. The last one is the main one,
    /// to show the line with. Only the owner's own lines can have none.
    pub turns: Vec<TurnId>,
    /// When the main turn began.
    pub at: u64,
    /// The owner wrote or changed it, so no model does.
    pub is_from_owner: bool,
}

/// A line keeps its identity when it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LineId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Decision,
    ToDo,
    Question,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Step {
    #[default]
    During,
    Read,
    Tidy,
    SumUp,
    Done,
}

/// What models answer.
#[derive(Deserialize)]
struct Found {
    decisions: Vec<FoundLine>,
    todos: Vec<FoundLine>,
    open: Vec<FoundLine>,
    #[serde(default)]
    settled: Vec<Settled>,
    /// Only the outcome, whose name depends on the language.
    #[serde(flatten)]
    outcome: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Settled {
    from: Vec<usize>,
    note: String,
}

#[derive(Deserialize)]
struct FoundLine {
    from: Vec<usize>,
    replaces: String,
    #[serde(default)]
    who: String,
    #[serde(default)]
    when: String,
    /// Only the text, whose name depends on the language.
    #[serde(flatten)]
    text: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Entries {
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    notes: Vec<String>,
    #[serde(default)]
    keep: String,
}

#[derive(Deserialize)]
struct Summary {
    title: String,
    summary: String,
}

impl Notes {
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// Adds a line of the owner's.
    pub fn add(&mut self, kind: Kind, text: &str) -> LineId {
        let line = Line {
            id: LineId(self.line_count),
            kind,
            text: text.into(),
            who: String::new(),
            when: String::new(),
            turns: Vec::new(),
            at: 0,
            is_from_owner: true,
        };
        self.push(line)
    }

    /// Puts the owner's version in place of the line with the same id. It is the owner's from now on, also when a model
    /// took that line away in the meantime.
    pub fn edit(&mut self, line: Line) {
        self.lines.retain(|old| old.id != line.id);
        self.put(Line { is_from_owner: true, ..line });
        // An answer that is on its way is about the line from before.
        self.reader.ask_again();
    }

    /// Removes a line for the owner.
    pub fn remove(&mut self, id: LineId) {
        self.lines.retain(|line| line.id != id);
        self.reader.ask_again();
    }

    /// What to ask while people talk. `None` when it's too soon, or when nothing was said that matters. `now` is the
    /// moment in the recording.
    pub fn during(&mut self, call: &Call, now: u64) -> Option<Request> {
        if self.step != Step::During || now < self.asked_at + PAUSE {
            return None;
        }
        let request = self.read(call)?;
        if request.part.letters() < FEWEST_LETTERS {
            return None;
        }
        self.asked_at = now;
        Some(request)
    }

    /// What to ask when the transcript is complete. `None` when the Notes are done.
    ///
    /// This reads what is left, goes through the lines once, and writes the summary. It never reads a turn again. When there
    /// are new turns after that, it does the same for those.
    pub fn after(&mut self, call: &Call) -> Option<Request> {
        loop {
            let (request, next) = match self.step {
                Step::During => (None, Step::Read),
                Step::Read => (self.read(call), Step::Tidy),
                Step::Tidy => (self.tidy(call), Step::SumUp),
                Step::SumUp => (self.sum_up(call), Step::Done),
                Step::Done if self.read(call).is_none() => return None,
                Step::Done => (None, Step::Read),
            };
            if request.is_some() {
                return request;
            }
            if next == Step::Tidy {
                self.untidy = self.lines.iter().map(|line| line.id).collect();
            }
            self.step = next;
            // An answer from the step before comes too late now.
            self.reader.ask_again();
        }
    }

    /// Takes the answer of a model. Nothing changes when it is broken or late. Give an empty one when the model said that
    /// the request was too long.
    pub fn take(&mut self, request: &Request, answer: &str) -> Result<()> {
        if self.reader.is_late(request) {
            return Err(Error::Late);
        }
        let taken = match self.step {
            Step::Tidy => self.take_entries(request, answer),
            Step::SumUp => self.take_summary(request, answer),
            _ => self.take_lines(request, answer),
        };
        match taken {
            Ok(()) => self.reader.read(request),
            Err(_) => self.reader.failed(request),
        }
        taken
    }

    fn take_lines(&mut self, request: &Request, answer: &str) -> Result<()> {
        let Found { decisions, todos, open, settled, outcome } = request.parse(answer)?;
        self.outcomes.extend(outcome.into_values().map(|outcome| request.spell(&outcome)));
        let kinds = [(Kind::ToDo, todos), (Kind::Decision, decisions), (Kind::Question, open)];
        let found: Vec<_> =
            kinds.into_iter().flat_map(|(kind, lines)| lines.into_iter().map(move |line| (kind, line))).collect();
        // Something new has to say that a line is over, and not a long turn that began before it. When it also gets
        // something in its place, it isn't over.
        let mut named: HashSet<_> = found.iter().filter_map(|(_, line)| number(&line.replaces)).collect();
        for Settled { from, note } in settled {
            let Some(id) = number(&note).filter(|id| !named.contains(id)) else { continue };
            let Some(said_at) = request.part.pieces(&from).last().map(|piece| piece.at) else { continue };
            self.lines.retain(|line| line.is_from_owner || line.id != id || line.at > said_at);
        }
        for (kind, found) in found {
            let Some(new) = self.line_from(request, kind, &found) else { continue };
            // The first one takes the place of the line that it names. Another one for the same line stands beside it.
            let id = number(&found.replaces).filter(|id| named.remove(id));
            match self.lines.iter_mut().find(|line| Some(line.id) == id && !line.is_from_owner) {
                Some(line) => *line = line.followed_by(&new),
                None => drop(self.push(new)),
            }
        }
        Ok(())
    }

    /// Every entry becomes one line, or none. What the model forgets stays as it is, and so does the owner's.
    fn take_entries(&mut self, request: &Request, answer: &str) -> Result<()> {
        let mut asked: Vec<_> = request.lines.iter().map(|id| LineId(*id as u32)).collect();
        // Also after a broken answer, because the same question would get the same one.
        self.untidy.retain(|id| !asked.contains(id));
        for Entry { notes, keep } in request.parse::<Entries>(answer)?.entries {
            let named: Vec<_> = notes.iter().filter_map(|note| number(note)).collect();
            // A line belongs to the first entry that names it.
            let ids: Vec<_> = asked.extract_if(.., |id| named.contains(id)).collect();
            let lines = self.lines.extract_if(.., |line| ids.contains(&line.id) && !line.is_from_owner);
            let mut lines: Vec<_> = lines.collect();
            // In the order in which they were said. The joined line keeps the lowest number.
            lines.sort_by_key(|line| line.at);
            let id = lines.iter().map(|line| line.id).min();
            let line = lines.into_iter().reduce(|line, later| line.followed_by(&later));
            let line = line.zip(id).map(|(line, id)| Line { id, ..line });
            // What says the same as the owner isn't needed beside it.
            let has_owner = self.lines.iter().any(|line| ids.contains(&line.id));
            let is_kept = |line: &Line| keep != "no" || line.kind == Kind::Decision;
            if let Some(line) = line.filter(is_kept).filter(|_| !has_owner) {
                self.put(line);
            }
        }
        Ok(())
    }

    fn take_summary(&mut self, request: &Request, answer: &str) -> Result<()> {
        let answer = request.parse(answer);
        if answer.is_ok() || request.is_smallest() {
            self.outcomes.drain(..request.sizes.len());
        }
        let Summary { title, summary } = answer?;
        (self.title, self.summary) = (request.spell(&title), request.spell(&summary));
        Ok(())
    }

    fn read(&self, call: &Call) -> Option<Request> {
        let notes = self.show(call.space() / SHARE);
        let part = self.reader.next(call, call.space().saturating_sub(READ.len() + notes.len()))?;
        let text = format!(
            "Notes so far:\n{notes}\n{}\nReturn the notes that these lines add or change, in {}.",
            part.show(),
            call.language()
        );
        let notes = self.lines.iter().filter(|line| !line.is_from_owner).map(|line| line.id.to_string());
        let notes: Vec<_> = notes.collect();
        let replaces: Vec<_> = ["new".to_owned()].into_iter().chain(notes.iter().cloned()).collect();
        // Otherwise a small model writes in the language of the example, or in English.
        let text_field = format!("text in {}", call.language());
        let string = json!({ "type": "string" });
        let from = json!({ "type": "array", "items": { "type": "integer", "enum": part.numbers() }, "minItems": 1 });
        let mut fields = json!({
            "from": from,
            "replaces": { "type": "string", "enum": replaces },
            text_field: string,
        });
        let note = array(object(fields.clone()));
        (fields["who"], fields["when"]) = (string.clone(), string);
        // One list for each kind, because a small model writes a note for every line when there is a single list. And the
        // outcome first, because it copies the transcript line by line when it starts with the lists.
        let outcome = format!("outcome in {}", call.language());
        let mut lists =
            json!({ outcome: { "type": "string" }, "todos": array(object(fields)), "decisions": note, "open": note });
        if !notes.is_empty() {
            lists["settled"] = array(object(json!({ "from": from, "note": { "type": "string", "enum": notes } })));
        }
        let schema = object(lists);
        Some(call.request(&self.reader, READ.replace("{language}", call.language()), text, Some(schema), part))
    }

    /// Goes through the lines of one kind at a time.
    fn tidy(&mut self, call: &Call) -> Option<Request> {
        loop {
            let first = self.lines.iter().find(|line| self.untidy.contains(&line.id))?;
            let kind = first.kind;
            let is_next = |line: &&Line| line.kind == kind && self.untidy.contains(&line.id);
            let (system, asks_to_keep) = kind.tidying();
            let next: Vec<_> = self.lines.iter().filter(is_next).take(MOST_LINES).collect();
            let sizes = next.iter().map(|line| line.to_string().len() + NUMBER);
            let next = &next[..how_many_fit(sizes, call.space().saturating_sub(system.len() + FRAME))];
            let ids: Vec<_> = next.iter().map(|line| line.id).collect();
            if ids.len() < FEWEST_LINES {
                self.untidy.retain(|id| !ids.contains(id) && *id != first.id);
                continue;
            }
            let text = next.iter().map(|line| format!("{}: {line}\n", line.id)).collect();
            let numbers: Vec<_> = ids.iter().map(LineId::to_string).collect();
            let mut entry = json!({
                "about": { "type": "string" },
                "notes": { "type": "array", "items": { "type": "string", "enum": numbers }, "minItems": 1, "maxItems": 6 },
            });
            if asks_to_keep {
                entry["keep"] = json!({ "type": "string", "enum": ["yes", "no"] });
            }
            let schema = object(json!({ "entries": array(object(entry)) }));
            let mut request = call.request(&self.reader, system, text, Some(schema), Part::default());
            request.lines = ids.iter().map(|id| id.0 as usize).collect();
            return Some(request);
        }
    }

    /// The summary comes from what every part led to, and the Notes say where that ended.
    fn sum_up(&self, call: &Call) -> Option<Request> {
        if self.outcomes.is_empty() {
            return None;
        }
        let notes = self.show(call.space() / SHARE);
        let used = SUM_UP.len() + notes.len() + self.summary.len() + FRAME;
        let mut sizes: Vec<_> = self.outcomes.iter().map(|outcome| outcome.len() + 1).collect();
        let space = self.reader.limited(call.space().saturating_sub(used));
        sizes.truncate(how_many_fit(sizes.iter().copied(), space).max(1));
        let next = self.outcomes[..sizes.len()].join("\n");
        let language = call.language();
        let text = format!(
            "Notes:\n{notes}\nSummary so far: {}\n\nWhat happened next:\n{next}\n\nWrite in {language}.",
            self.summary
        );
        let schema = object(json!({ "title": { "type": "string" }, "summary": { "type": "string" } }));
        let mut request = call.request(&self.reader, SUM_UP.into(), text, Some(schema), Part::default());
        request.sizes = sizes;
        Some(request)
    }

    /// The newest lines that fit in this many bytes, for a model.
    pub(crate) fn show(&self, space: usize) -> String {
        let lines: Vec<_> = self.lines.iter().map(|line| format!("{} {}: {line}\n", line.id, line.kind)).collect();
        let newest = how_many_fit(lines.iter().rev().map(String::len), space);
        if newest == 0 { "None.\n".into() } else { lines[lines.len() - newest..].concat() }
    }

    /// Puts a line at its old place, in the order in which they were found.
    fn put(&mut self, line: Line) {
        let place = self.lines.partition_point(|there| there.id < line.id);
        self.lines.insert(place, line);
    }

    fn push(&mut self, line: Line) -> LineId {
        let id = LineId(self.line_count);
        self.line_count += 1;
        self.lines.push(Line { id, ..line });
        id
    }

    /// What a model found, if something new that was said supports it.
    fn line_from(&self, request: &Request, kind: Kind, found: &FoundLine) -> Option<Line> {
        let pieces = request.part.pieces(&found.from);
        let text = request.spell(&found.text.values().map(String::as_str).collect::<String>());
        let newest = pieces.last().filter(|_| !text.is_empty())?;
        // The pieces of a long turn come in a row.
        let mut turns: Vec<_> = pieces.iter().map(|piece| piece.turn).collect();
        turns.dedup();
        // Models like to fill in something. A name can come from anywhere, but a day belongs to these turns.
        let who = Some(&found.who).filter(|who| request.part.has_words_of(who));
        let when = Some(&found.when).filter(|when| has_words_of(&pieces, when));
        Some(Line {
            id: LineId(self.line_count),
            kind,
            text,
            who: who.map_or_else(String::new, |who| request.spell(who)),
            when: when.map_or_else(String::new, |when| request.spell(when)),
            at: newest.at,
            turns,
            is_from_owner: false,
        })
    }
}

impl Line {
    /// This line and one that was found after it, as one line. It says what was said last. The turns of both support it, and
    /// somebody who was named still does it.
    fn followed_by(&self, later: &Self) -> Self {
        let (first, main) = if later.at < self.at { (later, self) } else { (self, later) };
        let others = first.turns.iter().filter(|turn| !main.turns.contains(turn));
        let turns = others.chain(&main.turns).copied().collect();
        let who = if main.who.is_empty() { first.who.clone() } else { main.who.clone() };
        Self { id: self.id, who, turns, ..main.clone() }
    }
}

impl Kind {
    /// The request of the last pass for lines of this kind, and whether it asks which of them are worth keeping. It doesn't
    /// for decisions: a small model throws away the right ones there.
    fn tidying(self) -> (String, bool) {
        let (kinds, kind, keep) = match self {
            Self::ToDo => (
                "to-dos",
                "task",
                "\n- keep: \"yes\" if it is something that somebody still has to do after the conversation. Showing a slide, giving a presentation or talking about something next was over when the conversation ended: then it is \"no\".",
            ),
            Self::Decision => ("decisions", "decision", ""),
            Self::Question => (
                "open questions",
                "question",
                "\n- keep: \"yes\" if it is a question that the speakers have to answer after the conversation. Details that are unclear, questions about the conversation itself, and questions that a later note answers are not open: then it is \"no\".",
            ),
        };
        let system = format!(
            "\
You tidy the {kinds} in the notes of a conversation. They are in the order in which things were said, and many say the same thing twice. Make a list with one entry for each {kind}.
- about: what it is, in two to six words.
- notes: the numbers of all notes about exactly that. Every note goes into one entry. Two different things are two entries.{keep}"
        );
        (system, !keep.is_empty())
    }
}

/// The text, with who and when behind it if it doesn't say so itself: "Send the budget (Sam, Friday)".
impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let text = words(&self.text);
        let is_missing = |extra: &&str| words(extra).iter().any(|word| !text.contains(word));
        let extras: Vec<_> = [self.who.as_str(), &self.when].into_iter().filter(is_missing).collect();
        f.write_str(&self.text)?;
        if extras.is_empty() { Ok(()) } else { write!(f, " ({})", extras.join(", ")) }
    }
}

/// As models see it: "N3".
impl fmt::Display for LineId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "N{}", self.0 + 1)
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Decision => "decision",
            Self::ToDo => "todo",
            Self::Question => "open",
        })
    }
}

/// How many texts of these sizes fit one after another.
fn how_many_fit(sizes: impl Iterator<Item = usize>, space: usize) -> usize {
    let ends = sizes.scan(0, |end, size| {
        *end += size;
        Some(*end)
    });
    ends.take_while(|end| *end <= space).count()
}

/// The line that a model means by "N3".
fn number(text: &str) -> Option<LineId> {
    Some(LineId(text.strip_prefix('N')?.parse::<u32>().ok()?.checked_sub(1)?))
}

/// An object with exactly these fields. Cloud models want it this strict.
pub(crate) fn object(fields: Value) -> Value {
    let names: Vec<_> = fields.as_object().into_iter().flat_map(|fields| fields.keys()).collect();
    json!({ "type": "object", "properties": fields, "required": names, "additionalProperties": false })
}

pub(crate) fn array(items: Value) -> Value {
    json!({ "type": "array", "items": items })
}
