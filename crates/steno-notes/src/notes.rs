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
    call::{Part, Reader, has_words_of},
    words::{is_about_the_same, likeness, says_the_same, words},
};

/// How long the Notes stay as they are, at least.
const PAUSE: u64 = 60 * SAMPLE_RATE as u64;
/// Fewer new letters than this are "yes", "okay" and the like. They wait for what comes next.
const FEWEST_LETTERS: usize = 20;
/// The Notes take at most one part in this many of the text in a request. The oldest lines are left out first.
const SHARE: usize = 3;

const READ: &str = r#"You keep the notes of a conversation, in {language}. You get the notes so far and new lines of its transcript, made by speech recognition. Return only what the new lines add or change:
- todos: a task that one of the speakers takes on or is given, with who and when in the words of the speakers. Leave who or when empty if nobody said it.
- decisions: a choice that the speakers made together. What one person will do is a todo, not a decision.
- open: what the speakers say they still have to decide or find out. A question that got an answer is not open.
Leave out small talk, stories, opinions and plans that were dropped. Most lines need no note, and empty lists are fine.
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

const TIDY: &str = "\
You get the notes of a conversation. Find notes that say the same thing twice, or that a later note has overtaken. Return each of those pairs. Notes about different things are not a pair, even when they are about the same subject. An empty list is often the right answer.";

const SUM_UP: &str = "\
You get the notes of a conversation, the summary so far and the next part of its transcript. Return a title of at most eight words that says what the conversation is about, and a summary of the whole conversation in two to four sentences. Use only what was said, and where the speakers ended up.";

/// The Notes of one Call, with its title and summary.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Notes {
    /// Empty until the last pass.
    pub title: String,
    /// Empty until the last pass.
    pub summary: String,
    lines: Vec<Line>,
    /// What was in the Notes until it was settled, or until somebody changed their mind or the owner changed it. The last
    /// pass reads the same words again, and must not bring it back.
    past: Vec<Past>,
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
    /// Where it was said. When people changed their mind, it holds the turns from before too. Only the owner's own lines
    /// can have none.
    pub turns: Vec<TurnId>,
    /// When the newest of those turns began.
    pub at: u64,
    /// The owner wrote or changed it, so no model does.
    pub is_from_owner: bool,
}

/// A line that isn't in the Notes any more.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Past {
    line: Line,
    /// When something new took its place or settled it. It can come back when somebody says it again after that. `None` when
    /// the owner didn't want it, and then it never does.
    until: Option<u64>,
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
struct Pairs {
    pairs: Vec<[String; 2]>,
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
        let new = Line { is_from_owner: true, ..line };
        match self.line(new.id) {
            Some(old) => {
                let old = std::mem::replace(old, new);
                self.forget(old);
            }
            None => self.lines.push(new),
        }
    }

    /// Removes a line for the owner.
    pub fn remove(&mut self, id: LineId) {
        if let Some(index) = self.lines.iter().position(|line| line.id == id) {
            let old = self.lines.remove(index);
            self.forget(old);
        }
    }

    /// The owner doesn't want this, also not when somebody says it again.
    fn forget(&mut self, line: Line) {
        self.past.push(Past { line, until: None });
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
    pub fn after(&mut self, call: &Call) -> Option<Request> {
        loop {
            let request = match self.step {
                Step::During => None,
                Step::Read => self.read(call),
                Step::Tidy => self.tidy(call),
                Step::SumUp => self.sum_up(call),
                Step::Done => return None,
            };
            if request.is_some() {
                return request;
            }
            self.go_on();
        }
    }

    /// Takes the answer of a model. Nothing changes when it is broken or late. Give an empty one when the model said that
    /// the request was too long.
    pub fn take(&mut self, request: &Request, answer: &str) -> Result<()> {
        if self.reader.is_late(request) {
            return Err(Error::Late);
        }
        let taken = self.apply(request, answer);
        match taken {
            _ if self.step == Step::Tidy => self.go_on(),
            Ok(()) => self.reader.read(request),
            Err(_) => self.reader.failed(request),
        }
        taken
    }

    fn apply(&mut self, request: &Request, answer: &str) -> Result<()> {
        match self.step {
            Step::Tidy => {
                for [a, b] in request.parse::<Pairs>(answer)?.pairs {
                    self.join(number(&a), number(&b));
                }
            }
            Step::SumUp => {
                let Summary { title, summary } = request.parse(answer)?;
                (self.title, self.summary) = (request.spell(&title), request.spell(&summary));
            }
            _ => {
                let Found { decisions, todos, open, settled } = request.parse(answer)?;
                let decisions = decisions.into_iter().map(|line| (Kind::Decision, line));
                let todos = todos.into_iter().map(|line| (Kind::ToDo, line));
                let found: Vec<_> =
                    decisions.chain(todos).chain(open.into_iter().map(|line| (Kind::Question, line))).collect();
                // A line that gets something in its place isn't over, whatever else the model says.
                let is_replaced = |note: &str| found.iter().any(|(_, line)| line.replaces == note);
                for settled in settled.iter().filter(|settled| !is_replaced(&settled.note)) {
                    self.settle(request, settled);
                }
                // The lines that the answer names change first, each by itself. Only then, new ones are compared with what
                // is there.
                let (mut changed, mut added) = (HashSet::new(), Vec::new());
                for (kind, found) in found {
                    let Some(new) = self.line_from(request, kind, &found) else { continue };
                    match number(&found.replaces).filter(|id| self.is_from_model(*id) && changed.insert(*id)) {
                        Some(id) => self.change(id, new),
                        None => added.push(new),
                    }
                }
                added.into_iter().for_each(|new| self.add_found(new));
            }
        }
        Ok(())
    }

    fn go_on(&mut self) {
        self.reader.restart();
        self.step = match self.step {
            Step::During => Step::Read,
            Step::Read => Step::Tidy,
            Step::Tidy => Step::SumUp,
            Step::SumUp | Step::Done => Step::Done,
        };
    }

    fn read(&self, call: &Call) -> Option<Request> {
        let notes = self.show(call.space() / SHARE);
        let part = self.reader.next(call, call.space().saturating_sub(READ.len() + notes.len()))?;
        let text = format!(
            "Notes so far:\n{notes}\n{}\nReturn the notes that these lines add or change, in {}.",
            part.show(),
            call.language()
        );
        let numbers: Vec<_> = self.lines.iter().map(|line| line.id.to_string()).collect();
        let replaces: Vec<_> = [String::from("new")].into_iter().chain(numbers).collect();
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
        // One list for each kind, because a small model writes a note for every line when there is a single list.
        // Nobody reads this. A small model that starts with the lists copies the transcript line by line.
        let outcome = format!("outcome in {}", call.language());
        let mut lists =
            json!({ outcome: { "type": "string" }, "todos": array(object(fields)), "decisions": note, "open": note });
        let notes = self.lines.iter().filter(|line| !line.is_from_owner).map(|line| line.id.to_string());
        let notes: Vec<_> = notes.collect();
        if !notes.is_empty() {
            lists["settled"] = array(object(json!({ "from": from, "note": { "type": "string", "enum": notes } })));
        }
        let schema = object(lists);
        Some(call.request(&self.reader, READ.replace("{language}", call.language()), text, Some(schema), part))
    }

    fn tidy(&self, call: &Call) -> Option<Request> {
        if self.lines.len() < 2 {
            return None;
        }
        let numbers: Vec<_> = self.lines.iter().map(|line| line.id.to_string()).collect();
        let number = json!({ "type": "string", "enum": numbers });
        let schema = object(
            json!({ "pairs": array(json!({ "type": "array", "items": number, "minItems": 2, "maxItems": 2 })) }),
        );
        Some(call.request(&self.reader, TIDY.into(), self.show(call.space()), Some(schema), Part::default()))
    }

    fn sum_up(&self, call: &Call) -> Option<Request> {
        let notes = self.show(call.space() / SHARE);
        let size = SUM_UP.len() + notes.len() + self.summary.len();
        let part = self.reader.next(call, call.space().saturating_sub(size))?;
        let language = call.language();
        let text =
            format!("Notes:\n{notes}\nSummary so far: {}\n\n{}\nWrite in {language}.", self.summary, part.show());
        let schema = object(json!({ "title": { "type": "string" }, "summary": { "type": "string" } }));
        Some(call.request(&self.reader, SUM_UP.into(), text, Some(schema), part))
    }

    /// The newest lines that fit in this many bytes, for a model.
    pub(crate) fn show(&self, space: usize) -> String {
        let mut size = 0;
        let lines = self.lines.iter().rev().map(|line| format!("{} {}: {line}\n", line.id, line.kind));
        let mut lines: Vec<_> = lines
            .take_while(|line| {
                size += line.len();
                size <= space
            })
            .collect();
        lines.reverse();
        if lines.is_empty() { "None.\n".into() } else { lines.concat() }
    }

    /// Removes a line that is over, when something new says so.
    fn settle(&mut self, request: &Request, Settled { from, note }: &Settled) {
        let Some(newest) = request.part.pieces(from).last().map(|piece| piece.at) else { return };
        let is_it = |line: &Line| Some(line.id) == number(note) && !line.is_from_owner && line.at <= newest;
        if let Some(index) = self.lines.iter().position(is_it) {
            let line = self.lines.remove(index);
            self.past.push(Past { line, until: Some(newest) });
        }
    }

    fn line(&mut self, id: LineId) -> Option<&mut Line> {
        self.lines.iter_mut().find(|line| line.id == id)
    }

    fn push(&mut self, line: Line) -> LineId {
        let id = LineId(self.line_count);
        self.line_count += 1;
        self.lines.push(Line { id, ..line });
        id
    }

    fn is_from_model(&self, id: LineId) -> bool {
        self.lines.iter().any(|line| line.id == id && !line.is_from_owner)
    }

    /// What a model found, if something new that was said supports it.
    fn line_from(&self, request: &Request, kind: Kind, found: &FoundLine) -> Option<Line> {
        let pieces = request.part.pieces(&found.from);
        let text = request.spell(&found.text.values().map(String::as_str).collect::<String>());
        let newest = pieces.last().filter(|_| !text.is_empty())?;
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
            turns: unique(pieces.iter().map(|piece| piece.turn)),
            is_from_owner: false,
        })
    }

    /// Changes the line that a model named, and no other one.
    fn change(&mut self, id: LineId, new: Line) {
        let is_unwanted = self.past.iter().any(|past| past.until.is_none() && past.line.says_the_same(&new));
        let Some(line) = self.line(id).filter(|_| !is_unwanted) else { return };
        let old = line.clone();
        *line = old.with(&new);
        if new.at > old.at && !old.says_the_same(&new) {
            self.past.push(Past { line: old, until: Some(new.at) });
        }
    }

    /// Adds what a model found without naming a line, unless it is there already.
    fn add_found(&mut self, new: Line) {
        if self.past.iter().any(|past| past.is_found_again(&new)) {
            return;
        }
        let same: Vec<_> = self.lines.iter().filter(|line| line.says_the_same(&new)).collect();
        let likeness = |line: &&&Line| line.likeness(&new);
        let Some(old) = same.iter().max_by_key(likeness) else {
            self.push(new);
            return;
        };
        // When it doesn't say who, and more than one person has this to do, it isn't clear whose it is.
        if !likeness(&old).0 && same.iter().any(|line| line.is_for_somebody_else(old)) {
            self.push(new);
            return;
        }
        let whole = old.with(&new);
        let is_there = |line: &Line| line.id != old.id && line.likeness(&whole).0;
        if !old.is_from_owner && !self.lines.iter().any(is_there) {
            self.lines.iter_mut().filter(|line| line.id == whole.id).for_each(|line| *line = whole.clone());
        }
    }

    /// Makes one line of two that say the same. The owner's one stays, or else the newest. Small models also pair lines
    /// that have little to do with each other, and a double is better than a line that is lost.
    fn join(&mut self, a: Option<LineId>, b: Option<LineId>) {
        let find = |id: Option<LineId>| self.lines.iter().find(|line| Some(line.id) == id);
        let (Some(a), Some(b)) = (find(a), find(b)) else { return };
        let (gone, kept) = if (a.is_from_owner, a.at) > (b.is_from_owner, b.at) { (b, a) } else { (a, b) };
        if a.id == b.id || gone.is_from_owner || !gone.is_about(kept) {
            return;
        }
        let (gone, kept) = (gone.clone(), kept.id);
        self.lines.retain(|line| line.id != gone.id);
        if let Some(kept) = self.line(kept).filter(|line| !line.is_from_owner) {
            *kept = kept.with(&gone);
        }
    }
}

impl Line {
    /// This line after `other` was found too. The newest one counts, and the turns of both support it.
    fn with(&self, other: &Self) -> Self {
        let (older, newer) = if self.at < other.at { (self, other) } else { (other, self) };
        let mut turns = newer.turns.clone();
        turns.splice(0..0, older.turns.iter().copied());
        // The same thing, found once without its name or its day. What was said before this line fills in nothing, because
        // people may have dropped it since.
        let fills = self.at <= other.at && self.says_the_same(other);
        let whole = |new: &String, old: &String| if new.is_empty() && fills { old.clone() } else { new.clone() };
        Self {
            id: self.id,
            who: whole(&newer.who, &older.who),
            when: whole(&newer.when, &older.when),
            turns: unique(turns.into_iter()),
            ..newer.clone()
        }
    }

    fn likeness(&self, other: &Self) -> (bool, usize) {
        likeness(&self.to_string(), &other.to_string())
    }

    fn is_for_somebody_else(&self, other: &Self) -> bool {
        !self.who.is_empty() && !other.who.is_empty() && !says_the_same(&self.who, &other.who)
    }

    fn says_the_same(&self, other: &Self) -> bool {
        let fits = self.when.is_empty() || other.when.is_empty() || says_the_same(&self.when, &other.when);
        let is_same = says_the_same(&self.to_string(), &other.to_string());
        !self.is_for_somebody_else(other) && (is_same || fits && says_the_same(&self.text, &other.text))
    }

    /// Whether both can be about the same thing, in other words.
    fn is_about(&self, other: &Self) -> bool {
        !self.is_for_somebody_else(other) && is_about_the_same(&self.text, &other.text)
    }
}

impl Past {
    /// Whether `new` only finds this line again.
    fn is_found_again(&self, new: &Line) -> bool {
        let is_before = self.until.is_none_or(|until| new.at <= until);
        // In other words, it has to come from the same words. People also say several things in one turn.
        let is_from_same_turn = self.line.turns.iter().any(|turn| new.turns.contains(turn)) && new.at <= self.line.at;
        is_before && self.line.says_the_same(new)
            || self.line.kind == new.kind && is_from_same_turn && self.line.is_about(new)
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

/// The line that a model means by "N3".
fn number(text: &str) -> Option<LineId> {
    Some(LineId(text.strip_prefix('N')?.parse::<u32>().ok()?.checked_sub(1)?))
}

fn unique(turns: impl Iterator<Item = TurnId>) -> Vec<TurnId> {
    let mut unique = Vec::new();
    for turn in turns {
        if !unique.contains(&turn) {
            unique.push(turn);
        }
    }
    unique
}

/// An object with exactly these fields. Cloud models want it this strict.
pub(crate) fn object(fields: Value) -> Value {
    let names: Vec<_> = fields.as_object().into_iter().flat_map(|fields| fields.keys()).collect();
    json!({ "type": "object", "properties": fields, "required": names, "additionalProperties": false })
}

pub(crate) fn array(items: Value) -> Value {
    json!({ "type": "array", "items": items })
}
