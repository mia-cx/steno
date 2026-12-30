//! A board that the owner and agents change together. The owner comes first: an agent that draws by itself doesn't change what
//! they wrote, move what they put somewhere, or bring back what they threw away. One that somebody asked for something can.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    drawing::{Drawing, WIDTH},
    hand::Color,
    image::File,
    shape::Rect,
    step::{Step, same_but},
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
    /// What of all this an agent decided because somebody asked it to. Nothing in the second place says that it made the thing.
    asked: BTreeSet<(String, Option<Trait>)>,
    /// What they hold with the mouse right now.
    #[serde(skip)]
    held: Vec<String>,
    /// The things between which they threw an arrow away.
    cut: Vec<[String; 2]>,
    /// Whether they threw everything away, and did nothing else since.
    is_emptied: bool,
    id_count: u32,
    /// Goes up with every change, whoever made it.
    #[serde(default)]
    revision: u64,
}

/// Why a board doesn't take a step that was worked out on a copy of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Somebody changed the board since that copy.
    IsOlder,
    /// The owner is busy with something of it right now.
    IsBusy,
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

    fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Place => "place",
            Self::Kind => "kind",
            Self::Color => "color",
        }
    }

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

/// How an agent came to its change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    /// It draws by itself, as during a Call. What the owner decided stays.
    ByItself,
    /// Somebody just asked it to, so it can change what is the owner's too. After that, it counts as if they did it themselves.
    Asked,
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
    /// What was done to something of the owner's, in words for the agent. Only one that was asked can.
    pub of_owner: Vec<String>,
}

/// A change on its way.
struct Work<'a> {
    agent: Agent,
    /// The board that the agent's names are about, when that isn't this one.
    seen: Option<&'a Board>,
    /// The ids behind the names that the agent uses.
    named: HashMap<String, String>,
    homeless: Vec<Homeless>,
    outcome: Outcome,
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

    /// A board that agents drew, on which only these things are the owner's.
    pub fn with_owners(drawing: Drawing, owners: &[String]) -> Self {
        Self { drawing, made: owners.iter().cloned().collect(), ..Self::default() }
    }

    pub fn drawing(&self) -> &Drawing {
        &self.drawing
    }

    /// Two copies of a board with the same number are the same.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The drawing without what the owner is still writing, for whoever only gets what is done.
    pub fn settled(&self) -> Drawing {
        let mut drawing = self.drawing.clone();
        if let Some([id, before]) = &self.typing {
            let is_new_text = before.is_empty() && drawing.thing(id).is_some_and(|thing| thing.kind() == Kind::Text);
            if is_new_text {
                drawing.delete(std::slice::from_ref(id));
            } else if before != drawing.words(id) {
                drawing.write(id, before);
            }
        }
        drawing
    }

    /// Takes the images out, for whoever keeps those somewhere else. Their places stay.
    pub fn take_files(&mut self) -> Vec<(String, File)> {
        self.drawing.take_files()
    }

    /// Whether the owner cleared the board. No agent draws on it by itself then, until the owner does something on it.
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

    /// The same board as somebody else may see it: with other texts, and without what is in its images. `words` gets the id of a
    /// thing and its text, as from [`Self::words`]. What the owner decided and is busy with stays, so whatever [`Self::change`]
    /// does and says on this copy gives nothing away that isn't in the texts.
    pub fn with_words(&self, mut words: impl FnMut(&str, &str) -> String) -> Self {
        let mut copy = Self { removed: Vec::new(), ..self.clone() };
        copy.drawing.take_files();
        for thing in self.drawing.things().filter(|thing| thing.holder().is_none()) {
            let (id, old) = (thing.id(), self.words(thing.id()));
            let new = if old.is_empty() { String::new() } else { words(id, old) };
            if new != self.drawing.words(id) {
                copy.drawing.write(id, &new);
            }
            if let Some([_, before]) = copy.typing.as_mut().filter(|[typing, _]| typing == id) {
                *before = new;
            }
        }
        copy
    }

    /// Takes over a step that an agent worked out on a copy, because somebody asked it to. That copy had this `revision`. On a
    /// newer board the step could undo what somebody did meanwhile, or use an id that is taken by now.
    pub fn take(&mut self, step: &Step, revision: u64) -> Result<(), Refused> {
        if revision != self.revision {
            return Err(Refused::IsOlder);
        }
        if step.ids().any(|id| self.is_busy(self.drawing.thing(id).and_then(Thing::holder).unwrap_or(id))) {
            return Err(Refused::IsBusy);
        }
        self.decide(step, true, self.typing.clone());
        Ok(())
    }

    /// The owner begins to write in this thing, and nobody else touches it until [`Self::end`]. What they write counts as one
    /// change then. Before that, everybody else gets the text from now.
    pub fn begin(&mut self, id: &str) {
        self.end();
        self.typing = Some([id.to_owned(), self.drawing.words(id).to_owned()]);
        self.revision += 1;
    }

    /// The owner is done writing. Nothing else ends it.
    pub fn end(&mut self) {
        if self.typing.is_some() {
            self.decide(&Step::default(), false, None);
        }
    }

    /// Whether the owner writes in something.
    pub fn is_written_in(&self) -> bool {
        self.typing.is_some()
    }

    /// The owner holds these with the mouse, until this gets an empty list. No agent touches them meanwhile.
    pub fn hold(&mut self, ids: &[String]) {
        self.held = self.drawing.together(ids);
    }

    /// Takes over what the owner did.
    pub fn edit(&mut self, step: &Step) {
        self.decide(step, false, self.typing.clone());
    }

    /// Does a step that counts as the owner's own, also when an agent did it because somebody asked for it.
    fn decide(&mut self, step: &Step, is_asked: bool, typing: Option<[String; 2]>) {
        let old = self.drawing.clone();
        step.apply(&mut self.drawing);
        self.revision += 1;
        let typed = std::mem::replace(&mut self.typing, typing);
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
        let written: Vec<_> = written.map(|id| new.words(id)).collect();
        let written: HashSet<_> = written.iter().map(|written| words(written)).collect();
        self.removed.retain(|removed| !written.contains(&words(removed)));
        for id in old.things().map(Thing::id).filter(|id| changed.contains(id) && is_done(id)) {
            let text = before(id);
            let is_arrow = old.thing(id).is_some_and(|thing| thing.kind().has_points());
            let is_there = new.thing(id).is_some() && words(new.words(id)) == words(&text);
            if !is_arrow && !is_there && !words(&text).is_empty() {
                self.removed.push(text);
            }
        }
        // A new text that nobody wrote in was never there for anybody.
        let is_nothing = |thing: &Thing| {
            thing.kind() == Kind::Text
                && typed.as_ref().is_some_and(|[id, before]| id == thing.id() && before.is_empty())
        };
        let is_cleared = new.is_empty() && !old.things().all(is_nothing);
        // What only lost an arrow or its group wasn't drawn by anybody.
        // A text that somebody still writes may go away empty, so that counts when they are done.
        let is_drawn = |id: &&str| match (old.thing(id), new.thing(id)) {
            (_, Some(thing)) if thing.kind() == Kind::Text && !is_done(id) => false,
            (Some(was), Some(thing)) => !same_but(was, thing, &["frameId"]) || before(id) != new.words(id),
            (None, thing) => thing.is_some(),
            _ => false,
        };
        let has_drawn = !is_asked && changed.iter().any(is_drawn);
        self.is_emptied = is_cleared || self.is_emptied && !has_drawn;

        for id in changed {
            match (old.thing(id), new.thing(id)) {
                (Some(was), Some(thing)) => {
                    for what in Trait::ALL {
                        let (was, is) = (what.of(&old, was), what.of(new, thing));
                        let decided = (id.to_owned(), Some(what));
                        if was != is && is_asked {
                            self.asked.insert(decided);
                        } else if was != is {
                            self.asked.remove(&decided);
                        }
                        keep_first(&mut self.owned, id, what, was, is);
                    }
                }
                (None, Some(_)) => {
                    self.asked.retain(|(other, _)| other != id);
                    if is_asked {
                        self.asked.insert((id.to_owned(), None));
                    }
                    match self.gone.remove(id) {
                        Some(text) => {
                            keep_first(&mut self.owned, id, Trait::Text, text.into(), new.words(id).into());
                        }
                        None => drop(self.made.insert(id.to_owned())),
                    }
                }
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

    /// Whether this is decided about a thing: by the owner, or by an agent that somebody asked.
    fn is_decided(&self, id: &str, what: Trait) -> bool {
        self.made.contains(id) || self.owned.get(id).is_some_and(|owned| owned.contains_key(&what))
    }

    /// Whether the owner themselves decided it.
    fn is_the_owners(&self, id: &str, what: Trait) -> bool {
        let is_asked = |what| self.asked.contains(&(id.to_owned(), what));
        let is_theirs = self.owned.get(id).is_some_and(|owned| owned.contains_key(&what));
        !is_asked(Some(what)) && (is_theirs || self.made.contains(id) && !is_asked(None))
    }

    /// Whether anything is decided about it, or about an arrow at it.
    fn is_kept(&self, id: &str) -> bool {
        let is_touched = |id: &str| self.made.contains(id) || self.owned.contains_key(id);
        is_touched(id) || self.drawing.arrows(id).any(|arrow| is_touched(arrow.id()))
    }

    /// Whether the owner writes in it or holds it right now.
    fn is_busy(&self, id: &str) -> bool {
        self.typing.as_ref().is_some_and(|[typing, _]| typing == id) || self.held.iter().any(|held| held == id)
    }

    /// Whether an agent can decide this about a thing. The outcome says why not, or what of the owner's it is.
    fn may(&self, work: &mut Work<'_>, name: &str, id: &str, what: Trait) -> bool {
        let field = what.name();
        if self.is_busy(id) {
            work.outcome.refused.push(format!("{name} keeps its {field}, because the owner is busy with it right now"));
            return false;
        }
        if work.agent == Agent::ByItself && self.is_decided(id, what) {
            work.outcome.refused.push(format!("{name} keeps its {field}, because the owner chose it"));
            return false;
        }
        if self.is_the_owners(id, what) {
            work.outcome.of_owner.push(format!("the {field} of {name} was the owner's choice"));
        }
        true
    }

    fn is_removed(&self, text: &str) -> bool {
        self.removed.iter().any(|removed| words(removed) == words(text))
    }

    /// The short name of a thing: the first letters of its id, as many as nothing else begins with.
    pub fn name<'a>(&self, id: &'a str) -> &'a str {
        // That is short enough already.
        if id.len() <= 2 * NAME {
            return id;
        }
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

    /// Everything that arrows can go to, from the bottom.
    pub fn boxes(&self) -> impl Iterator<Item = &Thing> {
        self.drawing.things().filter(|thing| self.is_box(thing.id()))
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

    /// Does what an agent wants. One that draws by itself only gets what the owner has no other opinion on, and nobody touches
    /// what the owner is busy with. Boxes without a place get a free one, and nothing else moves for that.
    pub fn change(&mut self, agent: Agent, change: Change) -> Outcome {
        self.do_change(agent, change, None)
    }

    /// The same for an agent that somebody asked, when the board isn't the one any more that it had `seen`. Its names are about
    /// that one, so any other name means something new, also when something here got that name since.
    ///
    /// When somebody changed what it names, nothing happens. Then this says what is different now, in words for the agent.
    pub fn change_since(&mut self, seen: &Self, change: Change) -> Result<Outcome, Vec<String>> {
        let touched = self.touched(seen, &change);
        if touched.is_empty() { Ok(self.do_change(Agent::Asked, change, Some(seen))) } else { Err(touched) }
    }

    /// What is different about everything that this change names.
    fn touched(&self, seen: &Self, change: &Change) -> Vec<String> {
        let arrow = |from: &str, to: &str| {
            let ends = seen.meant(from).zip(seen.meant(to))?;
            let of = |board: &Self| Some(board.drawing.arrow([&ends.0, &ends.1])?.id().to_owned());
            of(seen).or(of(self))
        };
        let group = |name: &str| {
            let of = |board: &Self| Some(board.drawing.groups(name).next()?.id().to_owned());
            of(seen).or(of(self)).filter(|_| !words(name).is_empty())
        };
        let mut named: Vec<(String, Option<String>)> = Vec::new();
        for BoxChange { id, text, group: of, .. } in &change.boxes {
            named.push((id.clone(), seen.meant(id)));
            // A box with this text would be the one that it means.
            named.extend(text.iter().map(|text| (text.clone(), seen.meant(text))));
            named.extend(of.iter().map(|name| (name.clone(), group(name))));
        }
        for ArrowChange { from, to, .. } in &change.arrows {
            named.extend([from, to].map(|name| (name.clone(), seen.meant(name))));
            named.push((format!("{from}>{to}"), arrow(from, to)));
        }
        for name in &change.remove {
            let id = name.split_once('>').map_or_else(|| seen.meant(name), |(from, to)| arrow(from, to));
            named.push((name.clone(), id));
        }
        let mut touched = Vec::new();
        for (name, id) in named {
            let Some(id) = id else { continue };
            let why = match (seen.drawing.thing(&id), self.drawing.thing(&id)) {
                (Some(_), None) => format!("{name} is gone"),
                (None, _) => format!("{name} is there now"),
                (Some(_), Some(_)) if seen.words(&id) != self.words(&id) => {
                    format!("{name} says \"{}\" now", one_line(self.words(&id)))
                }
                (Some(was), Some(is)) if !same_but(was, is, &[]) => {
                    format!("{name} looks different or is somewhere else now")
                }
                _ => continue,
            };
            if !touched.contains(&why) {
                touched.push(why);
            }
        }
        touched
    }

    /// The id that an agent means by a name.
    fn named(&self, name: &str, work: &Work) -> Option<String> {
        work.seen.unwrap_or(self).meant(name).filter(|id| self.drawing.thing(id).is_some())
    }

    fn do_change(&mut self, agent: Agent, Change { boxes, arrows, remove }: Change, seen: Option<&Self>) -> Outcome {
        let old = self.drawing.clone();
        let (named, homeless, outcome) = Default::default();
        let mut work = Work { agent, seen, named, homeless, outcome };
        if agent == Agent::ByItself && self.is_emptied {
            let why = "the owner cleared the board, so nothing gets on it until they draw something";
            work.outcome.refused.push(why.into());
            return work.outcome;
        }
        // What gets a new text isn't gone.
        for gone in remove.iter().filter(|gone| !boxes.iter().any(|new| new.id == **gone)) {
            self.remove(gone, &mut work);
        }
        for new in boxes {
            self.change_box(new, &mut work);
        }
        let homeless = std::mem::take(&mut work.homeless);
        let moved: Vec<_> = homeless.iter().map(|new| new.thing.id().to_owned()).collect();

        let mut led = Vec::new();
        for ArrowChange { from, to, text } in arrows {
            let end = |name: &String| {
                let known = work.named.get(name.trim()).cloned().or_else(|| self.named(name, &work));
                known.filter(|id| self.is_box(id) || homeless.iter().any(|new| new.thing.id() == id))
            };
            let refused = match (end(&from), end(&to)) {
                (Some(first), Some(last)) if first == last => "goes nowhere",
                (Some(first), Some(last)) => {
                    let ends = [first, last];
                    if agent == Agent::Asked || !self.cut.contains(&ends) {
                        led.push((ends, text));
                        continue;
                    }
                    "stays away, because the owner deleted it"
                }
                _ => "needs two boxes that are there",
            };
            work.outcome.refused.push(format!("{from}>{to} {refused}"));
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
            let Some(text) = text.filter(|text| text != self.drawing.words(&id)) else { continue };
            let name = format!("{}>{}", self.name(&from), self.name(&to));
            if self.may(&mut work, &name, &id, Trait::Text) {
                self.drawing.write(&id, &text);
            }
        }
        let mut outcome = work.outcome;
        for [_, name] in &mut outcome.names {
            *name = self.name(name).to_owned();
        }
        outcome.step = Step::between(&old, &self.drawing);
        // Again, as any other step.
        self.drawing = old;
        match agent {
            _ if outcome.step.is_empty() => {}
            Agent::ByItself => {
                outcome.step.apply(&mut self.drawing);
                self.revision += 1;
            }
            Agent::Asked => self.decide(&outcome.step, true, self.typing.clone()),
        }
        outcome
    }

    fn change_box(&mut self, new: BoxChange, work: &mut Work<'_>) {
        let name = new.id.trim().to_owned();
        let text = new.text.as_deref().map(one_line);
        let is_away = |text: &str| work.agent == Agent::ByItself && self.is_removed(text);
        let mut group = new.group.as_deref().map(one_line);
        if let Some(away) = group.take_if(|group| is_away(group)) {
            work.outcome.refused.push(format!("the group {away} stays away, because the owner deleted it"));
        }
        let wants = group.clone().unwrap_or_default();
        let place = new.x.zip(new.y);
        if !words(&wants).is_empty() && place.is_some() {
            let why = format!("{name} has no place of its own, because it goes where its group is");
            work.outcome.refused.push(why);
        } else if place.is_none() && (new.x.is_some() || new.y.is_some()) {
            work.outcome.refused.push(format!("{name} needs both x and y for a place"));
        }
        let place = place.filter(|_| words(&wants).is_empty());
        let known = || self.named(&name, work).filter(|id| *id == name || name.len() >= NAME);
        let given = work.named.get(&name).cloned().or_else(known);
        let is_group = |id: &str| self.drawing.thing(id).is_some_and(|thing| thing.kind() == Kind::Group);
        if given.as_ref().is_some_and(|id| self.drawing.thing(id).is_some() && !self.is_box(id) && !is_group(id)) {
            return work.outcome.refused.push(format!("{name} isn't a box"));
        }
        let is_same =
            |other: &str| text.as_deref().is_some_and(|text| words(other) == words(text) && !words(text).is_empty());
        // A box with this text that is there already. Models name a box again more often than they mean a second one, so two are
        // only two when they are in two groups. One without a group goes into the one that is named now.
        let there = self.drawing.things().filter(|thing| self.is_box(thing.id()));
        let there = there.filter(|thing| is_same(self.drawing.words(thing.id())));
        let there = there.filter(|thing| work.seen.is_none_or(|seen| is_same(seen.drawing.words(thing.id()))));
        let there = there.filter(|thing| {
            let group = self.group_of(thing);
            group.is_empty() || words(&wants).is_empty() || group == words(&wants)
        });
        let there = there.min_by_key(|thing| self.group_of(thing) != words(&wants)).map(|thing| thing.id().to_owned());
        let is_in = |other: &str| other.is_empty() || wants.is_empty() || words(other) == words(&wants);
        let pending = work.homeless.iter().find(|new| is_same(&new.text) && is_in(&new.group));
        let twin = there.or(pending.map(|new| new.thing.id().to_owned()));
        let is_refused = text.as_deref().is_some_and(is_away);
        let (kind, color) = (new.kind.as_deref().map(kind_named), new.color.as_deref().map(color_named));
        for (wrong, all) in [
            (new.kind.as_deref().filter(|_| kind == Some(None)), "box, ellipse, diamond and text"),
            (
                new.color.as_deref().filter(|_| color == Some(None)),
                "black, grey, red, orange, yellow, green, blue and violet",
            ),
        ] {
            work.outcome.refused.extend(wrong.map(|wrong| format!("there is no \"{wrong}\", only {all}")));
        }
        let (kind, color) = (kind.flatten(), color.flatten());

        let Some(id) = given.or(twin.clone()) else {
            let text = text.unwrap_or_default();
            if is_refused {
                let why = format!("{name} stays away, because the owner deleted \"{text}\"");
                work.outcome.refused.push(why);
            } else if words(&text).is_empty() {
                work.outcome.refused.push(format!("{name} isn't there, and a new box needs a text"));
            } else {
                let id = self.new_id("b");
                work.named.insert(name.clone(), id.clone());
                work.outcome.names.push([name, id.clone()]);
                let mut thing = new_box(&id, &text, kind.unwrap_or(Kind::Box), color);
                if let Some((x, y)) = place {
                    thing.shift([x, y]);
                    self.drawing.add(thing, None);
                    self.drawing.write(&id, &text);
                    // The group that is there takes it.
                    self.drawing.shift(&[id], [0., 0.]);
                } else {
                    work.homeless.push(Homeless { thing, text, group: wants });
                }
            }
            return;
        };
        work.named.insert(name.clone(), id.clone());
        // One that already waits for its new place was named twice.
        if self.drawing.thing(&id).is_none() || work.homeless.iter().any(|new| new.thing.id() == id) {
            return;
        }
        if let Some(text) = text.filter(|text| text != self.drawing.words(&id)) {
            let why = match &twin {
                _ if words(&text).is_empty() => Some("a box needs one".into()),
                Some(twin) if *twin != id => Some(format!("{} has the new one already", self.name(twin))),
                _ if is_refused => Some(format!("the owner deleted \"{text}\"")),
                _ => None,
            };
            if let Some(why) = why {
                work.outcome.refused.push(format!("{name} keeps its text, because {why}"));
            } else if twin.is_none() && self.may(work, &name, &id, Trait::Text) {
                self.drawing.write(&id, &text);
            }
        }
        let thing = |board: &Self| board.drawing.thing(&id).cloned().unwrap_or_default();
        if let Some(kind) = kind.filter(|kind| thing(self).kind() != *kind) {
            if !kind.is_shape() || !thing(self).kind().is_shape() {
                work.outcome.refused.push(format!("{name} can't turn from a shape into a text, or back"));
            } else if self.may(work, &name, &id, Trait::Kind) {
                let like = Thing::new(&id, kind, Rect::default());
                self.drawing.change(&id, |thing| {
                    for field in ["type", "roundness"] {
                        thing.set(field, like.get(field).cloned().unwrap_or_default());
                    }
                });
                let height = thing(self).rect().size()[1];
                self.drawing.grow(&id, self.drawing.needed(&id).max(height));
                self.drawing.settle(&id);
            }
        }
        if color.is_some() && thing(self).kind() == Kind::Picture {
            work.outcome.refused.push(format!("{name} is an image, and keeps its colors"));
        } else if let Some(color) = color.filter(|color| Color::of(&thing(self)) != Some(*color))
            && self.may(work, &name, &id, Trait::Color)
        {
            self.paint(&id, color);
        }
        let is_group = thing(self).kind() == Kind::Group;
        if is_group && (new.x.is_some() || new.y.is_some() || group.is_some()) {
            work.outcome.refused.push(format!("{name} is a group, and that is where its boxes are"));
            return;
        }
        if let Some((x, y)) = place {
            let by = [x - thing(self).number_of("x"), y - thing(self).number_of("y")];
            let leaves = group.is_some() && thing(self).group().is_some();
            // What is grouped with it goes along, so all of that has to be free.
            let mut all = self.drawing.together(std::slice::from_ref(&id));
            all.sort_by_key(|other| !self.is_busy(other));
            let may = |work: &mut Work<'_>, other: &String| {
                self.may(work, if *other == id { &name } else { self.name(other) }, other, Trait::Place)
            };
            if (by != [0., 0.] || leaves) && all.iter().all(|other| may(work, other)) {
                self.drawing.shift(std::slice::from_ref(&id), by);
                if group.is_some() {
                    self.leave_group(&id);
                }
            }
            return;
        }
        // Somebody said that it belongs to another part, so it goes there.
        let Some(group) = group.filter(|group| words(group) != self.group_of(&thing(self))) else { return };
        if self.may(work, &name, &id, Trait::Place) {
            let mut thing = thing(self);
            thing.set("frameId", Value::Null);
            let text = self.drawing.words(&id).to_owned();
            self.leave_group(&id);
            work.homeless.push(Homeless { thing, text, group });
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
        if self.drawing.members(group).next().is_none() && !self.is_kept(group) && !self.is_busy(group) {
            self.drawing.delete(&[group.to_owned()]);
        }
    }

    /// Removes a box with its arrows, or one arrow.
    fn remove(&mut self, name: &str, work: &mut Work<'_>) {
        let id = match name.split_once('>') {
            Some((from, to)) => {
                let ends = self.named(from, work).zip(self.named(to, work));
                ends.and_then(|(from, to)| Some(self.drawing.arrow([&from, &to])?.id().to_owned()))
            }
            None => self.named(name, work),
        };
        let is_whole = |id: &String| self.drawing.thing(id).is_some_and(|thing| thing.holder().is_none());
        let Some(id) = id.filter(is_whole) else {
            return work.outcome.refused.push(format!("{name} isn't there"));
        };
        let all = || self.drawing.arrows(&id).map(Thing::id).chain([id.as_str()]);
        if all().any(|id| self.is_busy(id)) {
            let why = format!("{name} stays, because the owner is busy with it right now");
            return work.outcome.refused.push(why);
        }
        if work.agent == Agent::ByItself && self.is_kept(&id) {
            return work.outcome.refused.push(format!("{name} stays, because the owner has something in it"));
        }
        if all().any(|id| Trait::ALL.into_iter().any(|what| self.is_the_owners(id, what))) {
            work.outcome.of_owner.push(format!("{name} had something of the owner's in it, and is gone"));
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
            // Undo would take it for something that had this id before.
            let was_there = self.made.contains(&id) || self.gone.contains_key(&id) || self.owned.contains_key(&id);
            if !was_there && !self.drawing.has_id(&id) {
                return id;
            }
        }
    }
}

fn new_box(id: &str, text: &str, kind: Kind, color: Option<Color>) -> Thing {
    let mut one = Drawing::default();
    if kind == Kind::Text {
        one.draw_text(id, text, [0., 0.]);
    } else {
        one.draw(id, kind, Rect::new([0., 0.], [WIDTH, Drawing::height(kind, WIDTH, text)]));
    }
    let mut thing = one.thing(id).expect("it was just drawn").clone();
    color.into_iter().for_each(|color| paint(&mut thing, color));
    thing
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
