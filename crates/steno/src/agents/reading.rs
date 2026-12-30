//! What an agent gets to see. For Steno it is a cloud model, so every text goes through the owner's rules on private details.
use super::Settings;
use crate::{
    calls::{self, Drawn, NotDrawn, Page, Paper, Sheet, Written},
    engine::Log,
    picture,
};
use base64::{Engine, prelude::BASE64_STANDARD};
use jiff::tz::TimeZone;
use serde_json::json;
use std::{
    collections::HashMap,
    fmt,
    sync::mpsc::{Sender, channel},
    thread,
    time::Duration,
};
use steno_board::{Agent, Board};
use steno_core::transcript::Turn;
use steno_mcp::{Answer, Ask, LONGEST_DOCUMENT, Part};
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
/// Models look at no more pixels than this on the longest side.
const LONGEST_PICTURE: f64 = 1_568.;
/// How often a change is worked out again, and how long the board gets for that.
const TRIES: usize = 5;
const A_MOMENT: Duration = Duration::from_millis(20);
const NO_BOARD: &str = "This Call has no whiteboard with that name. list_calls gives the names.";
const NOT_OURS: &str = "Steno never gave this \"from\". Leave it out to begin at the beginning.";

type Texts = Result<Vec<String>, String>;

pub struct Reading {
    store: Store,
    calls: Sender<calls::Input>,
    log: Log,
    /// The kinds of details that it hides, and the countries that these come from.
    rules: Option<(Vec<Kind>, Vec<String>, Redactor)>,
    /// Each with how many of its stand-ins the store has.
    sessions: HashMap<CallId, (Session, usize)>,
}

/// How far an agent has read a transcript: for each Source the next turn, and the next byte of it. A turn can be finished
/// after a later one of somebody else, so a moment wouldn't do.
#[derive(Default)]
struct Place(Vec<(u32, u32, usize)>);

impl Reading {
    pub fn new(store: Store, calls: Sender<calls::Input>, log: Log) -> Self {
        Self { store, calls, log, rules: None, sessions: HashMap::new() }
    }

    /// `is_still` says whether these settings still count.
    pub fn answer(
        &mut self,
        ask: Ask,
        settings: &Settings,
        is_still: impl Fn() -> bool + Clone + Send + 'static,
    ) -> Answer {
        let Settings { hides, countries, gone, .. } = settings;
        if !self.rules.as_ref().is_some_and(|(kinds, places, _)| (kinds, places) == (hides, countries)) {
            self.rules = Some((hides.clone(), countries.clone(), calls::redactor(hides, countries)));
            self.sessions.clear();
        }
        self.sessions.retain(|call, _| !gone.contains(call));
        let texts = match ask {
            Ask::ListCalls { from } => self.list(from, gone),
            Ask::Read { call, what, from } => self.read(CallId(call), &what, from, gone),
            Ask::AddDocument { call, name, text } => self.add(CallId(call), &name, &text, gone, Box::new(is_still)),
            Ask::ChangeBoard { call, board, boxes, arrows, remove } => {
                let change = json!({ "boxes": boxes, "arrows": arrows, "remove": remove });
                self.change(CallId(call), &board, change, gone, is_still)
            }
            Ask::LookAtBoard { call, board } => return self.look(CallId(call), &board, gone),
        };
        texts.map(|texts| texts.into_iter().map(Part::from).collect())
    }

    fn list(&mut self, from: Option<String>, gone: &[CallId]) -> Texts {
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
            let Ok((page, state)) = self.open(call.id, gone) else { continue };
            let Ok(session) = self.session(&page) else { continue };
            let began = jiff::Timestamp::try_from(page.started_at).unwrap_or_default();
            let began = began.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string();
            let mut people: Vec<String> = Vec::new();
            for name in page.people.iter().map(|who| session.hide(&page.name(*who))) {
                if !people.contains(&name) {
                    people.push(name);
                }
            }
            let names = page.papers.iter().zip(names(&page, session));
            let (whiteboards, documents): (Vec<_>, Vec<_>) =
                names.partition(|(paper, _)| paper.sheet.board().is_some());
            let [documents, whiteboards] =
                [documents, whiteboards].map(|all| all.into_iter().map(|(_, name)| name).collect::<Vec<_>>());
            let one = json!({
                "call": page.id.0,
                "title": session.hide(&page.title),
                "began": session.hide(&began),
                "minutes": (calls::time(page.end()).as_secs() + 30) / 60,
                "state": match state {
                    CallState::Running => "still runs",
                    CallState::Stopped(_) => "over, and its last words are still being written down",
                    CallState::Complete(_) => "complete",
                },
                "people": people,
                "has_notes": !notes(&page).is_empty(),
                "documents": documents,
                "whiteboards": whiteboards,
            });
            if self.keep(call.id).is_ok() {
                shown.push(one);
            }
        }
        let shown = serde_json::to_string_pretty(&shown).expect("text is always JSON");
        Ok(std::iter::once(shown).chain(last).collect())
    }

    fn read(&mut self, call: CallId, what: &str, from: Option<String>, gone: &[CallId]) -> Texts {
        let (page, state) = self.open(call, gone)?;
        let session = self.session(&page)?;
        if what == "transcript" {
            let place = Place::read(&from.unwrap_or_default()).ok_or(NOT_OURS)?;
            let text = transcript(&page, place, session, state);
            return self.keep(call).map(|()| text);
        }
        // Only by the name that this agent was told. Whoever tries real names would hear which one is there.
        let place = names(&page, session).iter().position(|name| name == what);
        let paper = place.map(|at| &page.papers[at]);
        // All of it is hidden before it is cut, because nobody recognises the half of a card number.
        let text = match paper {
            _ if what == "notes" => session.hide(&notes(&page)),
            Some(Paper { written: Some(Written { text: Some(text), .. }), .. }) => text.clone(),
            Some(Paper { sheet: Sheet::Document(draft), hidden, .. }) => {
                calls::hide_all(session, &draft.settled(), hidden)
            }
            Some(paper) => seen(paper, session).ok_or(NO_BOARD)?.read(),
            None => return Err(format!("Call {} has nothing with that name. list_calls gives the names.", call.0)),
        };
        self.keep(call)?;
        let from = from.map_or(Ok(0), |from| from.parse()).map_err(|_| NOT_OURS)?;
        let rest = text.get(from..).ok_or(NOT_OURS)?;
        let end = cut(rest, PART);
        let after = match () {
            () if end < rest.len() => more(&(from + end).to_string()),
            () if text.trim().is_empty() => "There is nothing in it yet.".into(),
            () if !matches!(state, CallState::Complete(_)) => {
                "This is all so far. The Call isn't complete yet, so it can still change.".into()
            }
            () => END.into(),
        };
        Ok(vec![rest[..end].into(), after])
    }

    fn add(
        &mut self,
        call: CallId,
        name: &str,
        text: &str,
        gone: &[CallId],
        is_still: Box<dyn Fn() -> bool + Send>,
    ) -> Texts {
        let (page, _) = self.open(call, gone)?;
        if name.trim().is_empty() || text.trim().is_empty() {
            return Err("A document needs a name and a text.".into());
        }
        if name.len() > LONGEST_NAME || text.len() > LONGEST_DOCUMENT {
            return Err(format!("A name has at most {LONGEST_NAME} bytes, and a text {LONGEST_DOCUMENT}."));
        }
        let session = self.session(&page)?;
        // The agent only knows these as stand-ins, and that stays so when it reads the document later.
        let mut hidden = session.details_in(text);
        let in_name = session.details_in(name).into_iter().filter(|detail| !hidden.contains(detail));
        hidden.extend(in_name.collect::<Vec<_>>());
        let taken = names(&page, session);
        let plain = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let known_as =
            calls::free_name(plain.trim_end_matches(".md"), ".md", |name| taken.iter().any(|there| there == name));
        let written = Written { name: known_as.clone(), text: Some(text.into()) };
        let (name, text) = (session.restore(name), session.restore(text));
        self.keep(call)?;
        let (answer, answered) = channel();
        let _ = self.calls.send(calls::Input::Document { call, name, text, hidden, written, is_still, answer });
        let busy = |_| "Steno is busy. Look in list_calls whether the document is there.".to_owned();
        answered.recv_timeout(PATIENCE).map_err(busy)??;
        Ok(vec![format!("The owner sees it in Steno now. For read, its name is \"{known_as}\".")])
    }

    /// The board with this name, as the agent knows it.
    fn board<'a>(&mut self, page: &'a Page, name: &str) -> Result<(&'a Paper, Board, &mut Session), String> {
        let session = self.session(page)?;
        let place = names(page, session).iter().position(|other| other == name);
        let paper = place.map(|at| &page.papers[at]).ok_or(NO_BOARD)?;
        let board = seen(paper, session).ok_or(NO_BOARD)?;
        Ok((paper, board, session))
    }

    fn change(
        &mut self,
        call: CallId,
        name: &str,
        change: serde_json::Value,
        gone: &[CallId],
        is_still: impl Fn() -> bool + Clone + Send + 'static,
    ) -> Texts {
        if change.to_string().len() > LONGEST_DOCUMENT {
            return Err(format!("One change has at most {LONGEST_DOCUMENT} bytes. Use more of them."));
        }
        let change: steno_board::Change =
            serde_json::from_value(change).map_err(|error| format!("That is no change of a board: {error}."))?;
        // When somebody changed the board meanwhile, it is worked out again on the new one. So the agent hears what came of it.
        // Its names stay about the first one.
        let mut seen: Option<Board> = None;
        for _ in 0..TRIES {
            let (page, _) = self.open(call, gone)?;
            let (paper, before, session) = self.board(&page, name)?;
            // On the copy that the agent sees, so all that it hears is about its own words and about stand-ins.
            let mut after = before.clone();
            let outcome = match &seen {
                None => after.change(Agent::Asked, change.clone()),
                Some(seen) => after.change_since(seen, change.clone()).map_err(|touched| {
                    let touched = touched.join(". ");
                    format!(
                        "Somebody changed this board just now, so nothing was done. {touched}. Read it and try again."
                    )
                })?,
            };
            let words = |board: &Board, id: &str| board.words(id).to_owned();
            let things = after.drawing().things().filter(|thing| thing.holder().is_none());
            let is_new = |id: &String| before.drawing().thing(id).is_none() || words(&before, id) != words(&after, id);
            let written = things.map(|thing| thing.id().to_owned()).filter(is_new);
            let written = written.map(|id| (words(&after, &id), id)).filter(|(own, _)| !own.is_empty());
            let (mut own, mut hidden) = (Vec::new(), Vec::new());
            for (text, id) in written {
                hidden.extend(session.details_in(&text));
                let real = session.restore(&text);
                own.push((id, [text, real]));
            }
            self.keep(call)?;
            if !outcome.step.is_empty() {
                let (answer, answered) = channel();
                let drawn = Drawn { step: outcome.step.into(), revision: before.revision(), own, hidden };
                let (name, is_still) = (paper.name.clone(), Box::new(is_still.clone()));
                let _ = self.calls.send(calls::Input::Drawn { call, name, drawn, is_still, answer });
                let busy = |_| "Steno is busy. Read the board to see whether it changed.".to_owned();
                match answered.recv_timeout(PATIENCE).map_err(busy)? {
                    Ok(()) => {}
                    Err(NotDrawn::Because(why)) => return Err(why),
                    Err(NotDrawn::IsOlder) => {
                        seen.get_or_insert(before);
                        thread::sleep(A_MOMENT);
                        continue;
                    }
                }
            }
            let new = outcome.names.iter().map(|[theirs, name]| format!("{theirs} is {name} now."));
            let refused = outcome.refused.iter().map(|why| format!("Not done: {why}."));
            let of_owner = outcome.of_owner.iter().map(|what| format!("Tell your person: {what}."));
            let lines: Vec<_> = new.chain(refused).chain(of_owner).collect();
            return Ok(vec![if lines.is_empty() { "Done.".into() } else { lines.join("\n") }]);
        }
        Err("Somebody is changing this board right now, so nothing was done. Read it and try again.".into())
    }

    fn look(&mut self, call: CallId, name: &str, gone: &[CallId]) -> Answer {
        let (page, _) = self.open(call, gone)?;
        let (_, board, _) = self.board(&page, name)?;
        self.keep(call)?;
        if board.drawing().is_empty() {
            return Ok(vec!["There is nothing on it yet.".to_owned().into()]);
        }
        let png = picture::png_within(&board.drawing().picture(&[]), 2., LONGEST_PICTURE);
        let png = png.ok_or("Steno can't draw that now.")?;
        Ok(vec![Part::Png { png: BASE64_STANDARD.encode(png) }])
    }

    /// The Call as the store has it.
    fn open(&self, call: CallId, gone: &[CallId]) -> Result<(Page, CallState), String> {
        let nothing = || format!("There is no Call {}.", call.0);
        if gone.contains(&call) {
            return Err(nothing());
        }
        let read = || {
            // What is written down while this reads isn't in it, so the state goes first.
            let state = self.store.call(call)?.state;
            Ok((calls::load(&self.store, call)?, state))
        };
        read().map_err(|error| if matches!(error, Error::NotFound) { nothing() } else { self.failed(&error) })
    }

    fn failed(&self, error: &Error) -> String {
        self.log.write(&format!("an agent gets no answer: {error}"));
        "Steno can't read that now.".into()
    }

    /// The stand-ins of this Call. They go on from those that agents know already. All of the Call is read first, so a name
    /// that is only recognised at the end is hidden at the beginning too.
    fn session(&mut self, page: &Page) -> Result<&mut Session, String> {
        let is_new = !self.sessions.contains_key(&page.id);
        if is_new {
            let kept = self.store.stand_ins(page.id).map_err(|error| self.failed(&error))?;
            let (.., redactor) = self.rules.as_ref().expect("every answer begins with them");
            self.sessions.insert(page.id, (redactor.session_from(kept), 0));
        }
        let (session, _) = self.sessions.get_mut(&page.id).expect("it is there now");
        calls::insist_on_names(session, page);
        let hidden = |paper: &Paper| paper.hidden.clone();
        page.papers.iter().flat_map(hidden).for_each(|(kind, detail)| session.insist(&detail, kind));
        if is_new {
            session.hide(&page.title);
            page.turns().into_iter().for_each(|turn| drop(session.hide(&said(page, turn))));
        }
        Ok(session)
    }

    /// Keeps the stand-ins of this Call before an agent hears them. Without that they could mean something else later.
    fn keep(&mut self, call: CallId) -> Result<(), String> {
        let (session, count) = self.sessions.get_mut(&call).expect("whoever reads it has them");
        let all = session.stand_ins();
        let now = all.len();
        if now == *count {
            return Ok(());
        }
        let kept = self.store.save_stand_ins(call, all).map(|()| *count = now);
        kept.map_err(|error| {
            self.sessions.remove(&call);
            self.failed(&error)
        })
    }
}

/// A board as an agent gets it, to read, to look at and to change: with stand-ins, with its own words where it wrote something,
/// and without the bytes of images. What the owner is still typing isn't in it.
fn seen(paper: &Paper, session: &mut Session) -> Option<Board> {
    let board = paper.sheet.board()?.board();
    // What is only recognised beside something else counts wherever it is.
    let all = calls::hide_all(session, &board.read(), &paper.hidden);
    let mut details = session.details_in(&all);
    details.extend(paper.hidden.iter().cloned());
    Some(board.with_words(|id, words| {
        if let Some([own, _]) = paper.own.get(id).filter(|[_, real]| real == words) {
            return own.clone();
        }
        // A detail can go on in the next line.
        let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
        let shown = calls::hide_all(session, &line, &details);
        if shown == line { words.into() } else { shown }
    }))
}

/// What agents know each document and whiteboard by. Two that look the same to them can have other names for the owner, so the
/// second one gets a number here too.
fn names(page: &Page, session: &mut Session) -> Vec<String> {
    let name = |paper: &Paper| match &paper.written {
        Some(written) => written.name.clone(),
        None => calls::hide_all(session, &paper.name, &paper.hidden),
    };
    let all: Vec<_> = page.papers.iter().map(name).collect();
    let mut names: Vec<String> = Vec::new();
    for name in &all {
        let is_taken = |name: &str| names.iter().chain(&all).any(|other| other == name);
        let (start, end) = name.rsplit_once('.').unwrap_or((name, ""));
        let other = names.contains(name).then(|| calls::free_name(start, &format!(".{end}"), is_taken));
        names.push(other.unwrap_or_else(|| name.clone()));
    }
    names
}

fn said(page: &Page, turn: &Turn) -> String {
    format!("{}: {}", page.name(turn.speaker), page.cleaned.get(&turn.id).unwrap_or(&turn.text))
}

fn transcript(page: &Page, mut place: Place, session: &mut Session, state: CallState) -> Vec<String> {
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
        () => match state {
            CallState::Running => format!(
                "This is all so far, and the Call still runs. Ask with from \"{place}\" for what is said after this."
            ),
            CallState::Stopped(_) => format!(
                "The Call is over, and its last words are still being written down. Ask with from \"{place}\" for those."
            ),
            CallState::Complete(_) => END.into(),
        },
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
