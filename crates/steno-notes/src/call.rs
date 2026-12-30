//! The transcript of a Call, in parts that fit a model.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use steno_core::{
    transcript::{SourceId, TurnId},
    word_lists::{Pair, WordLists},
};

use crate::{
    Error, Result,
    words::{one_line, words},
};

/// Most tokens take more bytes than this, in any language, so a request comes out a bit smaller than it could be.
const BYTES_PER_TOKEN: usize = 3;
/// One part in this many of the room is kept free for the answer.
const ANSWER: usize = 4;
/// Longer turns are shown in pieces of about this many bytes, because one person can talk for an hour.
const PIECE: usize = 1_500;
/// How many bytes a line takes beside its text, for its number.
pub(crate) const NUMBER: usize = 6;
/// How many bytes the app's own words around a part take, at most.
pub(crate) const FRAME: usize = 200;
/// How many bytes from before a part are shown with it, so that "yes, let's do that" makes sense.
const CONTEXT: usize = 500;

/// A Call as it is now. Everything in it may change between requests.
#[derive(Clone, Copy)]
pub struct Call<'a> {
    /// The finished turns, in the order of [`in_order`](steno_core::transcript::in_order).
    pub turns: &'a [Said<'a>],
    /// Terms in the dictionary keep their spelling.
    pub lists: &'a WordLists,
    /// The English name of the language to write in. `None` takes the one that was spoken most.
    pub language: Option<&'a str>,
    /// How many tokens a request and its answer may take together. A small model overlooks things in a long text, also
    /// when it fits. The prompts are made for 4096.
    pub room: usize,
}

/// A finished turn, as the model gets to see it.
#[derive(Clone, Copy)]
pub struct Said<'a> {
    pub turn: TurnId,
    pub start: u64,
    /// The name of the Speaker, or something like "Speaker 2".
    pub speaker: &'a str,
    /// The cleaned text, or the raw one when that isn't there yet.
    pub text: &'a str,
}

/// Something to ask a text model. The app sends the public fields.
pub struct Request {
    pub system: String,
    pub text: String,
    /// The JSON schema of the answer. `None` when the answer is Markdown.
    pub schema: Option<Value>,
    pub max_tokens: u32,
    /// The part of the transcript in it. Empty when the model only gets the Notes.
    pub(crate) part: Part,
    /// The lines of a document that the model gets to see, counted from 0.
    pub(crate) lines: Vec<usize>,
    /// The bytes of each thing that an answer finishes: the unread pieces, or the outcomes for a summary.
    pub(crate) sizes: Vec<usize>,
    spelling: WordLists,
    round: u32,
}

/// Some turns in a row.
#[derive(Default)]
pub(crate) struct Part {
    pieces: Vec<Piece>,
    /// How many of the pieces were read before, and are only there as context.
    old: usize,
    /// How far everything is read once this part is.
    end: Position,
}

pub(crate) struct Piece {
    pub turn: TurnId,
    /// When its turn began, and a sample more for every piece before it, so that later words are newer.
    pub at: u64,
    line: String,
    letters: usize,
}

/// For each Source, the next turn to read and the next piece of it. Turns finish in order within a Source, but not
/// between them.
type Position = BTreeMap<SourceId, (u32, usize)>;

/// Reads a transcript part by part. It only moves on with an answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Reader {
    position: Position,
    /// Goes up with every answer, so that a second answer to the same question is recognised.
    round: u32,
    /// After a broken answer, the next request goes through at most this many bytes.
    limit: Option<usize>,
}

impl Call<'_> {
    pub(crate) fn request(
        &self,
        reader: &Reader,
        system: String,
        text: String,
        schema: Option<Value>,
        part: Part,
    ) -> Request {
        let same = |term: &String| Pair { from: term.clone(), to: term.clone() };
        let terms = self.lists.dictionary.iter().chain(self.lists.corrections.iter().map(|pair| &pair.to));
        Request {
            system,
            text,
            schema,
            max_tokens: (self.room / ANSWER) as u32,
            sizes: part.unread().iter().map(Piece::size).collect(),
            part,
            lines: Vec::new(),
            spelling: WordLists { corrections: terms.map(same).collect(), ..WordLists::default() },
            round: reader.round,
        }
    }

    pub(crate) fn language(&self) -> &str {
        if let Some(language) = self.language {
            return language;
        }
        let mut spoken = HashMap::new();
        for said in self.turns {
            if let Some(found) = whatlang::detect(said.text) {
                *spoken.entry(found.lang()).or_insert(0.0) += said.text.len() as f64 * found.confidence();
            }
        }
        let most = spoken.into_iter().max_by(|(_, a), (_, b)| a.total_cmp(b));
        most.map_or("the language of the conversation", |(language, _)| language.eng_name())
    }

    /// How many bytes of text fit in a request.
    pub(crate) fn space(&self) -> usize {
        (self.room - self.room / ANSWER) * BYTES_PER_TOKEN
    }

    fn pieces(&self) -> impl Iterator<Item = (usize, Piece)> {
        self.turns.iter().flat_map(|said| {
            let piece = |(index, text): (usize, &str)| Piece {
                turn: said.turn,
                at: said.start + index as u64,
                line: format!("{}: {}", one_line(said.speaker), one_line(text)),
                letters: text.chars().filter(|char| char.is_alphanumeric()).count(),
            };
            split(said.text).enumerate().map(piece).enumerate()
        })
    }
}

impl Reader {
    /// The next part, for a request that has this many bytes left. `None` when everything is read.
    pub fn next(&self, call: &Call, space: usize) -> Option<Part> {
        let space = self.limited(space.saturating_sub(CONTEXT + FRAME));
        let mut part = Part { end: self.position.clone(), ..Part::default() };
        let mut size = 0;
        for (index, piece) in call.pieces() {
            if (piece.turn.number, index) < self.position.get(&piece.turn.source).copied().unwrap_or_default() {
                if part.pieces.len() == part.old {
                    part.pieces.push(piece);
                    part.old += 1;
                }
                continue;
            }
            size += piece.size();
            if part.pieces.len() > part.old && size > space {
                break;
            }
            part.end.insert(piece.turn.source, (piece.turn.number, index + 1));
            part.pieces.push(piece);
        }
        part.keep_context();
        (part.pieces.len() > part.old).then_some(part)
    }

    /// How much of this space the next request may fill.
    pub fn limited(&self, space: usize) -> usize {
        space.min(self.limit.unwrap_or(usize::MAX))
    }

    pub fn is_late(&self, request: &Request) -> bool {
        request.round != self.round
    }

    /// Moves on after a good answer.
    pub fn read(&mut self, request: &Request) {
        self.round += 1;
        self.limit = None;
        self.position.extend(&request.part.end);
    }

    /// Halves the next request, because the answer may have been too long. A single thing is skipped instead, or the model
    /// would give the same broken answer for ever.
    pub fn failed(&mut self, request: &Request) {
        if request.is_smallest() {
            return self.read(request);
        }
        self.round += 1;
        self.limit = Some(request.sizes.iter().sum::<usize>() / 2);
    }

    /// Refuses the answers to what was asked until now. They are asked for again.
    pub fn ask_again(&mut self) {
        self.round += 1;
    }

    /// Starts from the beginning.
    pub fn restart(&mut self) {
        *self = Self { round: self.round + 1, ..Self::default() };
    }
}

impl Piece {
    fn size(&self) -> usize {
        self.line.len() + NUMBER
    }
}

impl Part {
    /// Forgets context from too long ago.
    fn keep_context(&mut self) {
        let mut size = 0;
        let is_near = |piece: &&Piece| {
            size += piece.line.len();
            size <= CONTEXT
        };
        let near = self.pieces[..self.old].iter().rev().take_while(is_near).count();
        self.pieces.drain(..self.old - near);
        self.old = near;
    }

    fn unread(&self) -> &[Piece] {
        &self.pieces[self.old..]
    }

    /// What these numbers stand for, in the order in which it was said. Nothing when none of it is new.
    pub fn pieces(&self, numbers: &[usize]) -> Vec<&Piece> {
        let pieces = self.pieces.iter().enumerate();
        let pieces: Vec<_> = pieces.filter(|(index, _)| numbers.contains(&(index + 1))).collect();
        let has_new = pieces.last().is_some_and(|(index, _)| *index >= self.old);
        if has_new { pieces.into_iter().map(|(_, piece)| piece).collect() } else { Vec::new() }
    }

    /// How much new was said.
    pub fn letters(&self) -> usize {
        self.unread().iter().map(|piece| piece.letters).sum()
    }

    pub fn numbers(&self) -> Vec<usize> {
        (1..=self.pieces.len()).collect()
    }

    pub fn has_words_of(&self, text: &str) -> bool {
        has_words_of(&self.pieces.iter().collect::<Vec<_>>(), text)
    }

    pub fn show(&self) -> String {
        let show = |(index, piece): (usize, &Piece)| format!("{}. {}\n", index + 1, piece.line);
        let lines: Vec<String> = self.pieces.iter().enumerate().map(show).collect();
        let (old, new) = lines.split_at(self.old);
        let old = if old.is_empty() { String::new() } else { format!("Said before:\n{}\n", old.concat()) };
        format!("{old}New:\n{}", new.concat())
    }
}

impl Request {
    /// Whether it can't be cut in half.
    pub(crate) fn is_smallest(&self) -> bool {
        self.sizes.len() <= 1
    }

    /// Reads the JSON in an answer. Models without a schema can write something around it.
    pub(crate) fn parse<T: DeserializeOwned>(&self, answer: &str) -> Result<T> {
        let json = answer.find('{').zip(answer.rfind('}')).and_then(|(from, to)| answer.get(from..=to));
        serde_json::from_str(json.unwrap_or_default()).map_err(|_| Error::Broken)
    }

    /// One line of text from the model, with terms spelled as in the dictionary.
    pub(crate) fn spell(&self, text: &str) -> String {
        self.spelling.correct(&one_line(text))
    }
}

/// Whether all words of a text are in these pieces, the names of the Speakers included.
pub(crate) fn has_words_of(pieces: &[&Piece], text: &str) -> bool {
    let said: HashSet<_> = pieces.iter().flat_map(|piece| words(&piece.line)).collect();
    words(text).iter().all(|word| said.contains(word))
}

/// Cuts a long text, after a sentence where possible.
fn split(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.trim().is_empty() {
            return None;
        }
        let limit = rest.floor_char_boundary(PIECE);
        let end = if limit == rest.len() {
            limit
        } else {
            let last = |ends: &[char]| rest[..limit].char_indices().rfind(|(_, char)| ends.contains(char));
            let end = last(&['.', '?', '!', '。', '？', '！']).or_else(|| last(&[' ']));
            end.map_or(limit, |(at, char)| at + char.len_utf8())
        };
        let (piece, after) = rest.split_at(end);
        rest = after;
        Some(piece)
    })
}
