//! Copies, which thing lies on top, and things that go together.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::{
    drawing::Drawing,
    shape::{Point, Rect},
    thing::{Kind, Thing},
};

/// Where to put something among the things that it lies on or under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Front,
    /// Over the next thing that covers a part of it.
    Forward,
    Backward,
    Back,
}

impl Drawing {
    /// Copies things, and puts the copies this far from them. An arrow between two of them connects the copies, and one to
    /// something else comes loose. `name` has to be new, and the ids of the copies begin with it. This gives those of what is
    /// selected then.
    pub fn duplicate(&mut self, ids: &[String], by: Point, name: &str) -> Vec<String> {
        let all = self.together(ids);
        let known: HashSet<_> = all.iter().map(String::as_str).collect();
        let is_in = |id: &str| known.contains(id);
        let olds: Vec<Thing> = {
            let goes_along = |thing: &&Thing| is_in(thing.holder().unwrap_or(thing.id()));
            self.things().filter(goes_along).cloned().collect()
        };
        let Some(top) = olds.last().map(|thing| thing.id().to_owned()) else { return Vec::new() };
        let mut new: HashMap<String, String> = HashMap::new();
        for (at, old) in olds.iter().enumerate() {
            let id = match old.holder().and_then(|holder| new.get(holder)) {
                Some(holder) => format!("{holder}-text"),
                None => format!("{name}-{}", at + 1),
            };
            new.insert(old.id().to_owned(), self.free_id(&id));
        }
        let mut bundles: HashMap<String, String> = HashMap::new();
        let mut order = Vec::new();
        let mut above = top;
        for old in &olds {
            let mut copy = old.clone();
            let id = new[old.id()].clone();
            copy.set("id", id.clone());
            copy.set("index", Value::Null);
            copy.set("boundElements", Vec::<Value>::new());
            for field in ["containerId", "frameId"] {
                if let Some(same) = old.text_field(field).and_then(|there| new.get(there)) {
                    copy.set(field, same.clone());
                }
            }
            for (field, end) in ["startBinding", "endBinding"].into_iter().zip(old.ends()) {
                match end.map(|end| new.get(end)) {
                    Some(Some(end)) => copy.alter(field, |there| there["elementId"] = end.as_str().into()),
                    Some(None) => copy.set(field, Value::Null),
                    None => {}
                }
            }
            let names = old.bundles().map(|bundle| {
                let count = bundles.len() + 1;
                Value::from(bundles.entry(bundle.to_owned()).or_insert_with(|| format!("{name}-b{count}")).clone())
            });
            let names: Vec<_> = names.collect();
            copy.set("groupIds", names);
            copy.shift(by);
            self.add(copy, None);
            order.push((id.clone(), std::mem::replace(&mut above, id)));
        }
        self.stack(&order);
        for old in &olds {
            self.bind(&new[old.id()]);
        }
        let copied: Vec<_> = all.iter().map(|id| new[id].clone()).collect();
        let known: HashSet<_> = copied.iter().map(String::as_str).collect();
        let is_apart = |id: &&String| self.thing(id).and_then(Thing::group).is_none_or(|group| !known.contains(group));
        self.join_each(&copied.iter().filter(is_apart).cloned().collect::<Vec<_>>());
        ids.iter().filter_map(|id| new.get(id).cloned()).collect()
    }

    /// Puts things over or under others. What is in the frame of a group stays in there, so it only goes over or under the rest
    /// of the group.
    pub fn layer(&mut self, ids: &[String], layer: Layer) {
        let all = self.together(ids);
        let known: HashSet<_> = all.iter().map(String::as_str).collect();
        let is_moving = |thing: &Thing| known.contains(thing.holder().unwrap_or(thing.id()));
        let frames: HashSet<_> = all.iter().map(|id| self.thing(id).and_then(Thing::group)).collect();
        // They are all in one frame that stays where it is, or they are anywhere.
        let frame = frames.into_iter().next().flatten().filter(|frame| {
            let is_same = |id: &String| self.thing(id).and_then(Thing::group) == Some(frame);
            all.iter().all(is_same)
        });
        let order: Vec<&Thing> = self.things().collect();
        let rest: Vec<_> = order.iter().copied().filter(|thing| !is_moving(thing)).collect();
        let is_beside = |thing: &Thing| frame.is_none() || thing.group() == frame;
        let bounds: Vec<Rect> = all.iter().filter_map(|id| Some(self.thing(id)?.bounds())).collect();
        let covers = |thing: &Thing| {
            let there = thing.bounds();
            thing.holder().is_none() && bounds.iter().any(|bounds| bounds.overlaps(there))
        };
        let places: HashMap<_, _> = order.iter().enumerate().map(|(at, thing)| (thing.id(), at)).collect();
        let place = |thing: &Thing| places.get(thing.id()).copied();
        let moving = || order.iter().enumerate().filter(|(_, thing)| is_moving(thing)).map(|(at, _)| at);
        let (Some(lowest), Some(highest)) = (moving().min(), moving().max()) else { return };
        // With its text, which lies right above it.
        let above = |thing: &Thing| self.label(thing.id()).map_or(thing.id(), Thing::id).to_owned();
        let below = |thing: &Thing| {
            let at = rest.iter().position(|other| other.id() == thing.id()).unwrap_or_default();
            at.checked_sub(1).map_or(String::new(), |at| rest[at].id().to_owned())
        };
        let beside = || rest.iter().copied().filter(|thing| is_beside(thing));
        let target = match layer {
            Layer::Front => beside().next_back().map(|thing| thing.id().to_owned()),
            Layer::Back => beside().next().map(below),
            Layer::Forward => beside().find(|thing| place(thing) > Some(highest) && covers(thing)).map(above),
            Layer::Backward => beside().rev().find(|thing| place(thing) < Some(lowest) && covers(thing)).map(below),
        };
        let Some(target) = target else { return };
        let moving: Vec<_> = moving().map(|at| order[at].id().to_owned()).collect();
        self.pile_up(moving, target);
    }

    /// Puts things right above another one, in this order.
    fn pile_up(&mut self, ids: Vec<String>, mut below: String) {
        let order = ids.into_iter().map(|id| (id.clone(), std::mem::replace(&mut below, id)));
        self.put_above(&order.collect::<Vec<_>>());
    }

    /// Lets things go together from now on: a press on one of them selects all. This is what ⌘G does in Excalidraw. The frame of
    /// a group isn't one of them. `name` has to be new.
    pub fn bundle(&mut self, ids: &[String], name: &str) {
        let is_frame = |id: &String| self.thing(id).is_some_and(|thing| thing.kind() == Kind::Group);
        let ids: Vec<_> = ids.iter().filter(|id| !is_frame(id)).cloned().collect();
        let all = self.together(&ids);
        if all.len() < 2 {
            return;
        }
        let known: HashSet<_> = all.iter().map(String::as_str).collect();
        let parts: Vec<_> = {
            let is_in = |thing: &&Thing| known.contains(thing.holder().unwrap_or(thing.id()));
            self.things().filter(is_in).map(|thing| thing.id().to_owned()).collect()
        };
        // Nothing else lies between them, as Excalidraw wants it. The topmost one stays.
        let known: HashSet<_> = parts.iter().map(String::as_str).collect();
        let mut below = parts.last().map_or("", String::as_str);
        while known.contains(below) {
            below = self.below(below).unwrap_or_default();
        }
        let below = below.to_owned();
        self.pile_up(parts.clone(), below);
        for id in parts {
            self.change(&id, |thing| {
                let names = thing.bundles().chain([name]).map(Value::from).collect::<Vec<_>>();
                thing.set("groupIds", names);
            });
        }
    }

    /// Lets what goes together go apart again. A bundle in that one stays.
    pub fn unbundle(&mut self, ids: &[String]) {
        for id in self.together(ids) {
            let label = self.label(&id).map(|label| label.id().to_owned());
            for id in [Some(id), label].into_iter().flatten() {
                self.change(&id, |thing| {
                    let mut names: Vec<_> = thing.bundles().map(Value::from).collect();
                    names.pop();
                    thing.set("groupIds", names);
                });
            }
        }
    }

    /// Everything that goes together with one of these, but not what is only in the same frame.
    pub(crate) fn mates(&self, ids: &[String]) -> Vec<String> {
        let bundles: HashSet<_> = ids.iter().filter_map(|id| self.thing(id)?.bundles().last()).collect();
        // In the order in which they were chosen, and then the others.
        let mut all: Vec<_> = ids.iter().filter(|id| self.thing(id).is_some()).cloned().collect();
        if !bundles.is_empty() {
            let known: HashSet<_> = ids.iter().map(String::as_str).collect();
            let is_mate = |thing: &&Thing| {
                let is_with = thing.bundles().last().is_some_and(|bundle| bundles.contains(bundle));
                is_with && thing.holder().is_none() && !known.contains(thing.id())
            };
            all.extend(self.things().filter(is_mate).map(|thing| thing.id().to_owned()));
        }
        all
    }
}
