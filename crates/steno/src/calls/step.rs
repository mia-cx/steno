//! What somebody changes on a whiteboard, one small step at a time.
//!
//! The owner and a model change the same board, and neither waits for the other. So a change never comes as a whole board,
//! which would take back what the other did. It only says what is different.
use serde_json::{Map, Value, json};
use steno_notes::Whiteboard;

/// The boxes, groups and arrows that are different, each with how it was and how it is now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    nodes: Vec<Piece>,
    edges: Vec<Piece>,
    /// The boxes at the ends of those arrows. A new arrow needs both, also when a model took one away meanwhile.
    ends: Vec<Thing>,
    /// It takes something back, so it gives way to whatever is newer.
    gives_way: bool,
    /// What the owner is still typing in, and its text from before.
    typing: Option<[String; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
struct Piece {
    before: Option<Thing>,
    after: Option<Thing>,
}

type Thing = Map<String, Value>;

/// The canvas file of a board.
pub fn file(board: &Whiteboard) -> Value {
    serde_json::from_str(&board.canvas()).expect("a canvas is always JSON")
}

/// The boxes and groups, or the arrows.
pub fn things<'a>(file: &'a Value, what: &str) -> impl Iterator<Item = &'a Thing> {
    file.get(what).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object)
}

pub fn text<'a>(thing: &'a Thing, field: &str) -> &'a str {
    thing.get(field).and_then(Value::as_str).unwrap_or_default()
}

fn list<'a>(file: &'a mut Value, what: &str) -> &'a mut Vec<Value> {
    file[what].as_array_mut().expect("a board has both")
}

impl Piece {
    fn id(&self) -> &str {
        self.after.as_ref().or(self.before.as_ref()).map_or("", |thing| text(thing, "id"))
    }
}

impl Step {
    pub fn between(before: &Value, after: &Value) -> Self {
        let pieces = |what: &str| -> Vec<Piece> {
            let find = |file: &Value, id: &str| things(file, what).find(|thing| text(thing, "id") == id).cloned();
            let gone = things(before, what).map(|thing| (Some(thing.clone()), find(after, text(thing, "id"))));
            let new = things(after, what).filter(|thing| find(before, text(thing, "id")).is_none());
            let all = gone.chain(new.map(|thing| (None, Some(thing.clone()))));
            all.filter(|(before, after)| before != after).map(|(before, after)| Piece { before, after }).collect()
        };
        let (nodes, edges) = (pieces("nodes"), pieces("edges"));
        let is_end = |node: &&Thing| {
            let mut ends = edges.iter().flat_map(|edge| edge.before.iter().chain(&edge.after));
            ends.any(|edge| ["fromNode", "toNode"].iter().any(|end| text(edge, end) == text(node, "id")))
        };
        let mut ends: Vec<Thing> = things(after, "nodes").filter(is_end).cloned().collect();
        let more = things(before, "nodes").filter(is_end);
        let more: Vec<_> = more.filter(|node| ends.iter().all(|end| text(end, "id") != text(node, "id"))).collect();
        ends.extend(more.into_iter().cloned());
        Self { nodes, edges, ends, ..Self::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }

    /// Whether it makes the box with this id.
    pub fn adds(&self, id: &str) -> bool {
        self.nodes.iter().any(|piece| piece.before.is_none() && piece.id() == id)
    }

    /// Takes this back, or does it again after that. What changed since stays.
    pub fn undone(self) -> Self {
        let turn = |pieces: Vec<Piece>| {
            pieces.into_iter().map(|Piece { before, after }| Piece { before: after, after: before }).collect()
        };
        Self { nodes: turn(self.nodes), edges: turn(self.edges), ends: self.ends, gives_way: true, typing: None }
    }

    /// Does the same on a board that may look different by now.
    pub fn apply(&self, file: &mut Value) {
        // Undo brings no box back that somebody else took away since.
        for edge in self.edges.iter().filter(|edge| edge.before.is_none() && !self.gives_way) {
            for end in ["fromNode", "toNode"].map(|end| text(edge.after.as_ref().expect("it is new"), end)) {
                let is_there = things(file, "nodes").any(|node| text(node, "id") == end);
                let node = self.ends.iter().find(|node| text(node, "id") == end);
                add(file, "nodes", node.filter(|_| !is_there));
            }
        }
        for (what, pieces) in [("nodes", &self.nodes), ("edges", &self.edges)] {
            for piece in pieces {
                let id = piece.id();
                let there = list(file, what).iter_mut().filter_map(Value::as_object_mut);
                match (there.into_iter().find(|thing| text(thing, "id") == id), &piece.before, &piece.after) {
                    (None, _, None) => {}
                    (Some(there), before, None) => {
                        if !self.gives_way || before.as_ref() == Some(there) {
                            list(file, what).retain(|thing| thing["id"] != id);
                        }
                    }
                    (None, before, Some(after)) => {
                        // Somebody took a box away that was only moved here. That has nothing of the owner in it.
                        let only_moved = before.as_ref().is_some_and(|before| {
                            let mut rest = after.keys().filter(|field| !["x", "y"].contains(&&***field));
                            rest.all(|field| before.get(field) == after.get(field))
                        });
                        let is_newer = self.gives_way && before.is_some();
                        add(file, what, (!only_moved && !is_newer).then_some(after));
                    }
                    (Some(there), before, Some(after)) => {
                        let nothing = Thing::new();
                        let before = before.as_ref().unwrap_or(&nothing);
                        for field in before.keys().chain(after.keys()) {
                            let is_newer = self.gives_way && there.get(field) != before.get(field);
                            match after.get(field) {
                                now if is_newer || before.get(field) == now => {}
                                Some(now) => drop(there.insert(field.clone(), now.clone())),
                                None => drop(there.remove(field)),
                            }
                        }
                    }
                }
            }
        }
        let ids: Vec<String> = things(file, "nodes").map(|node| text(node, "id").to_owned()).collect();
        list(file, "edges")
            .retain(|edge| ["fromNode", "toNode"].iter().all(|end| ids.iter().any(|id| edge[end] == **id)));
    }

    /// The same on the board itself. Nothing changes when it isn't a board any more after this.
    pub fn apply_to(&self, board: &mut Whiteboard) -> steno_notes::Result<()> {
        let mut file = file(board);
        self.apply(&mut file);
        board.edit(&file.to_string(), self.typing.clone())
    }
}

/// One edit of a text, from its first letter to its last. Every letter goes to the Engine at once, and all of them together
/// are one thing to undo.
pub struct Typing {
    pub id: String,
    before: String,
    /// All of it so far.
    all: Option<Step>,
}

impl Typing {
    pub fn new(id: &str, before: &str) -> Self {
        Self { id: id.into(), before: before.into(), all: None }
    }

    /// What the text in the field changes on the board as it is now.
    pub fn types(&mut self, file: &Value, words: &str) -> Step {
        let mut before = file.clone();
        // From the beginning, so a box that needs less room again gets its old size.
        self.all.take().into_iter().for_each(|all| all.undone().apply(&mut before));
        let after = owner::writes(&before, &self.id, words);
        self.all = Some(Step::between(&before, &after));
        Step { typing: Some([self.id.clone(), self.before.clone()]), ..Step::between(file, &after) }
    }

    /// All of it as one step, when they typed at all. The Engine still has to hear that they are done, with an empty step.
    pub fn done(self) -> Option<Step> {
        self.all
    }
}

/// Groups lie below everything else, so they come first.
fn add(file: &mut Value, what: &str, thing: Option<&Thing>) {
    if let Some(thing) = thing {
        let list = list(file, what);
        let at = if text(thing, "type") == "group" { 0 } else { list.len() };
        list.insert(at, Value::Object(thing.clone()));
    }
}

/// What the owner does with the mouse and the keyboard. Each gives the file as it is after that.
pub mod owner {
    use super::*;

    fn changed(file: &Value, what: &str, id: &str, change: impl FnMut(&mut Thing)) -> Value {
        let mut file = file.clone();
        let thing = list(&mut file, what).iter_mut().filter_map(Value::as_object_mut).find(|it| text(it, "id") == id);
        thing.into_iter().for_each(change);
        file
    }

    pub fn moves(file: &Value, ids: &[String], by: [i64; 2]) -> Value {
        ids.iter().fold(file.clone(), |file, id| {
            changed(&file, "nodes", id, |node| {
                for (field, by) in ["x", "y"].into_iter().zip(by) {
                    node.insert(field.into(), (number(node, field) + by).into());
                }
            })
        })
    }

    fn number(thing: &Thing, field: &str) -> i64 {
        thing.get(field).and_then(Value::as_i64).unwrap_or_default()
    }

    /// Left, top, right and bottom.
    fn sides(thing: &Thing) -> [i64; 4] {
        let [x, y, width, height] = ["x", "y", "width", "height"].map(|field| number(thing, field));
        [x, y, x + width, y + height]
    }

    /// Writes in a box or on an arrow, or gives a group another name. A box grows with its text, and the groups around it
    /// grow with the box.
    pub fn writes(file: &Value, id: &str, words: &str) -> Value {
        let Some(node) = things(file, "nodes").find(|node| text(node, "id") == id) else {
            return changed(file, "edges", id, |edge| match words {
                "" => drop(edge.remove("label")),
                words => drop(edge.insert("label".into(), words.into())),
            });
        };
        if text(node, "type") == "group" {
            return changed(file, "nodes", id, |group| drop(group.insert("label".into(), words.into())));
        }
        let [left, top, right, bottom] = sides(node);
        let height = Whiteboard::height(words).max(bottom - top);
        let after = changed(file, "nodes", id, |node| {
            node.extend([("text".into(), words.into()), ("height".into(), height.into())]);
        });
        let holds = |group: &&Thing| {
            let [x, y, end, low] = sides(group);
            text(group, "type") == "group" && x <= left && y <= top && right <= end && bottom <= low
        };
        let mut around: Vec<_> = things(file, "nodes").filter(holds).collect();
        around.sort_by_key(|group| number(group, "height"));
        let mut low = top + height;
        around.into_iter().fold(after, |file, group| {
            // One that was too tight already only has to hold the box.
            let room = Whiteboard::PAD.min(sides(group)[3] - bottom);
            low = sides(group)[3].max(low + room);
            changed(&file, "nodes", text(group, "id"), |group| {
                group.insert("height".into(), (low - number(group, "y")).into());
            })
        })
    }

    pub fn adds_box(file: &Value, id: &str, [x, y]: [i64; 2]) -> Value {
        let mut file = file.clone();
        let (width, height) = (Whiteboard::WIDTH, Whiteboard::height(""));
        let node = json!({ "id": id, "type": "text", "text": "", "x": x, "y": y, "width": width, "height": height });
        list(&mut file, "nodes").push(node);
        file
    }

    /// An arrow between these sides. One that is there already stays as it is.
    pub fn connects(file: &Value, id: &str, [from, to]: [&str; 2], [from_side, to_side]: [&str; 2]) -> Value {
        let is_it = |edge: &Thing| text(edge, "fromNode") == from && text(edge, "toNode") == to;
        let mut file = file.clone();
        if from != to && !things(&file, "edges").any(is_it) {
            let edge = json!({ "id": id, "fromNode": from, "fromSide": from_side, "toNode": to, "toSide": to_side });
            list(&mut file, "edges").push(edge);
        }
        file
    }

    /// A box goes with its arrows, and a group leaves its boxes.
    pub fn deletes(file: &Value, id: &str) -> Value {
        let mut file = file.clone();
        list(&mut file, "nodes").retain(|node| node["id"] != id);
        list(&mut file, "edges").retain(|edge| ["id", "fromNode", "toNode"].iter().all(|field| edge[field] != id));
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::collections::{BTreeMap, VecDeque};
    use steno_core::{
        transcript::{SourceId, TurnId},
        word_lists::WordLists,
    };
    use steno_notes::{Call, Notes, Request, Said};

    /// The generator that Knuth gives for MMIX. The upper bits are the random ones.
    struct Random(u64);

    impl Random {
        fn below(&mut self, most: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize % most
        }

        fn one_of(&mut self, all: &[String]) -> Option<String> {
            (!all.is_empty()).then(|| all[self.below(all.len())].clone())
        }
    }

    /// What the owner wants of one thing.
    #[derive(Clone, Debug, Default, PartialEq)]
    struct Wanted {
        words: Option<String>,
        place: Option<[i64; 2]>,
        /// They deleted it, or they made it.
        is_there: Option<bool>,
    }

    impl Wanted {
        fn then(&mut self, new: Self) {
            self.is_there = new.is_there.or(self.is_there);
            self.words = new.words.or(self.words.take());
            self.place = new.place.or(self.place);
        }
    }

    fn next(board: &Whiteboard, until: usize) -> Option<Request> {
        let lists = WordLists::default();
        let said = |number: usize| Said {
            turn: TurnId { source: SourceId(0), number: number as u32 },
            start: number as u64,
            speaker: "Ann",
            text: "The shop sends every order to the office.",
        };
        let turns: Vec<_> = (0..until).map(said).collect();
        board.next(&Call { turns: &turns, lists: &lists, language: None, room: 4096 }, &Notes::default())
    }

    fn ids(file: &Value, what: &str, kind: &str) -> Vec<String> {
        let is_it = |thing: &&Thing| kind.is_empty() || text(thing, "type") == kind;
        things(file, what).filter(is_it).map(|thing| text(thing, "id").to_owned()).collect()
    }

    fn find<'a>(file: &'a Value, id: &str) -> Option<&'a Thing> {
        things(file, "nodes").chain(things(file, "edges")).find(|thing| text(thing, "id") == id)
    }

    fn words(thing: &Thing) -> String {
        let field = if text(thing, "type") == "text" { "text" } else { "label" };
        text(thing, field).into()
    }

    fn place_of(thing: &Thing) -> [i64; 2] {
        ["x", "y"].map(|field| thing[field].as_f64().unwrap() as i64)
    }

    fn board(nodes: Value, edges: Value) -> Value {
        json!({ "nodes": nodes, "edges": edges })
    }

    fn a_box(id: &str, words: &str, [x, y, width, height]: [i64; 4]) -> Value {
        json!({ "id": id, "type": "text", "text": words, "x": x, "y": y, "width": width, "height": height })
    }

    fn group(id: &str, [x, y, width, height]: [i64; 4]) -> Value {
        json!({ "id": id, "type": "group", "label": id, "x": x, "y": y, "width": width, "height": height })
    }

    fn heights(file: &Value) -> Vec<i64> {
        things(file, "nodes").map(|node| node["height"].as_i64().unwrap()).collect()
    }

    #[test]
    fn a_group_grows_with_the_text_in_it_and_both_get_their_old_size_back() {
        let nodes = json!([
            group("outer", [-30, -30, 380, 500]),
            group("inner", [0, 0, 320, 120]),
            group("other", [900, 0, 320, 120]),
            a_box("a", "Shop", [30, 30, 260, 60]),
        ]);
        let mut file = board(nodes, json!([]));
        let before = file.clone();
        let long = "A long text that needs more than one line in its box, and then some more lines after that one";
        let height = Whiteboard::height(long);
        let mut typing = Typing::new("a", "Shop");
        for words in ["A", long, "A long text that needs more than one line", long] {
            typing.types(&file, words).apply(&mut file);
            let height = Whiteboard::height(words);
            assert_eq!(heights(&file), [500, height + 60, 120, height], "{words}");
        }
        assert!(height > 100);
        let all = typing.done().unwrap();
        let undone = all.undone();
        undone.apply(&mut file);
        assert_eq!(file, before);
        undone.undone().apply(&mut file);
        assert_eq!(heights(&file), [500, height + 60, 120, height]);
    }

    /// The model goes on while the owner thinks about it.
    #[test]
    fn undo_leaves_what_is_newer() {
        let nodes = json!([group("g", [0, 0, 320, 120]), a_box("a", "Shop", [30, 30, 260, 60])]);
        let before = board(nodes, json!([{ "id": "e", "fromNode": "a", "toNode": "b", "label": "order" }]));
        let mut before = before;
        before["nodes"].as_array_mut().unwrap().push(a_box("b", "Mail", [900, 0, 260, 60]));
        let long = "A long text that needs more than one line in its box";
        let wrote = owner::writes(&before, "a", long);
        let undone = |after: &Value| Step::between(&before, after).undone();

        // Another box came into the group, so that is higher than the owner's text made it.
        let mut now = wrote.clone();
        now["nodes"][0]["height"] = 400.into();
        undone(&wrote).apply(&mut now);
        assert_eq!((heights(&now), &now["nodes"][1]["text"]), (vec![400, 60, 60], &json!("Shop")));
        // A text that somebody changed after the owner did.
        let mut now = wrote.clone();
        now["nodes"][1]["text"] = "Till".into();
        undone(&wrote).apply(&mut now);
        assert_eq!(now["nodes"][1]["text"], "Till");
        // A box that they moved and that has a new place since, or is gone.
        let moved = owner::moves(&before, &["b".into()], [10, 10]);
        let mut now = moved.clone();
        now["nodes"][2]["x"] = 5.into();
        undone(&moved).apply(&mut now);
        assert_eq!((&now["nodes"][2]["x"], &now["nodes"][2]["y"]), (&json!(5), &json!(0)));
        let mut now = owner::deletes(&wrote, "a");
        undone(&wrote).apply(&mut now);
        assert!(find(&now, "a").is_none());
        // An arrow that they deleted comes back only between boxes that are still there.
        let deleted = owner::deletes(&before, "e");
        let mut now = owner::deletes(&deleted, "b");
        undone(&deleted).apply(&mut now);
        assert!(find(&now, "b").is_none() && find(&now, "e").is_none());
        // A box that they added, with a text since.
        let added = owner::adds_box(&before, "c", [0, 700]);
        let mut now = owner::writes(&added, "c", "Bank");
        undone(&added).apply(&mut now);
        assert!(find(&now, "c").is_some());
        // One that they deleted, and that is there again.
        let deleted = owner::deletes(&before, "e");
        let mut now = before.clone();
        now["edges"][0]["label"] = "bill".into();
        let again = now.clone();
        undone(&deleted).apply(&mut now);
        assert_eq!(now, again);
    }

    /// The owner works in the window with what they saw last, while a model answers and nothing arrives at once. All that they
    /// did stays, all that they took back is gone, and nobody loses what a model did meanwhile.
    #[test]
    fn whatever_comes_in_between_what_the_owner_did_stays() {
        let (mut answers, mut undone, mut late) = (0, 0, 0);
        for seed in 0..400 {
            let mut random = Random(seed);
            let mut board = Whiteboard::new("a plan");
            let mut shown = file(&board);
            let mut on_the_way: VecDeque<Step> = VecDeque::new();
            // With what they wanted before that.
            let mut done: Vec<(Step, BTreeMap<String, Option<Wanted>>)> = Vec::new();
            let mut wanted: BTreeMap<String, Wanted> = BTreeMap::new();
            // What the model made, until somebody takes it away.
            let mut made: Vec<String> = Vec::new();
            for round in 1..60 {
                let view = shown.clone();
                let (boxes, edges) = (ids(&view, "nodes", "text"), ids(&view, "edges", ""));
                let new = format!("mine-{round}");
                let mut wants = BTreeMap::new();
                let after = match random.below(12) {
                    0 => random.one_of(&boxes).map(|id| {
                        let by = [random.below(400) as i64 - 200, random.below(400) as i64 - 200];
                        let after = owner::moves(&view, std::slice::from_ref(&id), by);
                        let place = (by != [0, 0]).then(|| place_of(find(&after, &id).unwrap()));
                        wants.insert(id, Wanted { place, ..Wanted::default() });
                        after
                    }),
                    1 => random.one_of(&edges).map(|id| {
                        let words = format!("Mine {round}");
                        wants.insert(
                            id.clone(),
                            Wanted { words: Some(words.clone()), is_there: Some(true), place: None },
                        );
                        owner::writes(&view, &id, &words)
                    }),
                    2 | 8 => random.one_of(&boxes).map(|id| {
                        let words = format!("Mine {round}");
                        let after = owner::writes(&view, &id, &words);
                        wants.insert(id, Wanted { words: Some(words), is_there: Some(true), place: None });
                        after
                    }),
                    3 => {
                        let at = [random.below(900) as i64, random.below(900) as i64];
                        wants.insert(new.clone(), Wanted { place: Some(at), is_there: Some(true), words: None });
                        Some(owner::adds_box(&view, &new, at))
                    }
                    4 => random.one_of(&boxes).map(|id| {
                        wants.insert(id.clone(), Wanted { is_there: Some(false), ..Wanted::default() });
                        for edge in things(&view, "edges")
                            .filter(|edge| text(edge, "fromNode") == id || text(edge, "toNode") == id)
                        {
                            wants
                                .insert(text(edge, "id").into(), Wanted { is_there: Some(false), ..Wanted::default() });
                        }
                        owner::deletes(&view, &id)
                    }),
                    5 => random.one_of(&edges).map(|id| {
                        wants.insert(id.clone(), Wanted { is_there: Some(false), ..Wanted::default() });
                        owner::deletes(&view, &id)
                    }),
                    6 => random.one_of(&boxes).zip(random.one_of(&boxes)).map(|(from, to)| {
                        let after = owner::connects(&view, &new, [&from, &to], ["bottom", "top"]);
                        if find(&after, &new).is_some() {
                            wants.insert(new.clone(), Wanted { is_there: Some(true), ..Wanted::default() });
                        }
                        after
                    }),
                    // They take back the last thing that they did.
                    7 => done.pop().map(|(step, before)| {
                        let step = step.undone();
                        step.apply(&mut shown);
                        for (id, before) in before {
                            let is_mine = id.starts_with("mine");
                            assert!(!is_mine || before.is_some() || find(&shown, &id).is_none(), "{id}: {shown:#}");
                            match before {
                                Some(before) => drop(wanted.insert(id, before)),
                                None => drop(wanted.remove(&id)),
                            }
                        }
                        on_the_way.push_back(step);
                        undone += 1;
                        view.clone()
                    }),
                    // A model answers what it was asked about the board of this moment.
                    _ => {
                        if let Some(request) = next(&board, round) {
                            let id = |random: &mut Random| ["1", "2", "3", "4", "a", "b", "c"][random.below(7)];
                            let words = ["Shop", "Office", "Bank", "Mail", "Stock", "Till", "Van"];
                            let groups = ["", "East"];
                            let new: Vec<_> = (0..random.below(4))
                                .map(|_| json!({ "id": id(&mut random), "text": words[random.below(7)], "group": groups[random.below(2)] }))
                                .collect();
                            let arrows: Vec<_> = (0..random.below(4))
                                .map(|_| json!({ "from": id(&mut random), "to": id(&mut random), "text": "" }))
                                .collect();
                            let gone: Vec<_> = (0..random.below(2)).map(|_| id(&mut random)).collect();
                            let old = file(&board);
                            board
                                .take(&request, &json!({ "boxes": new, "arrows": arrows, "remove": gone }).to_string())
                                .unwrap();
                            let now = file(&board);
                            made.retain(|id| find(&now, id).is_some());
                            made.extend(ids(&now, "nodes", "").into_iter().filter(|id| find(&old, id).is_none()));
                            answers += 1;
                        }
                        None
                    }
                };
                if let Some(after) = after.filter(|after| *after != view) {
                    let step = Step::between(&view, &after);
                    let before = wants.keys().map(|id| (id.clone(), wanted.get(id).cloned())).collect();
                    wants.into_iter().for_each(|(id, new)| wanted.entry(id).or_default().then(new));
                    shown = after;
                    done.push((step.clone(), before));
                    on_the_way.push_back(step);
                }

                // Some of it arrives.
                while random.below(3) > 0
                    && let Some(step) = on_the_way.pop_front()
                {
                    step.apply_to(&mut board).unwrap();
                }
                late += on_the_way.len();
                if random.below(3) == 0 && on_the_way.is_empty() {
                    shown = file(&board);
                    let now = &shown;
                    let told = format!("seed {seed}, round {round}: {now:#}");
                    for (id, Wanted { words: text, place: at, is_there }) in &wanted {
                        let there = find(now, id);
                        match is_there {
                            Some(false) => assert!(there.is_none(), "{id} came back, {told}"),
                            Some(true) if id.starts_with("mine") || text.is_some() => {
                                // An arrow goes with its box.
                                let is_arrow = !id.starts_with("steno") || there.is_none();
                                assert!(there.is_some() || is_arrow, "{id} is gone, {told}");
                            }
                            _ => {}
                        }
                        if let Some(there) = there {
                            assert!(text.as_ref().is_none_or(|text| *text == words(there)), "{id}: {text:?}, {told}");
                            let is_put = at.is_none_or(|at| !there.contains_key("x") || at == place_of(there));
                            assert!(is_put, "{id}: {at:?}, {told}");
                        }
                    }
                    for id in &made {
                        let is_wanted = wanted.get(id).is_none_or(|wanted| wanted.is_there != Some(false));
                        assert!(find(now, id).is_some() || !is_wanted, "{id} of the model is gone, {told}");
                    }
                }
            }
        }
        assert!(answers > 1_000 && undone > 1_000 && late > 1_000, "{answers} {undone} {late}");
    }
}
