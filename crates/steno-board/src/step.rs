//! What somebody changes on a board, one small step at a time.
//!
//! The owner and an agent change the same board, and neither waits for the other. So a change never comes as a whole board,
//! which would take back what the other did. It only says what is different.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use serde_json::Value;

use crate::{
    drawing::Drawing,
    image::File,
    shape::{Point, Rect},
    thing::{Kind, Thing},
    words::Font,
};

/// Fields that only keep the books. They say nothing about how somebody wants the board.
const BOOKS: [&str; 5] = ["version", "versionNonce", "updated", "index", "boundElements"];
/// Where something is. For a text in a box and for an attached arrow, this follows from what they belong to.
const PLACE: [&str; 7] = ["x", "y", "width", "height", "angle", "points", "text"];

/// The things that are different, each with how it was and how it is now.
#[derive(Clone, Debug, Default)]
pub struct Step {
    pieces: Vec<Piece>,
    /// What those belong to, and the texts of these. A new arrow needs both of its boxes, also when somebody took one away
    /// meanwhile.
    around: Vec<Arc<Thing>>,
    /// The bytes of the images among them.
    files: Vec<File>,
    /// What lies over or under other things than before: where each one was, and where it is. Each list is in its own order.
    moved: [Vec<Layered>; 2],
    /// It takes something back, so it gives way to whatever is newer.
    gives_way: bool,
}

#[derive(Clone, Debug)]
struct Piece {
    before: Option<Arc<Thing>>,
    after: Option<Arc<Thing>>,
    /// Where it lies, before and after: how many are below it, and which one is right below.
    above: [Option<(usize, String)>; 2],
}

/// A thing with those that it lies right above, the nearest first. The bottom of the board has no name.
#[derive(Clone, Debug)]
struct Layered {
    id: String,
    below: Vec<String>,
}

/// So many of the things below one are enough to find its place again when some of those are gone.
const BELOW: usize = 8;

/// What has to move to get from one order to the other. As few as possible, because the others were in nobody's hand. When two
/// change places, the one that is still the very same thing stays.
fn moved<'a>(before: &'a Drawing, after: &'a Drawing) -> [Vec<Layered>; 2] {
    let both = |of: &'a Drawing, other: &Drawing| -> Vec<&'a str> {
        of.things().map(Thing::id).filter(|id| other.thing(id).is_some()).collect()
    };
    let (old, new) = (both(before, after), both(after, before));
    if old == new {
        return Default::default();
    }
    // How many of the untouched ones lie below each of the others. Where that changed, it was moved.
    let is_same =
        |id: &str| before.shared_thing(id).zip(after.shared_thing(id)).is_some_and(|(a, b)| Arc::ptr_eq(a, b));
    let gaps = |order: &[&'a str]| -> HashMap<&'a str, usize> {
        let mut below = 0;
        let count = |id: &&'a str| {
            below += usize::from(is_same(id));
            (*id, below)
        };
        order.iter().map(count).collect()
    };
    let (old_gaps, new_gaps) = (gaps(&old), gaps(&new));
    let new: Vec<_> = new.into_iter().filter(|id| old_gaps[id] == new_gaps[id]).collect();
    let places: HashMap<_, _> = old.iter().enumerate().map(|(at, id)| (*id, at)).collect();
    // The longest part that is still in the same order.
    let mut ends: Vec<usize> = Vec::new();
    let place = |at: usize| places[new[at]];
    let mut before_it = Vec::new();
    for at in 0..new.len() {
        let length = ends.partition_point(|end| place(*end) < place(at));
        before_it.push(length.checked_sub(1).map(|last| ends[last]));
        if length == ends.len() { ends.push(at) } else { ends[length] = at }
    }
    let mut stays = HashSet::new();
    let mut next = ends.last().copied();
    while let Some(at) = next {
        stays.insert(new[at]);
        next = before_it[at];
    }
    // With what is only in one of them, because that has to find its place among those that move.
    let layered = |drawing: &Drawing| -> Vec<Layered> {
        let moves = drawing.things().map(Thing::id).filter(|id| !stays.contains(id));
        let next = |id: &str| drawing.below(id).map(str::to_owned);
        let below = |id: &str| std::iter::successors(next(id), |id| if id.is_empty() { None } else { next(id) });
        moves.map(|id| Layered { id: id.to_owned(), below: below(id).take(BELOW).collect() }).collect()
    };
    [layered(before), layered(after)]
}

impl Layered {
    /// What it would lie on now.
    fn nearest(&self, drawing: &Drawing) -> Option<&str> {
        self.below.iter().map(String::as_str).find(|id| id.is_empty() || drawing.has_id(id))
    }
}

impl Piece {
    fn id(&self) -> &str {
        self.after.as_ref().or(self.before.as_ref()).map_or("", |thing| thing.id())
    }
}

/// Whether it takes its place from something else.
fn is_led(thing: &Thing) -> bool {
    thing.needs().next().is_some()
}

/// All that decides where its texts and arrows are.
fn stands(thing: &Thing) -> (Rect, f64, Kind) {
    (thing.rect(), thing.angle(), thing.kind())
}

/// All that decides how high something has to be for its text.
fn room<'a>(drawing: &'a Drawing, id: &str) -> Option<(Kind, Point, &'a str, Font, f64)> {
    let (thing, label) = drawing.thing(id).zip(drawing.label(id))?;
    Some((thing.kind(), thing.rect().size(), label.words(), label.font(), label.line()))
}

/// Whether two states of a thing differ in no field but these and the books.
pub(crate) fn same_but(a: &Thing, b: &Thing, fields: &[&str]) -> bool {
    a.differing(b).all(|field| BOOKS.contains(&field) || fields.contains(&field))
}

/// Whether nobody decided anything else about it. Losing its group is nothing that somebody decided about it.
fn means_the_same(a: &Thing, b: &Thing) -> bool {
    if is_led(a) && is_led(b) {
        same_but(a, b, &[&PLACE[..], &["startBinding", "endBinding", "frameId"]].concat()) && a.ends() == b.ends()
    } else {
        same_but(a, b, &["frameId"])
    }
}

impl Step {
    pub fn between(before: &Drawing, after: &Drawing) -> Self {
        let mut pieces = Vec::new();
        let mut add = |old: Option<&Arc<Thing>>, new: Option<&Arc<Thing>>| {
            let id = new.or(old).expect("there is one").id();
            let above = [(old, before), (new, after)].map(|(thing, drawing)| {
                let id = thing?.id();
                Some((drawing.height_of(id)?, drawing.below(id)?.to_owned()))
            });
            debug_assert!(!id.is_empty());
            pieces.push(Piece { before: old.cloned(), after: new.cloned(), above });
        };
        for old in before.shared() {
            let new = after.shared_thing(old.id());
            if new.is_none_or(|new| !Arc::ptr_eq(old, new) && !same_but(old, new, &[])) {
                add(Some(old), new);
            }
        }
        for new in after.shared().filter(|new| before.shared_thing(new.id()).is_none()) {
            add(None, Some(new));
        }

        let mut around: Vec<Arc<Thing>> = Vec::new();
        let mut next: Vec<String> = pieces.iter().map(|piece| piece.id().to_owned()).collect();
        let mut seen: BTreeSet<String> = next.iter().cloned().collect();
        while let Some(id) = next.pop() {
            let mut is_known = false;
            for drawing in [after, before] {
                let Some(thing) = drawing.shared_thing(&id) else { continue };
                if !std::mem::replace(&mut is_known, true) {
                    around.push(thing.clone());
                }
                let label = drawing.label(&id).map(Thing::id);
                let more = thing.needs().chain(thing.group()).chain(label).map(str::to_owned);
                next.extend(more.filter(|id| seen.insert(id.clone())));
            }
        }
        // Whatever this can bring back has its image with it. They are shared and not copied.
        let both = pieces.iter().flat_map(|piece| piece.before.iter().chain(&piece.after)).chain(&around);
        let files: BTreeSet<_> = both.filter_map(|thing| thing.text_field("fileId")).collect();
        let files = files.into_iter().filter_map(|id| after.file_of(id).or(before.file_of(id))).cloned().collect();
        Self { pieces, around, files, moved: moved(before, after), ..Self::default() }
    }

    /// Everything that it adds, changes or takes away.
    pub(crate) fn ids(&self) -> impl Iterator<Item = &str> {
        self.pieces.iter().filter_map(|piece| piece.before.as_ref().or(piece.after.as_ref())).map(|thing| thing.id())
    }

    /// Whether all that it is about is on this board as it was. Then nobody did anything to it since.
    pub fn fits(&self, drawing: &Drawing) -> bool {
        self.pieces.iter().all(|piece| match (&piece.before, drawing.thing(piece.id())) {
            (Some(before), Some(there)) => same_but(before, there, &[]),
            (before, there) => before.is_none() && there.is_none(),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty() && self.moved[1].is_empty()
    }

    /// Takes this back, or does it again after that. What changed since stays.
    pub fn undone(self) -> Self {
        let turn =
            |Piece { before, after, above: [old, new] }| Piece { before: after, after: before, above: [new, old] };
        let pieces: Vec<_> = self.pieces.into_iter().map(turn).collect();
        let [old, new] = self.moved;
        Self { pieces, around: self.around, files: self.files, moved: [new, old], gives_way: true }
    }

    /// Does the same on a board that may look different by now.
    pub fn apply(&self, drawing: &mut Drawing) {
        let start = drawing.clone();
        self.files.iter().for_each(|file| drawing.add_file(file.clone()));
        let mut work = Work::new(self);
        let mut gone = Vec::new();
        for piece in &self.pieces {
            let id = piece.id();
            work.touched.insert(id.to_owned());
            // Undo brings nothing back that somebody else took away since.
            if let Some(after) = piece.after.as_ref().filter(|_| !self.gives_way) {
                let is_new = piece
                    .before
                    .as_ref()
                    .is_none_or(|before| after.holder().is_some() && !means_the_same(before, after));
                if is_new {
                    after.needs().for_each(|id| work.bring(id, drawing));
                }
            }
            match (drawing.thing(id), &piece.before, &piece.after) {
                (None, _, None) => {}
                (Some(there), before, None) => {
                    let is_mine = |before: &Arc<Thing>| {
                        // Somebody may have written in it since.
                        means_the_same(before, there) && (is_led(there) || work.words(id) == drawing.words(id))
                    };
                    if !self.gives_way || before.as_ref().is_some_and(is_mine) {
                        gone.push(id.to_owned());
                    }
                }
                (None, before, Some(after)) => {
                    // Somebody took a thing away that was only moved here. That has nothing of the owner in it.
                    let only_moved = before.as_ref().is_some_and(|before| {
                        same_but(before, after, &["x", "y", "points", "frameId"]) || means_the_same(before, after)
                    });
                    if !only_moved && !(self.gives_way && before.is_some()) {
                        work.bring(id, drawing);
                    }
                }
                (Some(_), before, Some(after)) => {
                    let nothing = Thing::default();
                    let before = before.as_deref().unwrap_or(&nothing);
                    drawing.change(id, |there| self.merge(there, before, after));
                }
            }
        }
        // From the bottom to the top, so that each one finds the one below it in its place already.
        work.brought.sort_by_key(|(place, _)| *place);
        drawing.stack(&work.brought.drain(..).map(|(_, moves)| moves).collect::<Vec<_>>());
        // A text goes and stays with what it is in, when both were made at once.
        let going: HashSet<_> = gone.iter().map(String::as_str).collect();
        let stays = |id: &str| work.piece(id).is_some_and(|piece| piece.after.is_none()) && !going.contains(id);
        let is_lost = |id: &&String| !drawing.thing(id).and_then(Thing::holder).is_some_and(stays);
        let lost: Vec<_> = gone.iter().filter(is_lost).cloned().collect();
        drawing.delete(&lost);
        // An arrow goes with its box, and a text with both.
        loop {
            let is_lost = |thing: &Thing| thing.needs().any(|need| drawing.thing(need).is_none());
            let lost = work.touched.iter().filter(|id| drawing.thing(id).is_some_and(is_lost));
            let lost: Vec<_> = lost.cloned().collect();
            if lost.is_empty() {
                break;
            }
            drawing.delete(&lost);
        }
        self.lay_over(drawing, &start);
        work.tidy(drawing, &start);
    }

    /// Puts things over or under others, unless somebody did that since.
    fn lay_over(&self, drawing: &mut Drawing, start: &Drawing) {
        let [was, is] = &self.moved;
        let is_newer =
            |layered: &&Layered| start.has_id(&layered.id) && layered.nearest(start) != start.below(&layered.id);
        let newer: HashSet<_> =
            was.iter().filter(|_| self.gives_way).filter(is_newer).map(|layered| &layered.id).collect();
        let moves = is.iter().filter(|layered| !newer.contains(&layered.id));
        let moves = moves.filter_map(|layered| Some((layered.id.clone(), layered.nearest(drawing)?.to_owned())));
        drawing.put_above(&moves.collect::<Vec<_>>());
    }

    /// The fields that are different, unless somebody changed them since.
    fn merge(&self, there: &mut Thing, before: &Thing, after: &Thing) {
        for field in before.differing(after).filter(|field| !BOOKS.contains(field)) {
            if self.gives_way && there.get(field) != before.get(field) {
                continue;
            }
            match after.get(field) {
                Some(now) => there.put(field.to_owned().into(), now.clone()),
                None => there.remove(field),
            }
        }
    }
}

/// A step while it is done on a board, with its pieces by the ids that they are looked up by.
struct Work<'a> {
    step: &'a Step,
    pieces: HashMap<&'a str, &'a Piece>,
    around: HashMap<&'a str, &'a Arc<Thing>>,
    /// The texts among those, by what they are in.
    labels: HashMap<&'a str, Vec<&'a Arc<Thing>>>,
    /// The same as they were before.
    old_labels: HashMap<&'a str, &'a Arc<Thing>>,
    touched: BTreeSet<String>,
    /// What came back, by where it lay, with what was right below.
    brought: Vec<(usize, (String, String))>,
}

impl<'a> Work<'a> {
    fn new(step: &'a Step) -> Self {
        let mut labels: HashMap<_, Vec<_>> = HashMap::new();
        for label in &step.around {
            if let Some(holder) = label.holder() {
                labels.entry(holder).or_default().push(label);
            }
        }
        let mut old_labels = HashMap::new();
        for label in step.pieces.iter().filter_map(|piece| piece.before.as_ref()) {
            if let Some(holder) = label.holder() {
                old_labels.entry(holder).or_insert(label);
            }
        }
        Self {
            step,
            pieces: step.pieces.iter().map(|piece| (piece.id(), piece)).collect(),
            around: step.around.iter().map(|thing| (thing.id(), thing)).collect(),
            labels,
            old_labels,
            touched: BTreeSet::new(),
            brought: Vec::new(),
        }
    }

    fn piece(&self, id: &str) -> Option<&'a Piece> {
        self.pieces.get(id).copied()
    }

    /// Puts something back that isn't there any more. A new arrow brings both of its boxes, and a text brings what it is in. An
    /// older arrow brings nothing, and neither does undo. Without its boxes it goes again in the end.
    fn bring(&mut self, id: &str, drawing: &mut Drawing) {
        let piece = self.piece(id);
        let Some(thing) = self.stood(id).filter(|_| drawing.thing(id).is_none()) else { return };
        let is_new = piece.is_some_and(|piece| piece.before.is_none());
        let gives_way = self.step.gives_way;
        if !gives_way && (is_new || thing.holder().is_some()) {
            thing.needs().for_each(|id| self.bring(id, drawing));
        }
        drawing.add(thing.clone(), None);
        if let Some((place, below)) = piece.and_then(|piece| piece.above[1].clone()) {
            self.brought.push((place, (id.to_owned(), below)));
        }
        self.touched.insert(id.to_owned());
        if !gives_way {
            for label in self.labels.get(id).cloned().unwrap_or_default() {
                self.bring(label.id(), drawing);
            }
        }
    }

    /// How something was right after this step, for whoever made it.
    fn stood(&self, id: &str) -> Option<&'a Arc<Thing>> {
        self.piece(id).map_or_else(|| self.around.get(id).copied(), |piece| piece.after.as_ref())
    }

    /// The text that something had when this step began.
    fn words(&self, id: &str) -> &'a str {
        let is_old = |label: &&&Arc<Thing>| self.piece(label.id()).is_none();
        let label = self.old_labels.get(id).or_else(|| self.labels.get(id)?.iter().find(is_old)).copied();
        let itself = || self.piece(id).and_then(|piece| piece.before.as_ref());
        label.or_else(itself).map_or("", |thing| thing.words())
    }

    /// Everything knows its texts and arrows again, and these are where they belong.
    fn tidy(mut self, drawing: &mut Drawing, start: &Drawing) {
        let mut out_of_place = BTreeSet::new();
        // Two who changed a text and its box at once can leave too little room for it.
        let holders = self.touched.iter().filter_map(|id| drawing.thing(id)?.holder());
        let boxes: BTreeSet<_> = holders.chain(self.touched.iter().map(String::as_str)).map(str::to_owned).collect();
        for id in boxes {
            let Some(thing) = drawing.thing(&id).filter(|thing| thing.kind().is_shape()) else { continue };
            // It is slow to break a text into lines, and most of the time nothing about that changed.
            if room(start, &id).is_some_and(|room_then| room(drawing, &id) == Some(room_then)) {
                continue;
            }
            let (height, needed) = (thing.rect().size()[1], drawing.needed(&id));
            if needed > height + 1. {
                drawing.grow(&id, needed);
                self.touched.insert(id);
            }
        }
        let touched = &self.touched;
        // As long as nothing came, went or belongs to something else now, everything still knows its own.
        let is_there = |id: &String| start.thing(id).is_some() && drawing.thing(id).is_some();
        let mut is_known = touched.iter().all(is_there);
        for id in touched {
            let Some(thing) = drawing.thing(id) else { continue };
            let old = start.thing(id);
            if is_led(thing) || old.is_some_and(is_led) {
                if is_known && old.is_some_and(|old| old.needs().eq(thing.needs())) {
                    out_of_place.insert(id.clone());
                    continue;
                }
                is_known = false;
                let needs = |thing: &Thing| thing.needs().map(str::to_owned).collect::<Vec<_>>();
                let (now, was) = (needs(thing), old.map(needs).unwrap_or_default());
                was.iter().filter(|id| !now.contains(id)).for_each(|holder| drawing.unbind(id, holder));
                drawing.bind(id);
                out_of_place.insert(id.clone());
            }
        }
        for id in touched {
            if !is_known {
                drawing.drop_strangers(id);
            }
            // Its group can be gone by now.
            if drawing.thing(id).and_then(Thing::group).is_some_and(|group| drawing.thing(group).is_none()) {
                drawing.change(id, |thing| thing.set("frameId", Value::Null));
            }
            let Some(thing) = drawing.thing(id).filter(|thing| !is_led(thing)) else { continue };
            let is_moved = start.thing(id).is_none_or(|old| stands(old) != stands(thing));
            if is_moved || thing.kind() == Kind::Text {
                out_of_place.extend(thing.bound().map(str::to_owned));
            }
        }
        // Whoever made the step saw where they are. That holds as long as nothing that they belong to stands elsewhere.
        let is_right = |id: &String| {
            let is_as_made = |id: &str| {
                let stood = self.stood(id).zip(drawing.thing(id));
                stood.is_some_and(|(stood, now)| stands(stood) == stands(now))
            };
            let made = self.piece(id).and_then(|piece| piece.after.as_ref());
            let is_whole = made.zip(drawing.thing(id)).is_some_and(|(made, now)| same_but(made, now, &[]));
            is_whole && drawing.thing(id).is_some_and(|thing| thing.needs().all(is_as_made))
        };
        let wrong: Vec<_> = out_of_place.iter().filter(|id| !is_right(id)).cloned().collect();
        // Arrows first, because their texts lie on them.
        let is_arrow = |id: &String| drawing.thing(id).is_some_and(|thing| thing.kind() == Kind::Arrow);
        let (arrows, others): (Vec<_>, Vec<_>) = wrong.into_iter().partition(is_arrow);
        drawing.lead_each(&arrows);
        others.iter().for_each(|id| drawing.lay(id));
        for id in touched.union(&out_of_place) {
            drawing.change(id, |thing| {
                let version = thing.number_of("version") as i64 + 1;
                thing.set("version", version);
                thing.set("versionNonce", version.wrapping_mul(0x9e37_79b9) & 0x7fff_ffff);
            });
        }
    }
}

impl Drawing {
    /// Whether two boards look the same and mean the same. How often something changed doesn't count.
    pub fn is_like(&self, other: &Self) -> bool {
        let ids = |drawing: &Self| drawing.things().map(|thing| thing.id().to_owned()).collect::<Vec<_>>();
        ids(self) == ids(other) && Step::between(self, other).is_empty()
    }

    fn unbind(&mut self, id: &str, holder: &str) {
        self.change(holder, |holder| holder.unbind(|other| other == id));
    }

    /// Lets something forget texts and arrows that are gone or belong to something else.
    fn drop_strangers(&mut self, id: &str) {
        let Some(thing) = self.thing(id) else { return };
        let is_strange = |other: &&str| self.thing(other).is_none_or(|other| other.needs().all(|need| need != id));
        let strangers: Vec<_> = thing.bound().filter(is_strange).map(str::to_owned).collect();
        strangers.iter().for_each(|other| self.unbind(other, id));
    }
}

/// One edit of a text, from its first letter to its last. Every letter goes to the board at once, and all of them together are
/// one thing to undo. The board itself hears of it with [`Board::begin`](crate::Board::begin) and
/// [`Board::end`](crate::Board::end).
pub struct Typing {
    pub id: String,
    /// All of it so far.
    all: Option<Step>,
}

impl Typing {
    pub fn new(id: &str) -> Self {
        Self { id: id.into(), all: None }
    }

    /// What the text in the field changes on the board as it is now.
    pub fn types(&mut self, drawing: &Drawing, text: &str) -> Step {
        let mut before = drawing.clone();
        // From the beginning, so a box that needs less room again gets its old size.
        self.all.take().into_iter().for_each(|all| all.undone().apply(&mut before));
        let mut after = before.clone();
        after.write(&self.id, text);
        self.all = Some(Step::between(&before, &after));
        Step::between(drawing, &after)
    }

    /// All of it as one step, when they typed at all.
    pub fn done(self) -> Option<Step> {
        self.all
    }
}
