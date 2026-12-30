//! A drawing board that a model fills during a Call.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::json;
use steno_board::{Agent, ArrowChange, Board, BoxChange, Change, File, Outcome, Refused, Step, Thing};

use crate::{
    Call, Error, Notes, Request, Result,
    artifact::{self, SHARE},
    call::Reader,
    notes::{array, object},
    words::{one_line, words},
};

const DRAW: &str = r#"You draw a whiteboard from a conversation: boxes with short texts, and arrows between them. You get the board so far, the notes and a part of the transcript. Return only what has to change. If the board is right already, all lists are empty. Use only what was said, and only what belongs to what the board is about. Where the speakers changed their mind, the board only shows where they ended up. Every thing has one box.
- boxes: a new box has a new name as its id, such as "a". To change a box, or the group that it is in, use its number. The text is at most six words, without a remark about the change. group is the name of the part or place that it belongs to, if the speakers named such parts, and otherwise empty. Such a part is only a group, and never a box too.
- arrows: from and to are the ids of boxes. An arrow goes from what comes first, or from what sends or needs something, to the other. The text is at most three words, or empty.
- remove: the numbers of the boxes that are not true any more, and arrows as "1>2"."#;
/// How many bytes of what the owner removed the model gets to see.
const REMOVED: usize = 300;
/// Before the names that the model gives to new boxes, so they never look like the name of something that is there.
const NEW: &str = "n0w:";

/// An Artifact that is a [`Board`]. A model draws on it by itself, with the rules of [`Agent::ByItself`], and others can change
/// it at any moment. It works like a [`Draft`](crate::Draft): written once, brought up to date during the Call, and checked
/// against all of it afterwards.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sketch {
    /// The owner's words: "how the servers are connected".
    asked: String,
    board: Board,
    /// No model draws on it by itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_left_alone: bool,
    reader: Reader,
}

/// What the model answers.
#[derive(Deserialize)]
struct Changes {
    boxes: Vec<FoundBox>,
    arrows: Vec<Arrow>,
    remove: Vec<String>,
}

#[derive(Deserialize)]
struct FoundBox {
    id: String,
    text: String,
    #[serde(default)]
    group: String,
}

#[derive(Deserialize)]
struct Arrow {
    from: String,
    to: String,
    #[serde(default)]
    text: String,
}

/// How a whiteboard was kept before there was a drawing board, as far as a [`Sketch`] needs it.
#[derive(Deserialize)]
pub struct OldWhiteboard {
    asked: String,
    /// A file in the [JSON Canvas](https://jsoncanvas.org) format.
    canvas: serde_json::Value,
}

impl Sketch {
    pub fn new(asked: &str) -> Self {
        Self::on(asked, Board::default())
    }

    /// The same on a board that is there already.
    pub fn on(asked: &str, board: Board) -> Self {
        Self { asked: asked.into(), board, is_left_alone: false, reader: Reader::default() }
    }

    /// An old one with everything on it as the owner's own. No model draws on it by itself any more, because what the owner had
    /// decided about it isn't known.
    pub fn from_old(OldWhiteboard { asked, canvas }: OldWhiteboard) -> steno_board::Result<Self> {
        let drawing = steno_board::Drawing::from_canvas(&canvas.to_string())?;
        Ok(Self { is_left_alone: true, ..Self::on(&asked, Board::new(drawing)) })
    }

    pub fn board(&self) -> &Board {
        &self.board
    }

    /// Takes over what the owner did, see [`Board::edit`].
    pub fn edit(&mut self, step: &Step) {
        self.board.edit(step);
        // The numbers in a request on its way would be wrong now.
        self.reader.ask_again();
    }

    /// What the owner holds with the mouse, see [`Board::hold`].
    pub fn hold(&mut self, ids: &[String]) {
        self.board.hold(ids);
    }

    /// Does what somebody asked another agent for, see [`Agent::Asked`].
    pub fn change(&mut self, change: Change) -> Outcome {
        self.reader.ask_again();
        self.board.change(Agent::Asked, change)
    }

    /// The same with a step that such an agent worked out on a copy of the board, see [`Board::take`].
    pub fn do_asked(&mut self, step: &Step, revision: u64) -> std::result::Result<(), Refused> {
        self.board.take(step, revision)?;
        self.reader.ask_again();
        Ok(())
    }

    /// The owner begins to write in something, see [`Board::begin`].
    pub fn begin(&mut self, id: &str) {
        self.board.begin(id);
    }

    /// They are done with that.
    pub fn end(&mut self) {
        self.board.end();
        self.reader.ask_again();
    }

    /// Takes the images out, see [`Board::take_files`].
    pub fn take_files(&mut self) -> Vec<(String, File)> {
        self.board.take_files()
    }

    /// Reads the whole transcript once more, for the last pass after the Call.
    pub fn read_again(&mut self) {
        self.reader.restart();
    }

    /// What to ask next, about every further part of the transcript. `None` when all of it is read, or when the owner cleared
    /// the board.
    pub fn next(&self, call: &Call, notes: &Notes) -> Option<Request> {
        if self.board.is_emptied() || self.is_left_alone {
            return None;
        }
        let share = call.space() / SHARE;
        let boxes: Vec<_> = self.board.boxes().collect();
        let all: Vec<_> = (0..boxes.len()).collect();
        let size = self.show(&boxes, &all, usize::MAX).0.len().min(share);
        let (notes, part) = artifact::next(call, notes, &self.reader, DRAW.len() + self.asked.len() + size)?;
        let part_text = part.show();
        let texts: Vec<_> = boxes.iter().map(|thing| self.board.words(thing.id())).collect();
        let about = artifact::about(&texts, &part_text, share / 2);
        let (board, shown) = self.show(&boxes, &about, share);
        let text = artifact::changes("whiteboard", &self.asked, &board, &notes, &part_text, call.language());
        let string = json!({ "type": "string" });
        let schema = object(json!({
            "boxes": array(object(json!({ "id": string, "text": string, "group": string }))),
            "arrows": array(object(json!({ "from": string, "to": string, "text": string }))),
            "remove": array(string),
        }));
        let mut request = call.request(&self.reader, DRAW.into(), text, Some(schema), part);
        request.lines = shown;
        Some(request)
    }

    /// Some of the boxes and the arrows between them, for a model, and which of them fit in this many bytes. It only knows the
    /// numbers of those.
    fn show(&self, all: &[&Thing], some: &[usize], space: usize) -> (String, Vec<usize>) {
        let mut shown = String::new();
        let mut add = |line: &str| {
            let fits = shown.len() + line.len() <= space;
            shown += if fits { line } else { "" };
            fits
        };
        let removed = self.board.removed().iter().rev().scan(REMOVED, |left, text| {
            *left = left.checked_sub(text.len())?;
            Some(format!("- {}\n", one_line(text)))
        });
        let removed: String = removed.collect();
        if !removed.is_empty() {
            add(&format!("The owner took these away. Never bring them back:\n{removed}"));
        }
        add("Boxes:\n");
        let words = |id: &str| one_line(self.board.words(id));
        let mut some = some.to_vec();
        some.retain(|at| {
            let group = all[*at].group().map(|group| format!(" (in {})", words(group)));
            add(&format!("{}| {}{}\n", at + 1, words(all[*at].id()), group.unwrap_or_default()))
        });
        add("Arrows:\n");
        let number = |id: Option<&str>| some.iter().find(|at| Some(all[**at].id()) == id).map(|at| at + 1);
        for arrow in self.board.drawing().things() {
            if let [Some(from), Some(to)] = arrow.ends().map(number) {
                add(&format!("{from}>{to}| {}\n", words(arrow.id())));
            }
        }
        (shown, some)
    }

    /// Takes the answer of a model. Nothing changes when it is broken or late. Give an empty one when the model said that
    /// the request was too long. The owner can take the [`Step`] back.
    pub fn take(&mut self, request: &Request, answer: &str) -> Result<Step> {
        if self.reader.is_late(request) {
            return Err(Error::Late);
        }
        let changes = request.parse(answer).inspect_err(|_| self.reader.failed(request))?;
        let change = self.change_of(request, changes);
        self.reader.read(request);
        Ok(self.board.change(Agent::ByItself, change).step)
    }

    /// The same with the names of the board, where the model has numbers.
    fn change_of(&self, request: &Request, Changes { boxes, arrows, remove }: Changes) -> Change {
        let all: Vec<_> = self.board.boxes().map(Thing::id).collect();
        let numbers: HashMap<_, _> = request.lines.iter().map(|at| ((at + 1).to_string(), all[*at])).collect();
        let name = |name: &str| {
            let known = numbers.get(name.trim()).map(|id| (*id).to_owned());
            known.unwrap_or_else(|| format!("{NEW}{}", name.trim()))
        };
        // The schema makes it fill in every field, so an empty one says nothing.
        let given = |text: &str| Some(request.spell(text)).filter(|text| !words(text).is_empty());
        let boxes = boxes.into_iter().map(|FoundBox { id, text, group }| BoxChange {
            id: name(&id),
            text: given(&text),
            group: given(&group),
            ..BoxChange::default()
        });
        let arrows = arrows.into_iter().map(|Arrow { from, to, text }| ArrowChange {
            from: name(&from),
            to: name(&to),
            text: Some(request.spell(&text)),
        });
        let remove = remove.iter().map(|gone| match gone.split_once('>') {
            Some((from, to)) => format!("{}>{}", name(from), name(to)),
            None => name(gone),
        });
        Change { boxes: boxes.collect(), arrows: arrows.collect(), remove: remove.collect() }
    }
}
