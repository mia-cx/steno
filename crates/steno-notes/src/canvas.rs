//! A file in the [JSON Canvas](https://jsoncanvas.org) format, and the places of new boxes in it.
//!
//! `rest` has the texts, and the sides of an arrow.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::words::words;

pub(crate) const WIDTH: i64 = 260;
/// What fits on one line of a box, in letters. Chinese and Japanese ones take two.
const LETTERS: usize = 24;
const LINE: i64 = 24;
/// The least there is between two things that stand beside each other.
const GAP: i64 = 40;
/// Between a box and the one below it, with room for the text of an arrow.
const BELOW: i64 = 80;
/// Between a group and the boxes in it.
pub(crate) const PAD: i64 = 30;
/// From one place to try to the next.
const STEP: [i64; 2] = [(WIDTH + 60) / 2, 70];
/// How many places to try to each side, and further on.
const TRIES: i64 = 40;
/// A place further on is as good as one that is this many times as far to the side. So five fit side by side.
const FURTHER: i64 = 5;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Canvas {
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
}

/// A box or a group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Node {
    pub id: String,
    #[serde(rename = "type")]
    kind: String,
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// An arrow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Edge {
    pub id: String,
    pub from_node: String,
    pub to_node: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Rect {
    x: i64,
    y: i64,
    right: i64,
    bottom: i64,
}

impl Canvas {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// The arrow from one box to another.
    pub fn arrow(&self, [from, to]: &[String; 2]) -> Option<&Edge> {
        self.edges.iter().find(|edge| edge.from_node == *from && edge.to_node == *to)
    }

    pub fn arrow_mut(&mut self, [from, to]: &[String; 2]) -> Option<&mut Edge> {
        self.edges.iter_mut().find(|edge| edge.from_node == *from && edge.to_node == *to)
    }

    /// The ids of everything, each with its text.
    pub fn texts(&self) -> impl Iterator<Item = (&str, &str)> {
        let nodes = self.nodes.iter().map(|node| (node.id.as_str(), node.words()));
        nodes.chain(self.edges.iter().map(|edge| (edge.id.as_str(), edge.words())))
    }

    pub fn words_of(&self, id: &str) -> Option<&str> {
        self.texts().find(|(there, _)| *there == id).map(|(_, text)| text)
    }

    /// The smallest group around a node.
    pub fn group_of(&self, node: &Node) -> Option<&Node> {
        let holds = |group: &&Node| group.is_group() && group.id != node.id && group.rect().contains(node.rect());
        self.nodes.iter().filter(holds).min_by_key(|group| group.width * group.height)
    }

    /// Adds a box at a free place, in the group with this name if there is one. It goes below the boxes that point to it, and
    /// above those that it points to. `group_id` is for a new group.
    pub fn place(&mut self, text: &str, group: &str, arrows: &[[String; 2]], [id, group_id]: [String; 2]) {
        let size = [WIDTH, height(text)];
        let [sources, targets] = [1, 0].map(|this| -> Vec<Rect> {
            let mine = arrows.iter().filter(|ends| ends[this] == id);
            mine.filter_map(|ends| Some(self.node(&ends[1 - this])?.rect())).collect()
        });
        let middle = |rects: &[Rect]| rects.iter().map(|rect| rect.x).sum::<i64>() / rects.len() as i64;
        // Where the box would stand best, and the way to go when something is there.
        let near = if let Some(bottom) = sources.iter().map(|rect| rect.bottom).max() {
            Some(([middle(&sources), bottom + BELOW], 1))
        } else {
            let top = targets.iter().map(|rect| rect.y).min();
            top.map(|top| ([middle(&targets), top - BELOW - size[1]], -1))
        };

        let groups = self.nodes.iter().enumerate().filter(|(_, node)| node.is_group() && !words(group).is_empty());
        let mut groups = groups.filter(|(_, node)| words(node.words()) == words(group));
        let inside = groups.find_map(|(at, node)| {
            let home = node.rect();
            let is_inside = |rect: &&Rect| home.contains(**rect);
            let near = near.filter(|_| sources.iter().chain(&targets).any(|rect| is_inside(&rect)));
            let near = near.and_then(|best| self.free_place(best, size, true, Some(home), true));
            let corner = ([home.x + PAD, home.y + PAD], 1);
            let place = near.or_else(|| self.free_place(corner, size, false, Some(home), true))?;
            Some((place, Some(at)))
        });
        let (place, home) = inside.unwrap_or_else(|| {
            let boxes = self.nodes.iter().filter(|node| !node.is_group()).map(Node::rect);
            let all = boxes.reduce(Rect::with);
            let best = near.unwrap_or((all.map_or([0, 0], |all| [all.x, all.y]), 1));
            let is_grouped = !words(group).is_empty();
            let place = self.free_place(best, size, near.is_some(), None, is_grouped);
            // Below everything is always free.
            let last = self.nodes.iter().map(Node::rect).reduce(Rect::with);
            let last = last.map_or([0, 0], |all| [all.x + PAD, all.bottom + BELOW]);
            (place.unwrap_or(Rect::new(last, size)), None)
        });
        if let Some(at) = home {
            self.nodes[at].cover(place.wider(PAD));
        } else if !words(group).is_empty() {
            // Groups come first, because they lie below the boxes.
            self.nodes.insert(0, Node::new(group_id, "group", "label", group, place.wider(PAD)));
        }
        self.nodes.push(Node::new(id, "text", "text", text, place));
    }

    /// Makes a box higher when its text needs that and there is room.
    pub fn grow(&mut self, id: &str) {
        let Some(at) = self.nodes.iter().position(|node| node.id == id) else { return };
        let group = self.group_of(&self.nodes[at]).map(|group| group.id.clone());
        let mut node = self.nodes.remove(at);
        let old = node.rect();
        let new = Rect { bottom: old.bottom.max(old.y + height(node.words())), ..old };
        let home = group.as_ref().and_then(|id| self.nodes.iter_mut().find(|node| node.id == *id));
        let home_rect = home.as_ref().map(|home| home.rect());
        let claim = home_rect.map_or(new, |home| home.with(new.wider(PAD)));
        if new != old && self.is_free(new, claim, home_rect) {
            node.height = new.bottom - new.y;
            if let Some(home) = group.and_then(|id| self.nodes.iter_mut().find(|node| node.id == id)) {
                home.cover(claim);
            }
        }
        self.nodes.insert(at, node);
    }

    /// The free place nearest to the best one. `goes_left` says whether that may be on both sides of it.
    fn free_place(
        &self,
        (best, way): ([i64; 2], i64),
        size: [i64; 2],
        goes_left: bool,
        home: Option<Rect>,
        is_grouped: bool,
    ) -> Option<Rect> {
        let sides = if goes_left { -TRIES } else { 0 }..=TRIES;
        let mut steps: Vec<_> = (0..=TRIES).flat_map(|down| sides.clone().map(move |side| [side, down])).collect();
        // To the right first when both sides are as good.
        steps.sort_by_key(|[side, down]| (side.abs() * STEP[0] + down * STEP[1] * FURTHER, *side < 0));
        let place =
            |[side, down]: [i64; 2]| Rect::new([best[0] + side * STEP[0], best[1] + way * down * STEP[1]], size);
        steps.into_iter().map(place).find(|place| {
            let around = if is_grouped { place.wider(PAD) } else { *place };
            self.is_free(*place, home.map_or(around, |home| home.with(around)), home)
        })
    }

    /// Whether nothing is in the way of a box at `place`, and of the space that it `claim`s with its group. `home` is that
    /// group as it is now.
    fn is_free(&self, place: Rect, claim: Rect, home: Option<Rect>) -> bool {
        self.nodes.iter().map(Node::rect).all(|there| match home {
            Some(home) if there == home => true,
            Some(home) if home.contains(there) => !place.wider(GAP).overlaps(there),
            // A group around the group.
            Some(home) if there.contains(home) && there.contains(claim) => true,
            _ => !claim.wider(GAP).overlaps(there),
        })
    }

    /// Adds an arrow.
    pub fn connect(&mut self, id: String, [from_node, to_node]: [String; 2], text: &str) {
        let mut edge = Edge { id, from_node, to_node, rest: Map::new() };
        edge.set_words(text);
        self.edges.push(edge);
        self.aim(self.edges.len() - 1);
    }

    /// Lets the arrows of boxes that somebody moved find their sides again. An arrow of the owner's only turns when its sides
    /// were the ones that it gets here too, and `is_ours` knows the others.
    pub fn turn_arrows(&mut self, old: &Self, is_ours: impl Fn(&str) -> bool) {
        let is_moved = |id: &String| {
            let [before, now] = [old, &*self].map(|canvas| canvas.node(id).map(Node::rect));
            before.is_some() && before != now
        };
        let was_aimed = |edge: &Edge| {
            let mut aimed = old.clone();
            let at = old.edges.iter().position(|old| old.id == edge.id);
            at.is_some_and(|at| {
                aimed.aim(at);
                aimed.edges[at] == old.edges[at]
            })
        };
        let turns = |edge: &Edge| {
            (is_moved(&edge.from_node) || is_moved(&edge.to_node)) && (is_ours(&edge.id) || was_aimed(edge))
        };
        let turned: Vec<_> = (0..self.edges.len()).filter(|at| turns(&self.edges[*at])).collect();
        turned.into_iter().for_each(|at| self.aim(at));
    }

    /// Puts an arrow on the sides that face each other. When something is between the two, it goes around that.
    pub fn aim(&mut self, at: usize) {
        let Edge { from_node, to_node, .. } = &self.edges[at];
        let (Some(start), Some(end)) = (self.node(from_node), self.node(to_node)) else { return };
        let (a, b) = (start.rect(), end.rect());
        let (from_side, to_side) = if b.y >= a.bottom {
            ("bottom", "top")
        } else if b.bottom <= a.y {
            ("top", "bottom")
        } else if b.x >= a.right {
            ("right", "left")
        } else {
            ("left", "right")
        };
        let line = [a.side(from_side), b.side(to_side)];
        let others = self.nodes.iter().filter(|node| !node.is_group() && node.id != *from_node && node.id != *to_node);
        let is_blocked = others.map(Node::rect).any(|rect| rect.is_hit_by(line))
            || self.edges[..at].iter().any(|edge| edge.from_node == *to_node && edge.to_node == *from_node);
        let (from_side, to_side) = match (is_blocked, from_side) {
            (false, _) => (from_side, to_side),
            (true, "bottom" | "top") => ("right", "right"),
            (true, _) => ("bottom", "bottom"),
        };
        let rest = &mut self.edges[at].rest;
        rest.insert("fromSide".into(), from_side.into());
        rest.insert("toSide".into(), to_side.into());
    }
}

impl Node {
    fn new(id: String, kind: &str, field: &str, text: &str, place: Rect) -> Self {
        let rest = [(field.to_owned(), text.into())].into_iter().collect();
        let Rect { x, y, right, bottom } = place;
        Self { id, kind: kind.into(), x, y, width: right - x, height: bottom - y, rest }
    }

    pub fn is_group(&self) -> bool {
        self.kind == "group"
    }

    /// Whether this is a box with text in it.
    pub fn is_box(&self) -> bool {
        self.kind == "text"
    }

    /// The text of a box, or the name of a group.
    pub fn words(&self) -> &str {
        self.rest.get(self.field()).and_then(Value::as_str).unwrap_or_default()
    }

    pub fn set_words(&mut self, text: &str) {
        self.rest.insert(self.field().into(), text.into());
    }

    fn field(&self) -> &'static str {
        if self.is_group() { "label" } else { "text" }
    }

    fn rect(&self) -> Rect {
        Rect::new([self.x, self.y], [self.width, self.height])
    }

    fn cover(&mut self, more: Rect) {
        let Rect { x, y, right, bottom } = self.rect().with(more);
        (self.x, self.y, self.width, self.height) = (x, y, right - x, bottom - y);
    }
}

impl Edge {
    pub fn words(&self) -> &str {
        self.rest.get("label").and_then(Value::as_str).unwrap_or_default()
    }

    pub fn set_words(&mut self, text: &str) {
        if text.is_empty() {
            self.rest.shift_remove("label");
        } else {
            self.rest.insert("label".into(), text.into());
        }
    }
}

impl Rect {
    fn new([x, y]: [i64; 2], [width, height]: [i64; 2]) -> Self {
        Self { x, y, right: x + width, bottom: y + height }
    }

    fn wider(self, by: i64) -> Self {
        Self { x: self.x - by, y: self.y - by, right: self.right + by, bottom: self.bottom + by }
    }

    fn with(self, other: Self) -> Self {
        Self {
            x: self.x.min(other.x),
            y: self.y.min(other.y),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    fn contains(self, other: Self) -> bool {
        self.with(other) == self
    }

    fn overlaps(self, other: Self) -> bool {
        self.x < other.right && other.x < self.right && self.y < other.bottom && other.y < self.bottom
    }

    /// The middle of one side.
    fn side(self, name: &str) -> [i64; 2] {
        let middle = [i64::midpoint(self.x, self.right), i64::midpoint(self.y, self.bottom)];
        match name {
            "top" => [middle[0], self.y],
            "bottom" => [middle[0], self.bottom],
            "left" => [self.x, middle[1]],
            _ => [self.right, middle[1]],
        }
    }

    /// Whether a straight line goes through it.
    fn is_hit_by(self, [from, to]: [[i64; 2]; 2]) -> bool {
        // The part of the line that is between two sides, first left and right and then top and bottom.
        let (mut start, mut end) = (0.0_f64, 1.0_f64);
        for (axis, [low, high]) in [[self.x, self.right], [self.y, self.bottom]].into_iter().enumerate() {
            let (from, way) = (from[axis] as f64, (to[axis] - from[axis]) as f64);
            let [a, b] = [low, high].map(|side| (side as f64 - from) / way);
            if way == 0.0 {
                if from <= low as f64 || from >= high as f64 {
                    return false;
                }
            } else {
                (start, end) = (start.max(a.min(b)), end.min(a.max(b)));
            }
        }
        start < end
    }
}

/// How high a box has to be for its text.
pub(crate) fn height(text: &str) -> i64 {
    let width = |word: &str| word.chars().map(|char| if char >= '\u{2e80}' { 2 } else { 1 }).sum::<usize>();
    let lines = text.split('\n').map(|line| {
        let (mut lines, mut used) = (1, 0);
        for word in line.split_whitespace().map(width) {
            if used > 0 && used + 1 + word > LETTERS {
                (lines, used) = (lines + 1, 0);
            }
            used += word + usize::from(used > 0);
            // A word that is too long goes on.
            (lines, used) = (lines + used.saturating_sub(1) / LETTERS, used.saturating_sub(1) % LETTERS + 1);
        }
        lines
    });
    LINE * lines.sum::<usize>() as i64 + 36
}
