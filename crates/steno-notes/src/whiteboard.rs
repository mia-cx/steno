//! A whiteboard that the owner asked for, made from a Call.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    Call, Error, Notes, Request, Result,
    artifact::{self, SHARE},
    call::Reader,
    canvas::{Canvas, Edge, Node, PAD, WIDTH, height},
    notes::{array, object},
    words::{one_line, words},
};

const DRAW: &str = r#"You draw a whiteboard from a conversation: boxes with short texts, and arrows between them. You get the board so far, the notes and a part of the transcript. Return only what has to change. If the board is right already, all lists are empty. Use only what was said, and only what belongs to what the board is about. Where the speakers changed their mind, the board only shows where they ended up. Every thing has one box.
- boxes: a new box has a new name as its id, such as "a". To change a box, or the group that it is in, use its number. The text is at most six words, without a remark about the change. group is the name of the part or place that it belongs to, if the speakers named such parts, and otherwise empty. Such a part is only a group, and never a box too.
- arrows: from and to are the ids of boxes. An arrow goes from what comes first, or from what sends or needs something, to the other. The text is at most three words, or empty.
- remove: the numbers of the boxes that are not true any more, and arrows as "1>2"."#;
/// How many bytes of what the owner removed the model gets to see.
const REMOVED: usize = 300;

/// An Artifact with boxes, groups and arrows, as a [JSON Canvas](https://jsoncanvas.org) file. A model says what is on it,
/// and never where. The owner can change it at any moment. No model changes what they wrote or brings back what they deleted.
/// A box only moves when people say that it belongs to another part, and never when the owner put it where it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Whiteboard {
    /// The owner's words: "how the servers are connected".
    asked: String,
    canvas: Canvas,
    /// What the owner wrote or made, by its id, with the text that it had from a model. When they take their change back, it
    /// is the model's again.
    owned: BTreeMap<String, Option<String>>,
    /// The boxes and groups that they moved, with where those were.
    put: BTreeMap<String, Option<[i64; 2]>>,
    /// What they threw away, with its text, in case they want it back.
    gone: BTreeMap<String, String>,
    /// The thing in which they are still writing, with its text from before.
    typing: Option<[String; 2]>,
    /// The texts that they threw away or changed.
    removed: Vec<String>,
    /// The boxes between which the owner threw an arrow away.
    cut: Vec<[String; 2]>,
    /// Whether the owner threw everything away.
    is_emptied: bool,
    id_count: u32,
    reader: Reader,
}

/// What models answer.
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

impl Whiteboard {
    pub fn new(asked: &str) -> Self {
        Self { asked: asked.into(), ..Self::default() }
    }

    /// How high a box has to be for this text, at the width of a new one.
    pub fn height(text: &str) -> i64 {
        height(text)
    }

    /// How wide a new box is.
    pub const WIDTH: i64 = WIDTH;
    /// Between a group and the boxes in it.
    pub const PAD: i64 = PAD;

    /// The `.canvas` file.
    pub fn canvas(&self) -> String {
        serde_json::to_string_pretty(&self.canvas).expect("a canvas is always JSON")
    }

    /// The board for an agent that reads it: `1| Till (in Store)` for a box and `1>2| receipts` for an arrow.
    pub fn text(&self) -> String {
        let all: Vec<_> = (0..self.canvas.nodes.len()).collect();
        // What the owner took away is only for a model that draws.
        Self { removed: Vec::new(), ..self.clone() }.show(&all, usize::MAX).0
    }

    /// Takes over the board as the owner changed it, in the form of its file. While they are `typing` in something, this gets
    /// its id and its text from before. No model sees what they typed on the way, and only the whole edit counts as a change.
    pub fn edit(&mut self, file: &str, typing: Option<[String; 2]>) -> Result<()> {
        let new = serde_json::from_str(file).map_err(|_| Error::Broken)?;
        let old = std::mem::replace(&mut self.canvas, new);
        let typed = std::mem::replace(&mut self.typing, typing);
        let before = |id: &str| match &typed {
            Some([typed, text]) if typed == id => text.clone(),
            _ => old.words_of(id).unwrap_or_default().to_owned(),
        };
        let is_done = |id: &str| self.typing.as_ref().is_none_or(|[typing, _]| typing != id);
        let new = &self.canvas;
        // What they write again, they want again. So taking back a change leaves nothing behind.
        let written = new.nodes.iter().filter(|node| is_done(&node.id) && before(&node.id) != node.words());
        let written: Vec<_> = written.map(Node::words).collect();
        self.removed.retain(|removed| !written.contains(&removed.as_str()));
        for id in old.nodes.iter().map(|node| &node.id).filter(|id| is_done(id)) {
            let text = before(id);
            if new.words_of(id) != Some(&text) && !words(&text).is_empty() {
                self.removed.push(text);
            }
        }
        // A board with nothing but blank boxes was empty already.
        let had_words = old.nodes.iter().any(|node| !words(&before(&node.id)).is_empty());
        self.is_emptied = new.nodes.is_empty() && (self.is_emptied || had_words);

        for (id, text) in new.texts() {
            match old.words_of(id).map(str::to_owned).or_else(|| self.gone.remove(id)) {
                Some(was) => keep_first(&mut self.owned, id, was, text.to_owned()),
                None => drop(self.owned.insert(id.to_owned(), None)),
            }
        }
        for node in &new.nodes {
            // Somebody who only moves a box doesn't make it theirs. It stays there anyway.
            if let Some(old) = old.node(&node.id) {
                keep_first(&mut self.put, &node.id, [old.x, old.y], [node.x, node.y]);
            }
        }
        let gone = old.texts().filter(|(id, _)| new.words_of(id).is_none());
        self.gone.extend(gone.map(|(id, _)| (id.to_owned(), before(id))));
        for Edge { from_node, to_node, .. } in &old.edges {
            let ends = [from_node.clone(), to_node.clone()];
            if ends.iter().all(|end| new.node(end).is_some()) && new.arrow(&ends).is_none() {
                self.cut.push(ends);
            }
        }
        self.cut.retain(|ends| new.arrow(ends).is_none());
        self.canvas.turn_arrows(&old, |edge| self.owned.get(edge) != Some(&None));
        // Its numbers would be wrong now.
        self.reader.ask_again();
        Ok(())
    }

    /// Reads the whole transcript once more, for the last pass after the Call.
    pub fn read_again(&mut self) {
        self.reader.restart();
    }

    /// What to ask next, about every further part of the transcript. `None` when all of it is read, or when the owner emptied
    /// the board.
    pub fn next(&self, call: &Call, notes: &Notes) -> Option<Request> {
        if self.is_emptied {
            return None;
        }
        let share = call.space() / SHARE;
        let all: Vec<_> = (0..self.canvas.nodes.len()).collect();
        let size = self.show(&all, usize::MAX).0.len().min(share);
        let (notes, part) = artifact::next(call, notes, &self.reader, DRAW.len() + self.asked.len() + size)?;
        let part_text = part.show();
        let texts =
            self.canvas.nodes.iter().map(|node| if node.is_box() { self.done(&node.id, node.words()) } else { "" });
        let boxes = artifact::about(&texts.collect::<Vec<_>>(), &part_text, share / 2);
        let (board, boxes) = self.show(&boxes, share);
        let text = artifact::changes("whiteboard", &self.asked, &board, &notes, &part_text, call.language());
        let string = json!({ "type": "string" });
        let schema = object(json!({
            "boxes": array(object(json!({ "id": string, "text": string, "group": string }))),
            "arrows": array(object(json!({ "from": string, "to": string, "text": string }))),
            "remove": array(string),
        }));
        let mut request = call.request(&self.reader, DRAW.into(), text, Some(schema), part);
        request.lines = boxes;
        Some(request)
    }

    /// The text of something, without what the owner is still writing there.
    fn done<'a>(&'a self, id: &str, text: &'a str) -> &'a str {
        self.typing.as_ref().filter(|[typing, _]| typing == id).map_or(text, |[_, before]| before)
    }

    /// These boxes and the arrows between them, for a model, and which of the boxes fit in this many bytes. It only knows the
    /// numbers of those.
    fn show(&self, boxes: &[usize], space: usize) -> (String, Vec<usize>) {
        let mut shown = String::new();
        let mut add = |line: &str| {
            let fits = shown.len() + line.len() <= space;
            shown += if fits { line } else { "" };
            fits
        };
        let removed = self.removed.iter().rev().scan(REMOVED, |left, text| {
            *left = left.checked_sub(text.len())?;
            Some(format!("- {}\n", one_line(text)))
        });
        let removed: String = removed.collect();
        if !removed.is_empty() {
            add(&format!("The owner took these away. Never bring them back:\n{removed}"));
        }
        add("Boxes:\n");
        let mut boxes = boxes.to_vec();
        boxes.retain(|at| {
            let node = &self.canvas.nodes[*at];
            let text = |node: &Node| one_line(self.done(&node.id, node.words()));
            let group = self.canvas.group_of(node).map(|group| format!(" (in {})", text(group)));
            add(&format!("{}| {}{}\n", at + 1, text(node), group.unwrap_or_default()))
        });
        add("Arrows:\n");
        let number = |id: &str| boxes.iter().find(|at| self.canvas.nodes[**at].id == id).map(|at| at + 1);
        for edge in &self.canvas.edges {
            if let (Some(from), Some(to)) = (number(&edge.from_node), number(&edge.to_node)) {
                add(&format!("{from}>{to}| {}\n", one_line(self.done(&edge.id, edge.words()))));
            }
        }
        (shown, boxes)
    }

    /// Takes the answer of a model. Nothing changes when it is broken or late. Give an empty one when the model said that
    /// the request was too long.
    pub fn take(&mut self, request: &Request, answer: &str) -> Result<()> {
        if self.reader.is_late(request) {
            return Err(Error::Late);
        }
        match request.parse(answer) {
            Ok(changes) => {
                self.apply(request, changes);
                self.reader.read(request);
                Ok(())
            }
            Err(error) => {
                self.reader.failed(request);
                Err(error)
            }
        }
    }

    fn apply(&mut self, request: &Request, Changes { boxes, arrows, remove }: Changes) {
        // The ids of the boxes that the model means.
        let shown = request.lines.iter().map(|at| ((at + 1).to_string(), self.canvas.nodes[*at].id.clone()));
        let mut named: HashMap<String, String> = shown.collect();
        // What gets a new text isn't gone.
        let gone = remove.iter().filter(|gone| !boxes.iter().any(|new| new.id == **gone));
        for gone in gone {
            match gone.split_once('>') {
                Some((from, to)) => {
                    let ends = [from, to].map(|end| named.get(end.trim()).cloned().unwrap_or_default());
                    let arrow = self.canvas.arrow(&ends).map(|edge| edge.id.clone());
                    let arrow = arrow.filter(|id| !self.owned.contains_key(id));
                    self.canvas.edges.retain(|edge| Some(&edge.id) != arrow.as_ref());
                }
                None => named.get(gone.trim()).into_iter().for_each(|id| self.remove(id)),
            }
        }
        named.retain(|_, id| self.canvas.node(id).is_some());

        let (mut new, mut moved) = (Vec::<FoundBox>::new(), Vec::new());
        for FoundBox { id, text, group } in boxes {
            let (text, mut group) = (request.spell(&text), request.spell(&group));
            if self.is_removed(&group) {
                group.clear();
            }
            let is_same = |other: &str| words(other) == words(&text);
            // A box with this text that is there already, in this group if there is one. Models name a box again more often
            // than they mean a second one. Two new ones are only two when they are in two groups.
            let there = self.canvas.nodes.iter().filter(|node| node.is_box() && is_same(node.words()));
            let there = there.min_by_key(|node| self.group_name(node) != words(&group)).map(|node| &node.id);
            let is_in = |other: &str| words(other).is_empty() || group.is_empty() || words(other) == words(&group);
            let twin = there.or(new.iter().find(|new| is_same(&new.text) && is_in(&new.group)).map(|new| &new.id));
            let twin = twin.cloned();
            let is_refused = words(&text).is_empty() || self.is_removed(&text);
            let Some(known) = named.get(&id).or(twin.as_ref()).cloned() else {
                if !is_refused {
                    let new_id = self.new_id();
                    named.insert(id, new_id.clone());
                    new.push(FoundBox { id: new_id, text, group });
                }
                continue;
            };
            named.insert(id, known.clone());
            let Some(node) = self.canvas.nodes.iter_mut().find(|node| node.id == known) else { continue };
            if self.owned.contains_key(&known) {
                continue;
            }
            if twin.is_none() && !is_refused {
                node.set_words(&text);
                self.canvas.grow(&known);
            }
            let node = self.canvas.node(&known).expect("it was there");
            // People said that it belongs to another part, so it goes there.
            if !words(&group).is_empty() && words(&group) != self.group_name(node) && !self.put.contains_key(&known) {
                new.push(FoundBox { id: known.clone(), text: node.words().into(), group });
                self.take_out(&known);
                moved.push(known);
            }
        }
        let arrows = arrows.into_iter().filter_map(|Arrow { from, to, text }| {
            let ends = [named.get(from.trim())?.clone(), named.get(to.trim())?.clone()];
            (ends[0] != ends[1] && !self.cut.contains(&ends)).then(|| (ends, request.spell(&text)))
        });
        let arrows: Vec<_> = arrows.collect();
        let old = self.canvas.edges.iter().map(|edge| [edge.from_node.clone(), edge.to_node.clone()]);
        let ends = arrows.iter().map(|(ends, _)| ends.clone()).chain(old).collect();
        self.place(new, ends);

        for at in 0..self.canvas.edges.len() {
            let edge = &self.canvas.edges[at];
            if (moved.contains(&edge.from_node) || moved.contains(&edge.to_node)) && !self.owned.contains_key(&edge.id)
            {
                self.canvas.aim(at);
            }
        }
        for (ends, text) in arrows {
            match self.canvas.arrow_mut(&ends) {
                Some(edge) if self.owned.contains_key(&edge.id) => {}
                Some(edge) => edge.set_words(&text),
                None => {
                    let id = self.new_id();
                    self.canvas.connect(id, ends, &text);
                }
            }
        }
    }

    /// Finds a place for every box: after those that point to it, and all of one group in a row.
    fn place(&mut self, mut boxes: Vec<FoundBox>, arrows: Vec<[String; 2]>) {
        let mut last_group = Vec::new();
        while !boxes.is_empty() {
            let is_same_group = |found: &FoundBox| !last_group.is_empty() && words(&found.group) == last_group;
            let has_group = boxes.iter().any(is_same_group);
            let waits = |found: &FoundBox| {
                let mut sources = arrows.iter().filter(|[_, to]| *to == found.id);
                sources.any(|[from, _]| boxes.iter().any(|other| other.id == *from))
            };
            let mut next = (0..boxes.len()).filter(|at| !has_group || is_same_group(&boxes[*at]));
            // In a circle, all of them wait. Then the first one goes.
            let first = next.clone().next().expect("there is one");
            let at = next.find(|at| !waits(&boxes[*at])).unwrap_or(first);
            let FoundBox { id, text, group } = boxes.remove(at);
            last_group = words(&group);
            let group_id = self.new_id();
            self.canvas.place(&text, &group, &arrows, [id, group_id]);
        }
    }

    fn new_id(&mut self) -> String {
        loop {
            self.id_count += 1;
            let id = format!("steno-{}", self.id_count);
            let is_taken = self.canvas.node(&id).is_some() || self.canvas.edges.iter().any(|edge| edge.id == id);
            if !is_taken {
                return id;
            }
        }
    }

    /// Removes a box with its arrows, and its group when nothing is left in it. What the owner wrote or moved stays, and so
    /// does what they drew an arrow to.
    fn remove(&mut self, id: &str) {
        if !self.is_held(id) {
            self.take_out(id);
            self.canvas.edges.retain(|edge| edge.from_node != id && edge.to_node != id);
        }
    }

    fn take_out(&mut self, id: &str) {
        let Some(node) = self.canvas.node(id) else { return };
        let group = self.canvas.group_of(node).map(|group| group.id.clone());
        self.canvas.nodes.retain(|node| node.id != id);
        let Some(group) = group.filter(|group| !self.is_held(group)) else { return };
        let is_in = |node: &Node| self.canvas.group_of(node).is_some_and(|there| there.id == group);
        if !self.canvas.nodes.iter().any(is_in) {
            self.canvas.nodes.retain(|node| node.id != group);
        }
    }

    /// The words in the name of the group that a box is in.
    fn group_name(&self, node: &Node) -> Vec<String> {
        self.canvas.group_of(node).map(|group| words(group.words())).unwrap_or_default()
    }

    fn is_removed(&self, text: &str) -> bool {
        self.removed.iter().any(|removed| words(removed) == words(text))
    }

    /// Whether the owner wrote it, moved it or drew an arrow to it.
    fn is_held(&self, id: &str) -> bool {
        let is_at = |edge: &Edge| edge.from_node == id || edge.to_node == id;
        self.owned.contains_key(id)
            || self.put.contains_key(id)
            || self.canvas.edges.iter().any(|edge| is_at(edge) && self.owned.contains_key(&edge.id))
    }
}

/// Keeps how something was before the owner changed it, until it is like that again.
fn keep_first<T: PartialEq>(firsts: &mut BTreeMap<String, Option<T>>, id: &str, old: T, new: T) {
    match firsts.get(id) {
        Some(Some(first)) if *first == new => drop(firsts.remove(id)),
        None if old != new => drop(firsts.insert(id.to_owned(), Some(old))),
        _ => {}
    }
}
