//! A Call as its window shows it. The Engine and the window each have one, and both change it with the same [`Change`]s.
use std::{collections::BTreeMap, time::SystemTime};
use steno_core::{
    call::Status,
    transcript::{SourceId, SpeakerId, Transcript, Turn, TurnChange, TurnId, Update},
};
use steno_notes::{Draft, Notes};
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
    /// Everybody who said something, in the order in which they came. It numbers those without a name.
    pub people: Vec<SpeakerId>,
}

/// An Artifact: a document that the owner asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Paper {
    /// Its file name, such as "a mail to Sam.md".
    pub name: String,
    pub draft: Draft,
    pub work: Work,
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
    Paper(Paper),
    Title(String),
    Status(Option<Status>),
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
                Some(there) => *there = paper,
                None => self.papers.push(paper),
            },
            Change::Title(title) => self.title = title,
            Change::Status(status) => self.status = status,
        }
    }

    pub fn meet(&mut self, speaker: SpeakerId) {
        if !self.people.contains(&speaker) {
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

    /// Whether everything in this Source is one person: the owner beside an app, or somebody with sound of their own.
    pub fn is_alone(&self, source: &Source) -> bool {
        !source.is_steady || source.is_owner && self.sources.len() > 1
    }

    /// The name that the owner gave, or else "You" or something like "Speaker 2".
    pub fn name(&self, speaker: SpeakerId) -> String {
        if let Some(name) = self.speakers.name(speaker) {
            return name.into();
        }
        let person = self.speakers.person(speaker);
        let is_owner = |id| self.source(id).is_some_and(|source| source.is_owner && self.is_alone(source));
        if is_owner(person.source) {
            return "You".into();
        }
        let mut people: Vec<_> = self.people.iter().map(|speaker| self.speakers.person(*speaker)).collect();
        people.retain(|person| !is_owner(person.source));
        let mut seen = Vec::new();
        people.retain(|person| {
            !seen.contains(person) && {
                seen.push(*person);
                true
            }
        });
        let place = people.iter().position(|other| *other == person).unwrap_or(people.len());
        format!("Speaker {}", place + 1)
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
