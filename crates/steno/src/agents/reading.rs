//! What an agent gets to see. For Steno it is a cloud model, so every text goes through the owner's rules on private details.
use super::Settings;
use crate::{
    calls::{self, Page, Paper, Sheet, Written},
    engine::Log,
};
use jiff::tz::TimeZone;
use serde_json::json;
use std::{
    collections::HashMap,
    fmt,
    sync::mpsc::{Sender, channel},
    time::Duration,
};
use steno_core::transcript::Turn;
use steno_mcp::{Answer, Ask, LONGEST_DOCUMENT};
use steno_redact::{Kind, Redactor, Session};
use steno_store::{Call, CallId, CallState, Error, NoteLine, Store};

/// How many bytes of text one answer has.
const PART: usize = 20_000;
/// How many Calls one answer has.
const CALLS: usize = 20;
/// Far more than anybody needs for a name.
const LONGEST_NAME: usize = 200;
/// The Engine of Calls answers at once, unless the disk is slow.
const PATIENCE: Duration = Duration::from_secs(10);
const NOT_OURS: &str = "Steno never gave this \"from\". Leave it out to begin at the beginning.";

pub struct Reading {
    store: Store,
    calls: Sender<calls::Input>,
    log: Log,
    /// The kinds of details that it hides, and the countries that these come from.
    rules: Option<(Vec<Kind>, Vec<String>, Redactor)>,
    sessions: HashMap<CallId, Session>,
}

/// How far an agent has read a transcript: for each Source the next turn, and the next byte of it. A turn can be finished
/// after a later one of somebody else, so a moment wouldn't do.
#[derive(Default)]
struct Place(Vec<(u32, u32, usize)>);

impl Reading {
    pub fn new(store: Store, calls: Sender<calls::Input>, log: Log) -> Self {
        Self { store, calls, log, rules: None, sessions: HashMap::new() }
    }

    /// `is_still` says whether these settings count when something is about to be kept.
    pub fn answer(&mut self, ask: Ask, settings: &Settings, is_still: impl Fn() -> bool) -> Answer {
        let Settings { hides, countries, gone, .. } = settings;
        if !self.rules.as_ref().is_some_and(|(kinds, places, _)| (kinds, places) == (hides, countries)) {
            self.rules = Some((hides.clone(), countries.clone(), calls::redactor(hides, countries)));
            self.sessions.clear();
        }
        self.sessions.retain(|call, _| !gone.contains(call));
        match ask {
            Ask::ListCalls { from } => self.list(from, gone),
            Ask::Read { call, what, from } => self.read(CallId(call), &what, from, gone),
            Ask::AddDocument { call, name, text } => self.add(CallId(call), &name, &text, gone, is_still),
        }
    }

    fn list(&mut self, from: Option<String>, gone: &[CallId]) -> Answer {
        let after = from.map(|from| from.parse()).transpose().map_err(|_| NOT_OURS)?;
        let calls = self.store.calls().map_err(|error| self.failed(&error))?;
        let mut calls: Vec<Call> = calls.into_iter().filter(|call| !gone.contains(&call.id)).collect();
        if let Some(after) = after {
            let place = calls.iter().position(|call| call.id == CallId(after)).ok_or(NOT_OURS)?;
            calls.drain(..=place);
        }
        let last = calls.get(CALLS - 1).filter(|_| calls.len() > CALLS).map(|call| more(&call.id.0.to_string()));
        calls.truncate(CALLS);
        let mut shown = Vec::new();
        for call in calls {
            // It can be deleted since.
            let Ok((page, is_running)) = self.open(call.id, gone) else { continue };
            let session = self.session(&page);
            let began = jiff::Timestamp::try_from(page.started_at).unwrap_or_default();
            let began = began.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string();
            let mut people: Vec<String> = Vec::new();
            for name in page.people.iter().map(|who| session.hide(&page.name(*who))) {
                if !people.contains(&name) {
                    people.push(name);
                }
            }
            let mut names = |is_board: bool| -> Vec<String> {
                let papers = page.papers.iter().filter(|paper| paper.sheet.board().is_some() == is_board);
                papers.map(|paper| name_of(paper, session)).collect()
            };
            let (documents, whiteboards) = (names(false), names(true));
            shown.push(json!({
                "call": page.id.0,
                "title": session.hide(&page.title),
                "began": session.hide(&began),
                "minutes": (calls::time(page.end()).as_secs() + 30) / 60,
                "still_runs": is_running,
                "people": people,
                "has_notes": !notes(&page).is_empty(),
                "documents": documents,
                "whiteboards": whiteboards,
            }));
        }
        let shown = serde_json::to_string_pretty(&shown).expect("text is always JSON");
        Ok(std::iter::once(shown).chain(last).collect())
    }

    fn read(&mut self, call: CallId, what: &str, from: Option<String>, gone: &[CallId]) -> Answer {
        let (page, is_running) = self.open(call, gone)?;
        let session = self.session(&page);
        if what == "transcript" {
            let place = Place::read(&from.unwrap_or_default()).ok_or(NOT_OURS)?;
            return Ok(transcript(&page, place, session, is_running));
        }
        // Only by the name that this agent was told. Whoever tries real names would hear which one is there.
        let paper = page.papers.iter().find(|paper| name_of(paper, session) == what);
        // All of it is hidden before it is cut, because nobody recognises the half of a card number.
        let text = match paper {
            _ if what == "notes" => session.hide(&notes(&page)),
            Some(Paper { written: Some(Written { text: Some(text), .. }), .. }) => text.clone(),
            Some(Paper { sheet: Sheet::Document(draft), hidden, .. }) => {
                calls::hide_all(session, &draft.text(), hidden)
            }
            Some(Paper { sheet: Sheet::Board(board), hidden, .. }) => calls::hide_all(session, &board.text(), hidden),
            None => return Err(format!("Call {} has nothing with that name. list_calls gives the names.", call.0)),
        };
        let from = from.map_or(Ok(0), |from| from.parse()).map_err(|_| NOT_OURS)?;
        let rest = text.get(from..).ok_or(NOT_OURS)?;
        let end = cut(rest, PART);
        let after = match () {
            () if end < rest.len() => more(&(from + end).to_string()),
            () if text.trim().is_empty() => "There is nothing in it yet.".into(),
            () => END.into(),
        };
        Ok(vec![rest[..end].into(), after])
    }

    fn add(&mut self, call: CallId, name: &str, text: &str, gone: &[CallId], is_still: impl Fn() -> bool) -> Answer {
        let (page, _) = self.open(call, gone)?;
        if name.trim().is_empty() || text.trim().is_empty() {
            return Err("A document needs a name and a text.".into());
        }
        if name.len() > LONGEST_NAME || text.len() > LONGEST_DOCUMENT {
            return Err(format!("A name has at most {LONGEST_NAME} bytes, and a text {LONGEST_DOCUMENT}."));
        }
        let session = self.session(&page);
        // The agent only knows these as stand-ins, and that stays so when it reads the document later.
        let hidden = session.details_in(&format!("{name}\n{text}"));
        let taken: Vec<_> = page.papers.iter().map(|paper| name_of(paper, session)).collect();
        let plain = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let known_as =
            calls::free_name(plain.trim_end_matches(".md"), ".md", |name| taken.iter().any(|there| there == name));
        let written = Written { name: known_as.clone(), text: Some(text.into()) };
        let (name, text) = (session.restore(name), session.restore(text));
        let (answer, answered) = channel();
        if !is_still() {
            return Err("Steno has other settings now. Ask once more.".into());
        }
        let _ = self.calls.send(calls::Input::Document { call, name, text, hidden, written, answer });
        let busy = |_| "Steno is busy. Look in list_calls whether the document is there.".to_owned();
        answered.recv_timeout(PATIENCE).map_err(busy)??;
        Ok(vec![format!("The owner sees it in Steno now. For read, its name is \"{known_as}\".")])
    }

    /// The Call as the store has it, and whether it still runs.
    fn open(&self, call: CallId, gone: &[CallId]) -> Result<(Page, bool), String> {
        let nothing = || format!("There is no Call {}.", call.0);
        if gone.contains(&call) {
            return Err(nothing());
        }
        let read = || Ok((calls::load(&self.store, call)?, self.store.call(call)?.state == CallState::Running));
        read().map_err(|error| if matches!(error, Error::NotFound) { nothing() } else { self.failed(&error) })
    }

    fn failed(&self, error: &Error) -> String {
        self.log.write(&format!("an agent gets no answer: {error}"));
        "Steno can't read that now.".into()
    }

    /// The stand-ins of this Call. All of it is read in the same order first. So a stand-in stands for the same thing after a
    /// new start of Steno, and a name that is only recognised at the end is hidden at the beginning too.
    fn session(&mut self, page: &Page) -> &mut Session {
        let (.., redactor) = self.rules.as_ref().expect("every answer begins with them");
        let is_new = !self.sessions.contains_key(&page.id);
        let session = self.sessions.entry(page.id).or_insert_with(|| redactor.session());
        calls::insist_on_names(session, page);
        let hidden = |paper: &Paper| paper.hidden.clone();
        page.papers.iter().flat_map(hidden).for_each(|(kind, detail)| session.insist(&detail, kind));
        if is_new {
            session.hide(&page.title);
            page.turns().into_iter().for_each(|turn| drop(session.hide(&said(page, turn))));
        }
        session
    }
}

/// What agents know it by.
fn name_of(paper: &Paper, session: &mut Session) -> String {
    match &paper.written {
        Some(written) => written.name.clone(),
        None => calls::hide_all(session, &paper.name, &paper.hidden),
    }
}

fn said(page: &Page, turn: &Turn) -> String {
    format!("{}: {}", page.name(turn.speaker), page.cleaned.get(&turn.id).unwrap_or(&turn.text))
}

fn transcript(page: &Page, mut place: Place, session: &mut Session, is_running: bool) -> Vec<String> {
    let (mut text, mut has_more) = (String::new(), false);
    for turn in page.turns() {
        let Some(from) = place.of(turn) else { continue };
        let seconds = calls::time(turn.start).as_secs();
        let moment = format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60);
        let line = format!("[{moment}] {}\n", session.hide(&said(page, turn)));
        // It can be cleaned since the first part of it was read.
        let rest = line.get(from..).unwrap_or_default();
        has_more = text.len() + rest.len() > PART;
        if has_more && !text.is_empty() {
            break;
        }
        let end = cut(rest, PART);
        text += &rest[..end];
        place.set(turn, (end < rest.len()).then_some(from + end));
        if has_more {
            break;
        }
    }
    if text.is_empty() {
        text = "Nothing more was said.".into();
    }
    let after = match () {
        () if has_more => more(&place.to_string()),
        () if is_running => {
            format!(
                "This is all so far, and the Call still runs. Ask with from \"{place}\" for what is said after this."
            )
        }
        () => END.into(),
    };
    vec![text, after]
}

const END: &str = "This is the end.";

fn more(from: &str) -> String {
    format!("There is more. Go on with from \"{from}\".")
}

fn notes(page: &Page) -> String {
    let notes = calls::notes_text(&page.notes);
    let list = |title: &str, lines: Vec<NoteLine>| {
        let lines: String = lines.iter().map(|line| format!("- {}\n", line.text)).collect();
        if lines.is_empty() { lines } else { format!("{title}\n{lines}") }
    };
    let parts = [
        notes.summary,
        list("Decisions", notes.decisions),
        list("To-dos", notes.todos),
        list("Open questions", notes.questions),
    ];
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Where to end a part of at most this many bytes: after a line or a word, and never inside a stand-in.
fn cut(text: &str, most: usize) -> usize {
    if text.len() <= most {
        return text.len();
    }
    let part = &text[..text.floor_char_boundary(most)];
    let end = part.rfind('\n').or_else(|| part.rfind(' ')).map_or(part.len(), |at| at + 1);
    let open = part[..end].rfind('[').filter(|open| *open > 0 && !part[*open..end].contains(']'));
    open.unwrap_or(end)
}

impl Place {
    fn read(from: &str) -> Option<Self> {
        let place = |part: &str| {
            let mut numbers = part.splitn(3, '.');
            Some((numbers.next()?.parse().ok()?, numbers.next()?.parse().ok()?, numbers.next()?.parse().ok()?))
        };
        from.split_whitespace().map(place).collect::<Option<_>>().map(Self)
    }

    /// The first byte of this turn that isn't read yet. `None` when all of it is.
    fn of(&self, turn: &Turn) -> Option<usize> {
        let there = self.0.iter().find(|(source, ..)| *source == turn.id.source.0);
        let (_, next, byte) = there.copied().unwrap_or_default();
        (turn.id.number >= next).then_some(if turn.id.number == next { byte } else { 0 })
    }

    /// This turn is read, or a part of it until this byte.
    fn set(&mut self, turn: &Turn, byte: Option<usize>) {
        let (source, number) = (turn.id.source.0, turn.id.number);
        self.0.retain(|(other, ..)| *other != source);
        self.0.push(byte.map_or((source, number + 1, 0), |byte| (source, number, byte)));
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let parts: Vec<_> = self.0.iter().map(|(source, turn, byte)| format!("{source}.{turn}.{byte}")).collect();
        f.write_str(&parts.join(" "))
    }
}
