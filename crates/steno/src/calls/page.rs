//! A Call as its window shows it. The Engine and the window each have one, and both change it with the same [`Change`]s.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::SystemTime};
use steno_board::Step;
use steno_core::{
    call::Status,
    transcript::{SourceId, SpeakerId, Transcript, Turn, TurnChange, TurnId, Update},
};
use steno_notes::{Call, Draft, Notes, Request, Sketch};
use steno_redact::Kind;
use steno_store::{CallId, Gap, Source, Speakers};

#[derive(Clone, Debug)]
pub struct Page {
    pub id: CallId,
    pub title: String,
    pub started_at: SystemTime,
    pub sources: Vec<Source>,
    pub transcripts: BTreeMap<SourceId, Transcript>,
    pub cleaned: BTreeMap<TurnId, String>,
    pub speakers: Speakers,
    pub gaps: Vec<Gap>,
    pub notes: Notes,
    pub papers: Vec<Paper>,
    /// `None` when there is nothing left to do.
    pub status: Option<Status>,
    /// Everything else is done, and the Notes come once there is a model for them.
    pub wants_notes: bool,
    /// The disk didn't take the last change yet.
    pub is_late: bool,
    /// Everybody who said something, in the order in which they came.
    pub people: Vec<SpeakerId>,
}

/// An Artifact: a document or a whiteboard that the owner asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Paper {
    /// Its file name, such as "a mail to Sam.md".
    pub name: String,
    pub sheet: Sheet,
    /// The private details that a model only knows as stand-ins. They stay that in every later question.
    pub hidden: Vec<(Kind, String)>,
    pub work: Work,
    /// How many changes of the owner are on it, for a window that already shows more.
    pub steps: u64,
    /// An agent of the owner wrote it, so no model of Steno works on it.
    pub written: Option<Written>,
    /// What agents wrote on a board: for each thing their own words, and the same with the real details. They get their own back
    /// for as long as nobody changed that, as with a document.
    pub own: BTreeMap<String, [String; 2]>,
}

impl Paper {
    /// The owner has this document in an editor, see [`Draft::type_in`].
    pub fn type_in(&mut self, text: Option<&str>) {
        let Sheet::Document(draft) = &mut self.sheet else { return };
        let before = draft.settled();
        draft.type_in(text);
        if draft.settled() != before {
            self.written.iter_mut().for_each(|written| written.text = None);
        }
    }

    /// Nobody is in an editor any more.
    pub fn end_typing(&mut self) {
        match &mut self.sheet {
            Sheet::Document(_) => self.type_in(None),
            Sheet::Board(board) => {
                board.edit(&Step::default());
                board.hold(&[]);
            }
        }
    }
}

/// A document in the words of the agent that wrote it. It only ever gets these back. In a text with the real details, it
/// could try names until one of them comes back as the stand-in that it wants to know about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Written {
    pub name: String,
    /// `None` once the owner changed the document.
    pub text: Option<String>,
}

/// What is on a paper.
#[derive(Clone, Debug, PartialEq)]
pub enum Sheet {
    Document(Draft),
    Board(Box<Sketch>),
}

impl Sheet {
    /// The content of its file.
    pub fn text(&self) -> String {
        match self {
            Self::Document(draft) => draft.text(),
            Self::Board(board) => board.board().drawing().file(),
        }
    }

    pub fn board(&self) -> Option<&Sketch> {
        match self {
            Self::Document(_) => None,
            Self::Board(board) => Some(board),
        }
    }

    pub fn read_again(&mut self) {
        match self {
            Self::Document(draft) => draft.read_again(),
            Self::Board(board) => board.read_again(),
        }
    }

    pub fn next(&self, call: &Call, notes: &Notes) -> Option<Request> {
        match self {
            Self::Document(draft) => draft.next(call, notes),
            Self::Board(board) => board.next(call, notes),
        }
    }

    pub fn take(&mut self, request: &Request, answer: &str, is_cut_off: bool) -> steno_notes::Result<()> {
        match self {
            Self::Document(draft) => draft.take(request, answer, is_cut_off),
            Self::Board(board) => board.take(request, answer).map(drop),
        }
    }
}

/// How far a model is with a paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Waits,
    Runs,
    Done,
    Failed,
}

#[derive(Clone, Debug)]
pub enum Change {
    Opened(Box<Page>),
    Heard(SourceId, Update),
    Cleaned(TurnId, String),
    Speakers(Speakers),
    Gap(Gap),
    Notes(Box<Notes>),
    /// This one is new, or another version of the one with the same name.
    Paper(Box<Paper>),
    /// The owner deleted this one.
    NoPaper(Box<Paper>),
    /// An agent did this on the board with this name, and the owner can take it back.
    Drawn(String, Box<Step>),
    Title(String),
    Status(Option<Status>),
    Late(bool),
    WantsNotes(bool),
}

impl Page {
    pub fn apply(&mut self, change: Change) {
        match change {
            Change::Opened(page) => *self = *page,
            Change::Heard(source, update) => {
                for change in &update.changes {
                    if let TurnChange::Started(Turn { speaker, .. }) = change {
                        self.meet(*speaker);
                    }
                }
                self.transcripts.entry(source).or_default().apply(update);
            }
            Change::Cleaned(turn, text) => drop(self.cleaned.insert(turn, text)),
            Change::Speakers(speakers) => self.speakers = speakers,
            Change::Gap(gap) => {
                let place = self.gaps.partition_point(|there| there.gap.start <= gap.gap.start);
                self.gaps.insert(place, gap);
            }
            Change::Notes(notes) => self.notes = *notes,
            Change::Paper(paper) => match self.papers.iter_mut().find(|there| there.name == paper.name) {
                Some(there) => *there = *paper,
                None => self.papers.push(*paper),
            },
            Change::NoPaper(paper) => self.papers.retain(|there| there.name != paper.name),
            // The board itself comes right after it.
            Change::Drawn(..) => {}
            Change::Title(title) => self.title = title,
            Change::Status(status) => self.status = status,
            Change::Late(is_late) => self.is_late = is_late,
            Change::WantsNotes(wants_notes) => self.wants_notes = wants_notes,
        }
    }

    pub fn meet(&mut self, speaker: SpeakerId) {
        if !speaker.is_open() && !self.people.contains(&speaker) {
            self.people.push(speaker);
        }
    }

    /// A turn that is finished, or still grows.
    pub fn turn(&self, id: TurnId) -> Option<&Turn> {
        let there = self.transcripts.get(&id.source)?;
        let finished = there.turns.binary_search_by_key(&id.number, |turn| turn.id.number);
        finished.ok().map(|at| &there.turns[at]).or(there.growing.as_ref().filter(|turn| turn.id == id))
    }

    pub fn source(&self, id: SourceId) -> Option<&Source> {
        self.sources.iter().find(|source| source.id == id)
    }

    pub fn is_alone(&self, source: &Source) -> bool {
        source.is_alone(&self.sources)
    }

    /// See [`Speakers::shown`].
    pub fn name(&self, speaker: SpeakerId) -> String {
        self.speakers.shown(speaker, &self.sources)
    }

    /// The finished turns of everybody, in the order in which they began.
    pub fn turns(&self) -> Vec<&Turn> {
        steno_core::transcript::in_order(self.transcripts.values())
    }

    /// The moment of the last word.
    pub fn end(&self) -> u64 {
        let last =
            |transcript: &Transcript| transcript.growing.as_ref().or(transcript.turns.last()).map(|turn| turn.end);
        self.transcripts.values().filter_map(last).max().unwrap_or(0)
    }
}
