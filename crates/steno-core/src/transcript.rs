//! What speech models hear, and the turns it becomes. Every moment and length of time is a whole number of samples at
//! [`SAMPLE_RATE`](crate::SAMPLE_RATE), and moments count from the start of the recording.

use serde::{Deserialize, Serialize};

/// A word or a part of one, as the words model gives it. A space or "▁" at the start begins a new word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub text: String,
    pub start: u64,
    pub end: u64,
}

/// Somebody's voice during some time. A model that gives a score for every 10 ms makes one of these per score, and a
/// model that only says who talked from when to when makes one per stretch, with level 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    /// The model's own number for this person, below [`MOST_VOICES`](crate::turns::MOST_VOICES). Higher ones are ignored.
    /// It only means something until the model restarts, so it isn't a [`SpeakerId`].
    pub voice: u32,
    pub start: u64,
    pub end: u64,
    /// How sure the model is that they talk, from 0 to 1.
    pub level: f32,
}

/// One audio stream in a Call, such as the mic or one app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SourceId(pub u32);

/// A Speaker, counted from 0 in the order in which their Source first heard them say something. Names live beside the
/// transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SpeakerId {
    pub source: SourceId,
    pub number: u32,
}

impl SpeakerId {
    /// The number of a Speaker who isn't known: several people can have said this, and nothing told them apart.
    pub const OPEN: u32 = u32::MAX;

    pub fn is_open(self) -> bool {
        self.number == Self::OPEN
    }
}

/// A turn, for the Cleaned Transcript and Notes to point to. It never changes, and says nothing about the turn's place in
/// a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TurnId {
    pub source: SourceId,
    pub number: u32,
}

/// What one Speaker said until somebody else in the same Source spoke, or until a silence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    pub id: TurnId,
    pub speaker: SpeakerId,
    pub start: u64,
    pub end: u64,
    pub text: String,
}

/// What happened to a turn. It holds only what is new, because one turn can go on for hours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnChange {
    Started(Turn),
    /// `text` comes right after what was there, and starts with a space.
    Grew {
        id: TurnId,
        end: u64,
        text: String,
    },
    /// It will not change any more.
    Finished(TurnId),
}

/// What changed in the transcript of one Source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Update {
    pub changes: Vec<TurnChange>,
    /// Replaces the earlier pending text.
    pub pending: String,
    /// Where to go on after a crash. Save it in one step with the changes.
    pub resume_from: Checkpoint,
}

/// Where to hear a recording again from after a crash, for [`Turns::resume`](crate::turns::Turns::resume).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    /// Here the words model started afresh.
    pub moment: u64,
    /// How many of the words since then are in a turn already. Times can't tell, because words overlap.
    pub words: u64,
}

/// The Raw Transcript of one Source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcript {
    /// The finished turns.
    pub turns: Vec<Turn>,
    /// The last turn, while it can still grow.
    pub growing: Option<Turn>,
    /// Words that are heard but can still change, or whose Speaker isn't known yet. Shown in grey.
    pub pending: String,
}

impl Transcript {
    /// Adds what changed. Every update of the Source has to be applied, in order.
    pub fn apply(&mut self, update: Update) {
        for change in update.changes {
            match change {
                TurnChange::Started(turn) => self.growing = Some(turn),
                TurnChange::Grew { end, text, .. } => {
                    if let Some(turn) = &mut self.growing {
                        turn.text += &text;
                        turn.end = end;
                    }
                }
                TurnChange::Finished(_) => self.turns.extend(self.growing.take()),
            }
        }
        self.pending = update.pending;
    }
}

/// The transcript of a whole Call: the finished turns of all its Sources, in the order in which they start.
pub fn in_order<'a>(sources: impl IntoIterator<Item = &'a Transcript>) -> Vec<&'a Turn> {
    let mut turns: Vec<&Turn> = sources.into_iter().flat_map(|source| &source.turns).collect();
    turns.sort_by_key(|turn| (turn.start, turn.id));
    turns
}
