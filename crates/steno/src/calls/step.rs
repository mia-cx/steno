//! What somebody changes on a whiteboard, one small step at a time.
//!
//! The owner in the window, Obsidian in the file and a model all change the same board, and nobody waits for the others. So
//! a change never comes as a whole board, which would take back what the others did. It only says what is different.
use serde_json::{Map, Value, json};
use steno_notes::Whiteboard;

/// The boxes, groups and arrows that are different, each with how it was and how it is now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    nodes: Vec<Piece>,
    edges: Vec<Piece>,
    /// The boxes at the ends of those arrows. A new arrow needs both, also when a model took one away meanwhile.
    ends: Vec<Thing>,
}

#[derive(Clone, Debug, PartialEq)]
struct Piece {
    before: Option<Thing>,
    after: Option<Thing>,
}

type Thing = Map<String, Value>;

/// The canvas file of a board.
pub fn file(board: &Whiteboard) -> Value {
    serde_json::from_str(&board.canvas(str::to_owned)).expect("a canvas is always JSON")
}

/// The boxes and groups, or the arrows.
pub fn things<'a>(file: &'a Value, what: &str) -> impl Iterator<Item = &'a Thing> {
    file.get(what).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object)
}

pub fn text<'a>(thing: &'a Thing, field: &str) -> &'a str {
    thing.get(field).and_then(Value::as_str).unwrap_or_default()
}

fn list<'a>(file: &'a mut Value, what: &str) -> &'a mut Vec<Value> {
    let list = &mut file[what];
    if !list.is_array() {
        *list = json!([]);
    }
    list.as_array_mut().expect("it is one now")
}

/// Programs write a whole number in more than one way.
fn is_same(one: Option<&Value>, other: Option<&Value>) -> bool {
    one == other
        || matches!((one, other), (Some(one), Some(other)) if one.is_number() && one.as_f64() == other.as_f64())
}

fn is_alike(one: &Thing, other: &Thing) -> bool {
    one.keys().chain(other.keys()).all(|field| is_same(one.get(field), other.get(field)))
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
            let is_other = |(before, after): &(Option<Thing>, Option<Thing>)| match (before, after) {
                (Some(before), Some(after)) => !is_alike(before, after),
                _ => true,
            };
            all.filter(is_other).map(|(before, after)| Piece { before, after }).collect()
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
        Self { nodes, edges, ends }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }

    /// Takes this back. What others changed since stays.
    pub fn undone(self) -> Self {
        let turn = |pieces: Vec<Piece>| {
            pieces.into_iter().map(|Piece { before, after }| Piece { before: after, after: before }).collect()
        };
        Self { nodes: turn(self.nodes), edges: turn(self.edges), ends: self.ends }
    }

    /// Does the same on a board that may look different by now.
    pub fn apply(&self, file: &mut Value) {
        for edge in self.edges.iter().filter(|edge| edge.before.is_none()) {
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
                    (_, _, None) => list(file, what).retain(|thing| thing["id"] != id),
                    (None, before, Some(after)) => {
                        // Somebody took a box away that was only moved here. That has nothing of the owner in it.
                        let only_moved = before.as_ref().is_some_and(|before| {
                            let rest =
                                after.keys().chain(before.keys()).filter(|field| !["x", "y"].contains(&&***field));
                            rest.into_iter().all(|field| is_same(before.get(field), after.get(field)))
                        });
                        add(file, what, Some(after).filter(|_| !only_moved));
                    }
                    (Some(there), before, Some(after)) => {
                        let nothing = Thing::new();
                        let before = before.as_ref().unwrap_or(&nothing);
                        for field in before.keys().chain(after.keys()) {
                            match after.get(field) {
                                now if is_same(before.get(field), now) => {}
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
        board.edit(&file.to_string(), str::to_owned)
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
                    let now = node.get(field).and_then(Value::as_f64).unwrap_or(0.) as i64;
                    node.insert(field.into(), (now + by).into());
                }
            })
        })
    }

    /// Writes in a box or on an arrow, or gives a group another name. A box grows with its text.
    pub fn writes(file: &Value, id: &str, words: &str) -> Value {
        let file = changed(file, "nodes", id, |node| {
            let is_group = text(node, "type") == "group";
            node.insert(if is_group { "label" } else { "text" }.into(), words.into());
            let height = node.get("height").and_then(Value::as_f64).unwrap_or(0.) as i64;
            if !is_group && Whiteboard::height(words) > height {
                node.insert("height".into(), Whiteboard::height(words).into());
            }
        });
        changed(&file, "edges", id, |edge| match words {
            "" => drop(edge.remove("label")),
            words => drop(edge.insert("label".into(), words.into())),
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

    /// The owner works in the window and in Obsidian, with what they saw last, while a model answers and nothing arrives at
    /// once. All that they did stays, all that they took back is gone, and nobody loses what a model did meanwhile.
    #[test]
    fn whatever_comes_in_between_what_the_owner_did_stays() {
        let (mut answers, mut undone, mut late) = (0, 0, 0);
        for seed in 0..400 {
            let mut random = Random(seed);
            let mut board = Whiteboard::new("a plan");
            // Two places where the owner works, each with what it shows. The second is a file.
            let mut shown = [file(&board), file(&board)];
            let mut base = file(&board);
            let mut on_the_way: VecDeque<Step> = VecDeque::new();
            let mut done: Vec<(Step, BTreeMap<String, Wanted>)> = Vec::new();
            let mut wanted: BTreeMap<String, Wanted> = BTreeMap::new();
            // What the model made, until somebody takes it away.
            let mut made: Vec<String> = Vec::new();
            let mut is_window = true;
            for round in 1..60 {
                let view = shown[usize::from(!is_window)].clone();
                let (boxes, edges) = (ids(&view, "nodes", "text"), ids(&view, "edges", ""));
                let new = format!("mine-{round}");
                let mut wants = BTreeMap::new();
                let after = match random.below(12) {
                    0 => random.one_of(&boxes).map(|id| {
                        let by = [random.below(400) as i64 - 200, random.below(400) as i64 - 200];
                        let after = owner::moves(&view, std::slice::from_ref(&id), by);
                        let place = Some(place_of(find(&after, &id).unwrap())).filter(|_| by != [0, 0]);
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
                    // They take back the last thing that they did in the window.
                    7 if is_window => done.pop().map(|(step, before)| {
                        let step = step.undone();
                        let mut after = shown[0].clone();
                        step.apply(&mut after);
                        for (id, before) in before {
                            wanted.entry(id).or_default().then(before);
                        }
                        // An arrow that comes back brings a box along that they deleted in the other place.
                        for edge in things(&after, "edges") {
                            for end in ["fromNode", "toNode"] {
                                wanted.entry(text(edge, end).into()).or_default().is_there = None;
                            }
                        }
                        shown[0] = after;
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
                    // Only what this changed comes back, and all of what it took away.
                    let before = wants.iter().map(|(id, wants)| {
                        let (now, is_gone) = (find(&view, id), wants.is_there == Some(false));
                        let words = now.filter(|_| is_gone || wants.words.is_some()).map(words);
                        let place = now.filter(|now| is_gone || wants.place.is_some() && now.contains_key("x"));
                        let place = place.filter(|now| now.contains_key("x")).map(place_of);
                        (id.clone(), Wanted { is_there: Some(now.is_some()), words, place })
                    });
                    let before = before.collect();
                    wants.into_iter().for_each(|(id, new)| wanted.entry(id).or_default().then(new));
                    shown[usize::from(!is_window)] = after;
                    if is_window {
                        done.push((step.clone(), before));
                        on_the_way.push_back(step);
                    }
                }

                // Some of it arrives.
                while random.below(3) > 0
                    && let Some(step) = on_the_way.pop_front()
                {
                    step.apply_to(&mut board).unwrap();
                }
                late += on_the_way.len();
                if random.below(3) == 0 && on_the_way.is_empty() {
                    // The file is read before it is written again.
                    let step = Step::between(&base, &shown[1]);
                    step.apply_to(&mut board).unwrap();
                    base = file(&board);
                    shown = [base.clone(), base.clone()];
                    // Nobody works in both at the same moment.
                    is_window = random.below(4) > 0;
                    let now = &shown[0];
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
