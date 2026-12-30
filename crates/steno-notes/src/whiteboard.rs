//! A whiteboard that the owner asked for, made from a Call.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    Call, Error, Notes, Request, Result,
    artifact::{self, SHARE},
    call::Reader,
    canvas::{Canvas, Edge, Node},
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
/// and never where. The owner can change it at any moment, also in another program. No model changes what they wrote or brings
/// back what they deleted. A box only moves when people say that it belongs to another part, and never when the owner put it
/// where it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Whiteboard {
    /// The owner's words: "how the servers are connected".
    asked: String,
    canvas: Canvas,
    /// The ids of what the owner wrote.
    owned: BTreeSet<String>,
    /// The ids of what they moved or resized.
    put: BTreeSet<String>,
    /// The texts that the owner threw away or changed, as the model gave them and as the owner saw them.
    removed: Vec<[String; 2]>,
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

    /// The `.canvas` file. `shown` gives what the owner sees of a text, when private details are hidden from the model.
    pub fn canvas(&self, shown: impl Fn(&str) -> String) -> String {
        serde_json::to_string_pretty(&self.canvas.shown(shown)).expect("a canvas is always JSON")
    }

    /// Takes over the file as the owner changed it. What they left alone stays as the model gave it, so the real details
    /// don't get into the next request. Nothing changes when it isn't a canvas.
    pub fn edit(&mut self, file: &str, shown: impl Fn(&str) -> String) -> Result<()> {
        // Obsidian makes a new canvas as an empty file.
        let file = if file.trim().is_empty() { "{}" } else { file };
        let mut new: Canvas = serde_json::from_str(file).map_err(|_| Error::Broken)?;
        let ids: HashSet<_> = new.nodes.iter().map(|node| node.id.clone()).collect();
        new.edges.retain(|edge| ids.contains(&edge.from_node) && ids.contains(&edge.to_node));
        let old = self.canvas.shown(shown);
        let raw = std::mem::take(&mut self.canvas);
        self.is_emptied = new.nodes.is_empty() && (self.is_emptied || !old.nodes.is_empty());

        for node in &mut new.nodes {
            // Somebody who only moves a box doesn't make it theirs. It stays there anyway.
            let place = old.nodes.iter().position(|old| old.id == node.id && old.rest == node.rest);
            match place {
                Some(place) => {
                    node.rest = raw.nodes[place].rest.clone();
                    if *node != raw.nodes[place] {
                        self.put.insert(node.id.clone());
                    }
                }
                None => drop(self.owned.insert(node.id.clone())),
            }
        }
        for edge in &mut new.edges {
            match old.edges.iter().position(|old| old == edge) {
                Some(place) => *edge = raw.edges[place].clone(),
                None => drop(self.owned.insert(edge.id.clone())),
            }
        }
        for (raw, old) in raw.nodes.iter().zip(&old.nodes) {
            let is_there =
                new.node(&old.id).is_some_and(|new| new.words() == raw.words() || new.words() == old.words());
            if !is_there && !words(old.words()).is_empty() {
                self.removed.push([raw.words().to_owned(), old.words().to_owned()]);
            }
        }
        for Edge { from_node, to_node, .. } in raw.edges {
            let ends = [from_node, to_node];
            if ends.iter().all(|end| ids.contains(end)) && new.arrow(&ends).is_none() {
                self.cut.push(ends);
            }
        }
        self.canvas = new;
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
        let size = self.show(&(0..self.canvas.nodes.len()).collect::<Vec<_>>(), share).len();
        let (notes, part) = artifact::next(call, notes, &self.reader, DRAW.len() + self.asked.len() + size)?;
        let part_text = part.show();
        let texts = self.canvas.nodes.iter().map(|node| if node.is_box() { node.words() } else { "" });
        let boxes = artifact::about(&texts.collect::<Vec<_>>(), &part_text, share / 2);
        let board = self.show(&boxes, share);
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

    /// These boxes and the arrows between them, in at most this many bytes, for a model.
    fn show(&self, boxes: &[usize], space: usize) -> String {
        let number = |id: &str| boxes.iter().find(|at| self.canvas.nodes[**at].id == id).map(|at| at + 1);
        let of_box = |at: &usize| {
            let node = &self.canvas.nodes[*at];
            let group = self.canvas.group_of(node).map(|group| format!(" (in {})", one_line(group.words())));
            format!("{}| {}{}\n", at + 1, one_line(node.words()), group.unwrap_or_default())
        };
        let of_arrow = |edge: &Edge| {
            let (from, to) = (number(&edge.from_node)?, number(&edge.to_node)?);
            Some(format!("{from}>{to}| {}\n", one_line(edge.words())))
        };
        let removed = self.removed.iter().rev().scan(REMOVED, |left, [text, _]| {
            *left = left.checked_sub(text.len())?;
            Some(format!("- {}\n", one_line(text)))
        });
        let mut removed: Vec<_> = removed.collect();
        if !removed.is_empty() {
            removed.insert(0, "The owner took these away. Never bring them back:\n".into());
        }
        let boxes = ["Boxes:\n".to_owned()].into_iter().chain(boxes.iter().map(of_box));
        let arrows = ["Arrows:\n".to_owned()].into_iter().chain(self.canvas.edges.iter().filter_map(of_arrow));
        let mut left = space;
        let fits = |line: &String| {
            let rest = left.checked_sub(line.len());
            left = rest.unwrap_or(left);
            rest.is_some()
        };
        removed.into_iter().chain(boxes).chain(arrows).filter(fits).collect()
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
                    let arrow = arrow.filter(|id| !self.owned.contains(id));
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
            let there = self.canvas.nodes.iter().filter(|node| node.is_box()).map(|node| (&node.id, node.words()));
            let mut there = there.chain(new.iter().map(|new| (&new.id, new.text.as_str())));
            let twin = there.find(|(_, other)| is_same(other)).map(|(id, _)| id.clone());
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
            if self.owned.contains(&known) {
                continue;
            }
            if twin.is_none() && !is_refused {
                node.set_words(&text);
                self.canvas.grow(&known);
            }
            let node = self.canvas.node(&known).expect("it was there");
            let old_group = self.canvas.group_of(node).map(|group| words(group.words())).unwrap_or_default();
            // People said that it belongs to another part, so it goes there.
            if !words(&group).is_empty() && words(&group) != old_group && !self.put.contains(&known) {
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
            if (moved.contains(&edge.from_node) || moved.contains(&edge.to_node)) && !self.owned.contains(&edge.id) {
                self.canvas.aim(at);
            }
        }
        for (ends, text) in arrows {
            match self.canvas.arrow(&ends) {
                Some(edge) if self.owned.contains(&edge.id) => {}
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

    /// Removes a box with its arrows, and its group when nothing is left in it. What the owner wrote stays, and so does what
    /// they drew an arrow to.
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

    fn is_removed(&self, text: &str) -> bool {
        self.removed.iter().flatten().any(|removed| words(removed) == words(text))
    }

    /// Whether the owner wrote it or drew an arrow to it.
    fn is_held(&self, id: &str) -> bool {
        let is_at = |edge: &Edge| edge.from_node == id || edge.to_node == id;
        self.owned.contains(id) || self.canvas.edges.iter().any(|edge| is_at(edge) && self.owned.contains(&edge.id))
    }
}
