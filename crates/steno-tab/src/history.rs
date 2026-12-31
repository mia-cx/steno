//! What the owner wrote, and which of it the model gets to see as an example.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Time;
use crate::field::{Field, Place};
use crate::text::tail;

/// How much of the line before the cursor is kept with each piece of writing. Somebody else can have written it.
const BEFORE_KEPT: usize = 200;
/// Writing stops counting as one piece after this many seconds without a key.
const IDLE: Time = 2.0;
/// Examples in one prompt, of each sort.
const EXAMPLES: usize = 5;
const DAY: Time = 24.0 * 60.0 * 60.0;

/// Something to learn from. The app stores it, so that everything learned can be rebuilt after the owner deletes some.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Learned {
    Wrote(Episode),
    /// What happened to a suggestion.
    Suggestion(Passage),
}

impl Learned {
    /// Writing from before Steno was there, as far as Tab keeps such things: what the owner typed in one field, or a
    /// suggestion that they accepted. Each part is all that stood before a text, the text itself, and when it came in.
    pub fn from_before(is_typed: bool, parts: Vec<(String, String, Time)>, place: Place) -> Option<Self> {
        if !is_typed {
            let (before, text, at) = parts.into_iter().next()?;
            return Some(Self::Suggestion(passage(How::Taken, &before, &text, &place, at)));
        }
        let edit = |(before, inserted, at): (String, String, Time)| Edit {
            by: By::Typed,
            before: kept(&before),
            deleted: String::new(),
            inserted,
            at,
        };
        let edits: Vec<_> = parts.into_iter().map(edit).collect();
        let (start, end) = Default::default();
        (!edits.is_empty()).then_some(Self::Wrote(Episode { start, end, edits, place, ending: Ending::Left }))
    }

    /// The pieces of text in it, for the [`WordModel`](crate::WordModel) and as examples. Suggestions that were taken
    /// come as a [`Learned::Suggestion`] of their own, so an episode only gives what was typed.
    pub fn passages(&self) -> Vec<Passage> {
        match self {
            Self::Suggestion(passage) => vec![passage.clone()],
            Self::Wrote(episode) => {
                let typed = episode.edits.iter().filter(|edit| edit.by == By::Typed && !edit.inserted.is_empty());
                let passage = |edit: &Edit| Passage {
                    how: How::Typed,
                    before: edit.before.clone(),
                    text: edit.inserted.clone(),
                    place: episode.place.clone(),
                    at: edit.at,
                };
                typed.map(passage).collect()
            }
        }
    }
}

impl Episode {
    /// Only what the owner typed. The rest of the field can be from anybody, and suggestions that were taken come on their
    /// own.
    #[must_use]
    pub fn only_typed(mut self) -> Self {
        self.start.clear();
        self.end.clear();
        self.edits.retain(|edit| edit.by == By::Typed && !edit.inserted.is_empty());
        self.edits.iter_mut().for_each(|edit| edit.deleted.clear());
        self
    }
}

/// A piece of text and what stood before it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Passage {
    pub how: How,
    /// The end of the text before it.
    pub before: String,
    pub text: String,
    pub place: Place,
    pub at: Time,
}

/// How a piece of text came about, which says how much it tells about the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum How {
    Typed,
    /// Suggested, and put in with Tab.
    Taken,
    /// Suggested, and then typed letter by letter.
    TypedAlong,
    /// Taken, and deleted right after.
    Undone,
}

/// What was written in one field, in one go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Episode {
    /// The whole text of the field before the first edit.
    pub start: String,
    /// The whole text of the field in the end. For a field that was cleared, the text before that.
    pub end: String,
    pub edits: Vec<Edit>,
    pub place: Place,
    pub ending: Ending,
}

/// Why an episode ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ending {
    /// Sent with Return.
    Sent,
    /// The field was emptied, mostly because the app sent the text.
    Cleared,
    /// The cursor went to another field.
    Left,
    Idle,
}

/// One change. Typing on makes the last change longer, and so does deleting on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub by: By,
    /// The end of the text before the cursor, from before this change.
    pub before: String,
    pub deleted: String,
    pub inserted: String,
    pub at: Time,
}

/// Who came up with the text. Training should not take a model's words for the owner's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum By {
    Typed,
    Suggestion,
}

/// One change at the cursor.
#[derive(Debug)]
pub(crate) struct Change {
    pub by: By,
    pub from: Field,
    pub to: Field,
    pub deleted: String,
    pub inserted: String,
    pub at: Time,
    /// Somebody saw it in the field already. A read without it means that it is gone again.
    pub is_there: bool,
    /// Whether it may go into the history.
    pub record: bool,
    /// What it says about a suggestion. This only counts once a read has shown the change.
    pub learned: Vec<Learned>,
}

/// Collects changes into episodes.
#[derive(Debug, Default)]
pub(crate) struct History {
    open: Option<Episode>,
    /// The field after the last change. A change that starts from anything else is a new edit.
    last: Field,
}

impl History {
    pub fn record(&mut self, change: Change, place: &Place) {
        let Change { by, from, to, deleted, inserted, at, .. } = change;
        let episode = self.open.get_or_insert_with(|| Episode {
            start: from.text(),
            end: String::new(),
            edits: Vec::new(),
            place: place.clone(),
            ending: Ending::Idle,
        });
        let goes_on = by == By::Typed && from.selected.is_empty() && self.last == from;
        match episode.edits.last_mut().filter(|last| goes_on && last.by == By::Typed) {
            Some(last) if deleted.is_empty() && !last.inserted.is_empty() => {
                last.inserted += &inserted;
                last.at = at;
            }
            Some(last) if inserted.is_empty() && last.inserted.is_empty() => {
                let backward = to.before.len() < from.before.len();
                last.deleted.insert_str(if backward { 0 } else { last.deleted.len() }, &deleted);
                last.at = at;
            }
            _ => episode.edits.push(Edit { by, before: kept(&from.before), deleted, inserted, at }),
        }
        episode.end = to.text();
        self.last = to;
    }

    /// Takes in the text that the app read from the same field.
    pub fn read(&mut self, text: String) -> Option<Learned> {
        let episode = self.open.as_mut()?;
        if text.trim().is_empty() && !episode.end.trim().is_empty() {
            return self.finish(Ending::Cleared);
        }
        episode.end = text;
        None
    }

    pub fn finish_if_idle(&mut self, now: Time) -> Option<Learned> {
        let last = self.open.as_ref()?.edits.last()?;
        if now - last.at < IDLE {
            return None;
        }
        self.finish(Ending::Idle)
    }

    pub fn finish(&mut self, ending: Ending) -> Option<Learned> {
        self.last = Field::default();
        self.open.take().map(|episode| Learned::Wrote(Episode { ending, ..episode }))
    }
}

fn kept(before: &str) -> String {
    /// Everything that Unicode knows as the end of a line.
    const ENDS: [char; 7] = ['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'];
    tail(before.rsplit(ENDS).next().unwrap_or_default(), BEFORE_KEPT).into()
}

pub(crate) fn passage(how: How, before: &str, text: &str, place: &Place, now: Time) -> Passage {
    Passage { how, before: kept(before), text: text.into(), place: place.clone(), at: now }
}

impl Passage {
    /// Whether it shows how the owner writes. What was refused doesn't, and what was typed along is there as typed.
    fn is_example(&self) -> bool {
        matches!(self.how, How::Typed | How::Taken)
    }
}

/// The best examples of what the owner writes often, lately and in this place. The same text counts as one example.
pub fn recent<'a>(passages: impl IntoIterator<Item = &'a Passage>, place: &Place, now: Time) -> Vec<&'a Passage> {
    let mut groups = BTreeMap::<_, (&Passage, u32)>::new();
    for passage in passages.into_iter().filter(|passage| passage.is_example()) {
        let (latest, count) =
            groups.entry((passage.before.to_lowercase(), passage.text.to_lowercase())).or_insert((passage, 0));
        *count += 1;
        if passage.at > latest.at {
            *latest = passage;
        }
    }
    best(groups.into_values().map(|(passage, count)| {
        let taken = if passage.how == How::Taken { 0.25 } else { 0.0 };
        let score = freshness(passage, now, 14.0) + f64::from(count).ln_1p() + place.likeness(&passage.place) + taken;
        (passage, score)
    }))
}

/// The best examples that are about the same thing as the text at the cursor.
///
/// `meaning` and the numbers beside each passage are embeddings. The app makes them, all with one model.
pub fn similar<'a>(
    passages: impl IntoIterator<Item = (&'a Passage, &'a [f32])>,
    meaning: &[f32],
    place: &Place,
    now: Time,
) -> Vec<&'a Passage> {
    /// Anything below this is about something else.
    const LEAST: f64 = 0.25;
    let examples = passages.into_iter().filter(|(passage, _)| passage.is_example());
    best(examples.filter_map(|(passage, vector)| {
        let alike = cosine(vector, meaning).filter(|&alike| alike >= LEAST)?;
        Some((passage, alike + place.likeness(&passage.place) * 0.1 + freshness(passage, now, 30.0) * 0.1))
    }))
}

/// The highest scores first, and the latest one of two that score the same.
fn best<'a>(scored: impl Iterator<Item = (&'a Passage, f64)>) -> Vec<&'a Passage> {
    let mut scored: Vec<_> = scored.collect();
    scored.sort_by(|(left, left_score), (right, right_score)| {
        right_score.total_cmp(left_score).then(right.at.total_cmp(&left.at))
    });
    scored.into_iter().take(EXAMPLES).map(|(passage, _)| passage).collect()
}

/// From 1 for something written just now down to 0. After `days` about a third is left.
fn freshness(passage: &Passage, now: Time, days: f64) -> f64 {
    (-(now - passage.at).max(0.0) / (days * DAY)).exp()
}

fn cosine(left: &[f32], right: &[f32]) -> Option<f64> {
    if left.len() != right.len() {
        return None;
    }
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| f64::from(*a) * f64::from(*b)).sum::<f64>();
    let size = (dot(left, left) * dot(right, right)).sqrt();
    (size > 0.0).then(|| dot(left, right) / size)
}

impl Place {
    /// How much two places have in common, from 0 to 2.5.
    pub(crate) fn likeness(&self, other: &Self) -> f64 {
        let same = |left: &Option<String>, right: &Option<String>| f64::from(left.is_some() && left == right);
        same(&self.app, &other.app)
            + same(&self.website, &other.website)
            + if self.kind == other.kind { 0.5 } else { 0.0 }
    }
}
