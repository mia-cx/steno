//! A board that the owner and agents change together. The owner comes first: no agent changes what they wrote, moves what they
//! put somewhere, or brings back what they threw away.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    drawing::{Drawing, WIDTH},
    hand::Color,
    shape::Rect,
    step::Step,
    thing::{Kind, Thing},
    words::{one_line, words},
};

/// A name is at least this much of an id.
const NAME: usize = 4;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Board {
    drawing: Drawing,
    /// What the owner decided about a thing, with how that was before. When they take it back, an agent can change it again.
    owned: BTreeMap<String, BTreeMap<Trait, Value>>,
    /// The ids of what they made themselves.
    made: BTreeSet<String>,
    /// What they threw away, with its text, in case they want it back.
    gone: BTreeMap<String, String>,
    /// The thing in which they are still writing, with its text from before.
    typing: Option<[String; 2]>,
    /// The texts that they threw away or changed.
    removed: Vec<String>,
    /// The things between which they threw an arrow away.
    cut: Vec<[String; 2]>,
    /// Whether they threw everything away.
    is_emptied: bool,
    id_count: u32,
}

/// What an agent can decide about a thing, as long as the owner didn't.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Trait {
    Text,
    Place,
    Kind,
    Color,
}

impl Trait {
    const ALL: [Self; 4] = [Self::Text, Self::Place, Self::Kind, Self::Color];

    fn of(self, drawing: &Drawing, thing: &Thing) -> Value {
        match self {
            Self::Text => drawing.words(thing.id()).into(),
            // An arrow has its place from its boxes.
            Self::Place if thing.kind() == Kind::Arrow => Value::Null,
            Self::Place => json!([thing.number_of("x"), thing.number_of("y")]),
            Self::Kind => thing.text_of("type").into(),
            Self::Color => json!([thing.get("strokeColor"), thing.get("backgroundColor")]),
        }
    }
}

/// What an agent wants to change, all at once. See [`Board::change`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Change {
    pub boxes: Vec<BoxChange>,
    pub arrows: Vec<ArrowChange>,
    /// Names, and arrows as `b1>b2`.
    pub remove: Vec<String>,
}

/// A box with a name that is there changes, and only in what is given. Any other name makes a new one.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BoxChange {
    pub id: String,
    pub text: Option<String>,
    /// The name of its group. An empty one takes it out of its group.
    pub group: Option<String>,
    /// `box`, `ellipse`, `diamond` or `text`.
    pub kind: Option<String>,
    pub color: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

/// The arrow from one box to another. When it is there already, only its text changes.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ArrowChange {
    pub from: String,
    pub to: String,
    pub text: Option<String>,
}

/// What came of a [`Change`].
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// What is different, for the owner to take back.
    pub step: Step,
    /// The names of the new boxes, each after the one that the agent gave it.
    pub names: Vec<[String; 2]>,
    /// What wasn't done, and why, in words for the agent.
    pub refused: Vec<String>,
}

/// A box that still needs a place.
struct Homeless {
    thing: Thing,
    text: String,
    group: String,
}

impl Board {
    /// A board from a file. Everything on it counts as the owner's.
    pub fn new(drawing: Drawing) -> Self {
        let made = drawing.things().map(|thing| thing.id().to_owned()).collect();
        Self { drawing, made, ..Self::default() }
    }

    pub fn drawing(&self) -> &Drawing {
        &self.drawing
    }

    /// Whether the owner threw everything away. Nobody draws anything then until they do.
    pub fn is_emptied(&self) -> bool {
        self.is_emptied
    }

    /// The texts that the owner threw away or changed. The last one is the newest.
    pub fn removed(&self) -> &[String] {
        &self.removed
    }

    /// The text of something for an agent, without what the owner is still writing there.
    pub fn words(&self, id: &str) -> &str {
        self.typing.as_ref().filter(|[typing, _]| typing == id).map_or(self.drawing.words(id), |[_, before]| before)
    }

    /// Takes over what the owner did. While they type, only the whole edit counts as a change.
    pub fn edit(&mut self, step: &Step) {
        let old = self.drawing.clone();
        step.apply(&mut self.drawing);
        let typed = std::mem::replace(&mut self.typing, step.typing.clone());
        let new = &self.drawing;
        let before = |id: &str| match &typed {
            Some([typed, text]) if typed == id => text.clone(),
            _ => old.words(id).to_owned(),
        };
        let is_done = |id: &str| self.typing.as_ref().is_none_or(|[typing, _]| typing != id);
        // Everything that is different, by its own id or by that of what it is the text of.
        let is_new = |thing: &&Arc<Thing>| !old.shared_thing(thing.id()).is_some_and(|old| Arc::ptr_eq(old, thing));
        let is_old = |thing: &&Arc<Thing>| !new.shared_thing(thing.id()).is_some_and(|new| Arc::ptr_eq(new, thing));
        let all = new.shared().filter(is_new).chain(old.shared().filter(is_old));
        let mut changed: BTreeSet<&str> = all.map(|thing| thing.holder().unwrap_or(thing.id())).collect();
        changed.extend(typed.iter().map(|[id, _]| id.as_str()));

        // What they write again, they want again. So taking back a change leaves nothing behind.
        let is_written = |id: &&str| new.thing(id).is_some_and(|thing| !thing.kind().has_points()) && is_done(id);
        let written = changed.iter().filter(|id| is_written(id) && before(id) != new.words(id));
        let written: Vec<_> = written.map(|id| new.words(id).to_owned()).collect();
        self.removed.retain(|removed| !written.contains(removed));
        for id in old.things().map(Thing::id).filter(|id| changed.contains(id) && is_done(id)) {
            let text = before(id);
            let is_arrow = old.thing(id).is_some_and(|thing| thing.kind().has_points());
            let is_there = new.thing(id).is_some() && new.words(id) == text;
            if !is_arrow && !is_there && !words(&text).is_empty() {
                self.removed.push(text);
            }
        }
        self.is_emptied = new.is_empty() && (self.is_emptied || !old.is_empty());

        for id in changed {
            match (old.thing(id), new.thing(id)) {
                (Some(was), Some(thing)) => {
                    for what in Trait::ALL {
                        keep_first(&mut self.owned, id, what, what.of(&old, was), what.of(new, thing));
                    }
                }
                (None, Some(_)) => match self.gone.remove(id) {
                    Some(text) => keep_first(&mut self.owned, id, Trait::Text, text.into(), new.words(id).into()),
                    None => drop(self.made.insert(id.to_owned())),
                },
                (Some(was), None) => {
                    self.gone.insert(id.to_owned(), before(id));
                    let ends = was.ends();
                    if let [Some(from), Some(to)] = ends
                        && ends.into_iter().flatten().all(|end| new.thing(end).is_some())
                    {
                        self.cut.push([from.to_owned(), to.to_owned()]);
                    }
                }
                (None, None) => {}
            }
        }
        self.cut.retain(|[from, to]| new.arrow([from, to]).is_none());
    }

    /// Whether the owner decided this about a thing.
    fn is_owned(&self, id: &str, what: Trait) -> bool {
        self.made.contains(id) || self.owned.get(id).is_some_and(|owned| owned.contains_key(&what))
    }

    /// Whether the owner made it, changed it or drew an arrow to it.
    fn is_held(&self, id: &str) -> bool {
        let is_touched = |id: &str| self.made.contains(id) || self.owned.contains_key(id);
        is_touched(id) || self.drawing.arrows(id).any(|arrow| is_touched(arrow.id()))
    }

    fn is_removed(&self, text: &str) -> bool {
        self.removed.iter().any(|removed| words(removed) == words(text))
    }

    /// The short name of a thing: the first letters of its id, as many as nothing else begins with.
    pub fn name<'a>(&self, id: &'a str) -> &'a str {
        let others = || {
            self.drawing.things().filter(|thing| thing.holder().is_none()).map(Thing::id).filter(|other| *other != id)
        };
        let ends = id.char_indices().map(|(at, _)| at).skip(NAME);
        let mut names = ends.map(|end| &id[..end]);
        names.find(|name| others().all(|other| !other.starts_with(name))).unwrap_or(id)
    }

    /// The id that somebody means by a name or by a text.
    fn meant(&self, name: &str) -> Option<String> {
        let name = name.trim();
        if self.drawing.thing(name).is_some() {
            return Some(name.to_owned());
        }
        let is_like = |thing: &&Thing| thing.id().starts_with(name) && thing.holder().is_none();
        let mut like = self.drawing.things().filter(|_| name.len() >= NAME).filter(is_like);
        let first = like.next().filter(|_| like.next().is_none());
        let first = first.or_else(|| self.drawing.find(name).filter(|_| !words(name).is_empty()));
        first.map(|thing| thing.id().to_owned())
    }

    /// Whether arrows can go to it: a box, a text or a picture, and not something inside another thing.
    fn is_box(&self, id: &str) -> bool {
        self.drawing
            .thing(id)
            .is_some_and(|thing| !thing.kind().has_points() && thing.kind() != Kind::Group && thing.holder().is_none())
    }

    /// The board as text for an agent, one thing on a line, with the names to use in [`Self::change`].
    pub fn read(&self) -> String {
        let mut text = String::new();
        let all = || self.drawing.things().filter(|thing| thing.holder().is_none());
        for thing in all().filter(|thing| thing.kind() != Kind::Group && thing.kind() != Kind::Arrow) {
            let kind = match thing.kind() {
                Kind::Box => None,
                Kind::Ellipse => Some("ellipse"),
                Kind::Diamond => Some("diamond"),
                Kind::Text => Some("text"),
                Kind::Line => Some("line"),
                Kind::Stroke => Some("drawing"),
                Kind::Picture => Some("picture"),
                _ => Some("something else"),
            };
            let group = thing.group().map(|group| format!(" (in {})", one_line(self.words(group))));
            let color = Color::of(thing).filter(|color| *color != Color::Black).map(Color::name);
            let more: String = kind.into_iter().chain(color).map(|more| format!(", {more}")).collect();
            let words = one_line(self.words(thing.id()));
            text += &format!("{}| {words}{}{more}\n", self.name(thing.id()), group.unwrap_or_default());
        }
        for arrow in all().filter(|thing| thing.kind() == Kind::Arrow) {
            if let [Some(from), Some(to)] = arrow.ends() {
                text += &format!("{}>{}| {}\n", self.name(from), self.name(to), one_line(self.words(arrow.id())));
            }
        }
        text
    }

    /// Does what an agent wants, as far as the owner has no other opinion. Boxes without a place get a free one, and nothing else
    /// moves for that.
    pub fn change(&mut self, Change { boxes, arrows, remove }: Change) -> Outcome {
        let old = self.drawing.clone();
        let mut outcome = Outcome::default();
        // What gets a new text isn't gone.
        for gone in remove.iter().filter(|gone| !boxes.iter().any(|new| new.id == **gone)) {
            self.remove(gone, &mut outcome.refused);
        }
        let mut named: HashMap<String, String> = HashMap::new();
        let mut homeless: Vec<Homeless> = Vec::new();
        for new in boxes {
            self.change_box(new, &mut named, &mut homeless, &mut outcome);
        }
        let moved: Vec<_> = homeless.iter().map(|new| new.thing.id().to_owned()).collect();

        let mut led = Vec::new();
        for ArrowChange { from, to, text } in arrows {
            let end = |name: &String| {
                named.get(name.trim()).cloned().or_else(|| self.meant(name).filter(|id| self.is_box(id)))
            };
            let (Some(first), Some(last)) = (end(&from), end(&to)) else {
                outcome.refused.push(format!("{from}>{to} needs two boxes that are there"));
                continue;
            };
            let ends = [first, last];
            if ends[0] == ends[1] {
                outcome.refused.push(format!("{from}>{to} goes nowhere"));
            } else if self.cut.contains(&ends) {
                outcome.refused.push(format!("{from}>{to} stays away, because the owner deleted it"));
            } else {
                led.push((ends, text));
            }
        }
        let ends = |arrow: &Thing| {
            Some(arrow.ends().map(|end| end.map(str::to_owned))).and_then(|[from, to]| Some([from?, to?]))
        };
        let there = self.drawing.things().filter_map(ends);
        let all = led.iter().map(|(ends, _)| ends.clone()).chain(there).collect();
        self.place(homeless, all);
        moved.iter().for_each(|id| self.drawing.settle(id));
        for ([from, to], text) in led {
            let text = text.map(|text| one_line(&text));
            let there = self.drawing.arrow([&from, &to]).map(|arrow| arrow.id().to_owned());
            let id = there.clone().unwrap_or_else(|| self.new_id("a"));
            if there.is_none() {
                self.drawing.connect(&id, [&from, &to]);
            }
            match text {
                Some(text) if text != self.drawing.words(&id) => {
                    if self.is_owned(&id, Trait::Text) {
                        let name = format!("{}>{}", self.name(&from), self.name(&to));
                        outcome.refused.push(format!("{name} keeps its text, because the owner wrote it"));
                    } else {
                        self.drawing.write(&id, &text);
                    }
                }
                _ => {}
            }
        }
        for [_, name] in &mut outcome.names {
            *name = self.name(name).to_owned();
        }
        outcome.step = Step::between(&old, &self.drawing);
        // The books, as after any other step.
        self.drawing = old;
        outcome.step.apply(&mut self.drawing);
        outcome
    }

    fn change_box(
        &mut self,
        new: BoxChange,
        named: &mut HashMap<String, String>,
        homeless: &mut Vec<Homeless>,
        outcome: &mut Outcome,
    ) {
        let name = new.id.trim().to_owned();
        let text = new.text.as_deref().map(one_line);
        let group = new.group.as_deref().map(one_line).filter(|group| !self.is_removed(group) || group.is_empty());
        let wants = group.clone().unwrap_or_default();
        let given = named.get(&name).cloned().or_else(|| self.drawing.thing(&name).map(|_| name.clone()));
        let given = given.or_else(|| self.meant(&name).filter(|_| name.len() >= NAME));
        let is_group = |id: &str| self.drawing.thing(id).is_some_and(|thing| thing.kind() == Kind::Group);
        if given.as_ref().is_some_and(|id| self.drawing.thing(id).is_some() && !self.is_box(id) && !is_group(id)) {
            return outcome.refused.push(format!("{name} isn't a box"));
        }
        let is_same =
            |other: &str| text.as_deref().is_some_and(|text| words(other) == words(text) && !words(text).is_empty());
        // A box with this text that is there already, in this group if there is one. Models name a box again more often than they
        // mean a second one. Two new ones are only two when they are in two groups.
        let there = self.drawing.things().filter(|thing| self.is_box(thing.id()));
        let there = there.filter(|thing| is_same(self.drawing.words(thing.id())));
        let there = there.min_by_key(|thing| self.group_of(thing) != words(&wants)).map(|thing| thing.id().to_owned());
        let is_in = |other: &str| other.is_empty() || wants.is_empty() || words(other) == words(&wants);
        let pending = homeless.iter().find(|new| is_same(&new.text) && is_in(&new.group));
        let twin = there.or(pending.map(|new| new.thing.id().to_owned()));
        let is_refused = text.as_deref().is_some_and(|text| self.is_removed(text));

        let Some(id) = given.or(twin.clone()) else {
            let text = text.unwrap_or_default();
            if is_refused {
                outcome.refused.push(format!("{name} stays away, because the owner deleted \"{text}\""));
            } else if words(&text).is_empty() {
                outcome.refused.push(format!("{name} isn't there, and a new box needs a text"));
            } else {
                let id = self.new_id("b");
                named.insert(name.clone(), id.clone());
                outcome.names.push([name, id.clone()]);
                self.add_box(&id, text, wants, &new, homeless);
            }
            return;
        };
        named.insert(name.clone(), id.clone());
        // One that already waits for its new place was named twice.
        if self.drawing.thing(&id).is_none() || homeless.iter().any(|new| new.thing.id() == id) {
            return;
        }
        let mut refuse =
            |what: &str| outcome.refused.push(format!("{name} keeps its {what}, because the owner chose it"));
        if let Some(text) =
            text.filter(|text| twin.is_none() && !words(text).is_empty() && text != self.drawing.words(&id))
        {
            if is_refused || self.is_owned(&id, Trait::Text) {
                refuse("text");
            } else {
                self.drawing.write(&id, &text);
            }
        }
        if let Some(kind) = new.kind.as_deref().and_then(kind_named).filter(|kind| kind.is_shape()) {
            let thing = self.drawing.thing(&id).filter(|thing| thing.kind().is_shape() && thing.kind() != kind);
            if thing.is_some() && self.is_owned(&id, Trait::Kind) {
                refuse("kind");
            } else if thing.is_some() {
                let like = Thing::new(&id, kind, Rect::default());
                self.drawing.change(&id, |thing| {
                    for field in ["type", "roundness"] {
                        thing.set(field, like.get(field).cloned().unwrap_or_default());
                    }
                });
                let height = self.drawing.thing(&id).map_or(0., |thing| thing.rect().size()[1]);
                self.drawing.grow(&id, self.drawing.needed(&id).max(height));
                self.drawing.settle(&id);
            }
        }
        if let Some(color) = new.color.as_deref().and_then(color_named) {
            let is_new = self.drawing.thing(&id).is_some_and(|thing| Color::of(thing) != Some(color));
            if is_new && self.is_owned(&id, Trait::Color) {
                refuse("color");
            } else if is_new {
                self.paint(&id, color);
            }
        }
        // A group is where its boxes are, and some of those can be the owner's.
        if let Some(place) = new.x.zip(new.y).filter(|_| self.is_box(&id)) {
            let old = self.drawing.thing(&id).map(|thing| [thing.number_of("x"), thing.number_of("y")]);
            let old = old.filter(|old| *old != [place.0, place.1]);
            if old.is_some() && self.is_owned(&id, Trait::Place) {
                refuse("place");
            } else if let Some([x, y]) = old {
                self.drawing.shift(std::slice::from_ref(&id), [place.0 - x, place.1 - y]);
            }
            return;
        }
        // Somebody said that it belongs to another part, so it goes there.
        let Some(group) = group else { return };
        let thing = self
            .drawing
            .thing(&id)
            .filter(|thing| words(&group) != self.group_of(thing) && thing.kind() != Kind::Group);
        if thing.is_some() && self.is_owned(&id, Trait::Place) {
            refuse("place");
        } else if let Some(mut thing) = thing.cloned() {
            thing.set("frameId", Value::Null);
            let text = self.drawing.words(&id).to_owned();
            self.leave_group(&id);
            homeless.push(Homeless { thing, text, group });
        }
    }

    fn add_box(&mut self, id: &str, text: String, group: String, new: &BoxChange, homeless: &mut Vec<Homeless>) {
        let kind = new.kind.as_deref().and_then(kind_named).unwrap_or(Kind::Box);
        let mut one = Drawing::default();
        if kind == Kind::Text {
            one.draw_text(id, &text, [0., 0.]);
        } else {
            one.draw(id, kind, Rect::new([0., 0.], [WIDTH, Drawing::height(kind, WIDTH, &text)]));
        }
        let mut thing = one.thing(id).expect("it was just drawn").clone();
        if let Some((x, y)) = new.x.zip(new.y) {
            thing.set("x", x);
            thing.set("y", y);
            self.drawing.add(thing, None);
            self.drawing.write(id, &text);
            self.drawing.shift(&[id.to_owned()], [0., 0.]);
        } else {
            thing.0.shift_remove("boundElements");
            homeless.push(Homeless { thing, text: text.clone(), group });
        }
        if let Some(color) = new.color.as_deref().and_then(color_named) {
            match homeless.iter_mut().find(|new| new.thing.id() == id) {
                Some(new) => paint(&mut new.thing, color),
                None => self.paint(id, color),
            }
        }
    }

    fn paint(&mut self, id: &str, color: Color) {
        self.drawing.change(id, |thing| paint(thing, color));
    }

    /// Finds a place for every box: after those that point to it, and all of one group in a row.
    fn place(&mut self, mut boxes: Vec<Homeless>, arrows: Vec<[String; 2]>) {
        // They are in nobody's way until they have a place.
        let mut last_group = Vec::new();
        let labels: Vec<_> = boxes.iter().map(|new| self.lift(new.thing.id())).collect();
        let mut labels: HashMap<_, _> = boxes.iter().map(|new| new.thing.id().to_owned()).zip(labels).collect();
        while !boxes.is_empty() {
            let is_same_group = |new: &Homeless| !last_group.is_empty() && words(&new.group) == last_group;
            let has_group = boxes.iter().any(is_same_group);
            let waits = |new: &Homeless| {
                let mut sources = arrows.iter().filter(|[_, to]| to == new.thing.id());
                sources.any(|[from, _]| boxes.iter().any(|other| other.thing.id() == from))
            };
            let mut next = (0..boxes.len()).filter(|at| !has_group || is_same_group(&boxes[*at]));
            // In a circle, all of them wait. Then the first one goes.
            let first = next.clone().next().expect("there is one");
            let at = next.find(|at| !waits(&boxes[*at])).unwrap_or(first);
            let Homeless { thing, text, group } = boxes.remove(at);
            last_group = words(&group);
            let (id, count) = (thing.id().to_owned(), self.id_count);
            let group_id = self.new_id("g");
            self.drawing.place(thing, &group, &arrows, group_id.clone());
            if !self.drawing.has_id(&group_id) {
                self.id_count = count;
            }
            match labels.remove(&id).flatten() {
                Some(label) => {
                    let group = self.drawing.thing(&id).and_then(Thing::group).map(str::to_owned);
                    self.drawing.add(label, Some(&id));
                    self.drawing.set_group(&id, group.as_deref());
                    self.drawing.settle(&id);
                }
                None if self.drawing.thing(&id).is_some_and(|thing| thing.kind().is_shape()) => {
                    self.drawing.write(&id, &text);
                }
                None => {}
            }
        }
    }

    /// Takes a box off the board for a moment. Its arrows wait for it. This gives its text.
    fn lift(&mut self, id: &str) -> Option<Thing> {
        let label = self.drawing.label(id).cloned();
        self.drawing.lift(id);
        label.iter().for_each(|label| self.drawing.lift(label.id()));
        label
    }

    /// Takes a box out of its group, and the group goes when nothing is left in it.
    fn leave_group(&mut self, id: &str) {
        let Some(group) = self.drawing.thing(id).and_then(Thing::group).map(str::to_owned) else { return };
        self.drawing.set_group(id, None);
        self.drop_if_empty(&group);
    }

    fn drop_if_empty(&mut self, group: &str) {
        if self.drawing.members(group).next().is_none() && !self.is_held(group) {
            self.drawing.delete(&[group.to_owned()]);
        }
    }

    /// Removes a box with its arrows, or one arrow, unless the owner has something in it.
    fn remove(&mut self, name: &str, refused: &mut Vec<String>) {
        let id = match name.split_once('>') {
            Some((from, to)) => {
                let ends = self.meant(from).zip(self.meant(to));
                ends.and_then(|(from, to)| Some(self.drawing.arrow([&from, &to])?.id().to_owned()))
            }
            None => self.meant(name),
        };
        let Some(id) = id.filter(|id| self.drawing.thing(id).is_some_and(|thing| thing.holder().is_none())) else {
            return refused.push(format!("{name} isn't there"));
        };
        if self.is_held(&id) {
            return refused.push(format!("{name} stays, because the owner has something in it"));
        }
        let group = self.drawing.thing(&id).and_then(Thing::group).map(str::to_owned);
        self.drawing.delete(&[id]);
        group.into_iter().for_each(|group| self.drop_if_empty(&group));
    }

    /// The words in the name of the group that a thing is in.
    fn group_of(&self, thing: &Thing) -> Vec<String> {
        thing.group().map(|group| words(self.drawing.words(group))).unwrap_or_default()
    }

    fn new_id(&mut self, letter: &str) -> String {
        loop {
            self.id_count += 1;
            let id = format!("{letter}{}", self.id_count);
            if !self.drawing.has_id(&id) {
                return id;
            }
        }
    }
}

/// Keeps how something was before the owner changed it, until it is like that again.
fn keep_first(all: &mut BTreeMap<String, BTreeMap<Trait, Value>>, id: &str, what: Trait, was: Value, is: Value) {
    let of_thing = all.entry(id.to_owned()).or_default();
    match of_thing.get(&what) {
        Some(first) if *first == is => drop(of_thing.remove(&what)),
        None if was != is => drop(of_thing.insert(what, was)),
        _ => {}
    }
    if of_thing.is_empty() {
        all.remove(id);
    }
}

fn paint(thing: &mut Thing, color: Color) {
    let [line, inside] = color.shades();
    thing.set("strokeColor", line);
    if thing.kind().is_shape() {
        thing.set("backgroundColor", if color == Color::Black { "transparent" } else { inside });
    }
}

fn kind_named(name: &str) -> Option<Kind> {
    match name.trim().to_lowercase().as_str() {
        "box" | "rectangle" => Some(Kind::Box),
        "ellipse" | "circle" => Some(Kind::Ellipse),
        "diamond" => Some(Kind::Diamond),
        "text" => Some(Kind::Text),
        _ => None,
    }
}

fn color_named(name: &str) -> Option<Color> {
    let name = name.trim().to_lowercase();
    Color::ALL.into_iter().find(|color| color.name() == name).or(match name.as_str() {
        "gray" => Some(Color::Grey),
        "purple" | "pink" => Some(Color::Violet),
        _ => None,
    })
}
