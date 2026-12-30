//! The owner and an agent change one board at the same time.

mod common;

use std::collections::{BTreeMap, VecDeque};

use common::{Random, add_box, arrows, check, ids, rect, texts};
use steno_board::{Agent, Board, Change, Drawing, Grip, Kind, Layer, Rect, Step, Typing};

fn after(drawing: &Drawing, change: impl FnOnce(&mut Drawing)) -> Drawing {
    let mut new = drawing.clone();
    change(&mut new);
    new
}

/// Two boxes in a group, one beside it, and an arrow with a text.
fn shop() -> Drawing {
    let mut drawing = Drawing::default();
    drawing.draw("g", Kind::Group, Rect::new([-30., -30.], [160., 260.]));
    add_box(&mut drawing, "a", "Shop", [0., 0.]);
    add_box(&mut drawing, "b", "Mail", [0., 140.]);
    add_box(&mut drawing, "c", "Bank", [400., 0.]);
    drawing.connect("e", ["a", "b"]);
    drawing.write("e", "order");
    drawing
}

#[test]
fn every_change_can_be_taken_back_and_done_again() {
    let before = shop();
    let all = ["a", "b", "c"].map(str::to_owned);
    type Work = Box<dyn Fn(&mut Drawing)>;
    let changes: [(&str, Work); 9] = [
        ("move", Box::new(|drawing| drawing.shift(&ids(["a"]), [40., -20.]))),
        ("move a group", Box::new(|drawing| drawing.shift(&ids(["g"]), [40., 500.]))),
        ("write", Box::new(|drawing| drawing.write("a", "A long text that needs more than one line in its box"))),
        ("write on an arrow", Box::new(|drawing| drawing.write("e", ""))),
        ("delete a box", Box::new(|drawing| drawing.delete(&ids(["b"])))),
        ("delete a group", Box::new(|drawing| drawing.delete(&ids(["g"])))),
        ("turn", Box::new(move |drawing| drawing.turn(&all, 1.))),
        ("connect", Box::new(|drawing| drawing.connect("f", ["b", "c"]))),
        ("new", Box::new(|drawing| add_box(drawing, "d", "New", [400., 400.]))),
    ];
    for (name, change) in changes {
        let changed = after(&before, change);
        check(&changed, name);
        let step = Step::between(&before, &changed);
        assert!(!step.is_empty(), "{name}");
        let mut drawing = before.clone();
        step.apply(&mut drawing);
        assert!(drawing.is_like(&changed), "{name}");
        let back = step.undone();
        back.apply(&mut drawing);
        assert!(drawing.is_like(&before), "{name}: {} is not {}", drawing.file(), before.file());
        back.undone().apply(&mut drawing);
        assert!(drawing.is_like(&changed), "{name}");
        check(&drawing, name);
    }
}

#[test]
fn a_group_grows_with_the_text_in_it_and_both_get_their_old_size_back() {
    let before = shop();
    let long = "A long text that needs more than one line in its box, and then some more lines after that one";
    let mut drawing = after(&before, |drawing| drawing.delete(&ids(["e"])));
    let start = drawing.clone();
    let mut typing = Typing::new("b", "Mail");
    for text in ["A", long, "A long text that needs more than one line", long] {
        typing.types(&drawing.clone(), text).apply(&mut drawing);
        check(&drawing, text);
        assert_eq!(drawing.words("b"), text);
    }
    let [group, own] = ["g", "b"].map(|id| rect(&drawing, id));
    assert!(own.size()[1] > 100. && group.bottom == own.bottom + 30.);
    let all = typing.done().unwrap().undone();
    all.apply(&mut drawing);
    assert!(drawing.is_like(&start));
    all.undone().apply(&mut drawing);
    assert_eq!((rect(&drawing, "g"), rect(&drawing, "b")), (group, own));
}

/// The agent goes on while the owner thinks about it.
#[test]
fn undo_leaves_what_is_newer() {
    let before = shop();
    let undone = |changed: &Drawing| Step::between(&before, changed).undone();
    let wrote = after(&before, |drawing| drawing.write("b", "A long text that needs more than one line in its box"));

    // The group is higher by now than the owner's text made it.
    let mut now = after(&wrote, |drawing| {
        drawing.pull(&ids(["g"]), Grip::Size([0, 1]), [[0., 0.], [0., 90.]], Default::default());
    });
    let height = rect(&now, "g").bottom;
    undone(&wrote).apply(&mut now);
    assert_eq!((rect(&now, "g").bottom, now.words("b"), rect(&now, "b").size()[1]), (height, "Mail", 60.));
    // A text that somebody changed after the owner did.
    let mut now = after(&wrote, |drawing| drawing.write("b", "Till"));
    undone(&wrote).apply(&mut now);
    assert_eq!(now.words("b"), "Till");
    check(&now, "text");
    // A box that they moved and that has a new place since, or is gone. Its arrow follows where it is now.
    let moved = after(&before, |drawing| drawing.shift(&ids(["b"]), [10., 10.]));
    let mut now = after(&moved, |drawing| drawing.shift(&ids(["b"]), [30., 0.]));
    undone(&moved).apply(&mut now);
    assert_eq!([rect(&now, "b").x, rect(&now, "b").y], [40., 140.]);
    check(&now, "moved");
    let mut now = after(&wrote, |drawing| drawing.delete(&ids(["b"])));
    undone(&wrote).apply(&mut now);
    assert!(now.thing("b").is_none() && now.label("b").is_none());
    check(&now, "gone");
    // An arrow that they deleted comes back only between boxes that are still there.
    let deleted = after(&before, |drawing| drawing.delete(&ids(["e"])));
    let mut now = after(&deleted, |drawing| drawing.delete(&ids(["b"])));
    undone(&deleted).apply(&mut now);
    assert!(now.thing("b").is_none() && now.thing("e").is_none());
    check(&now, "arrow");
    let mut now = after(&deleted, |drawing| drawing.shift(&ids(["b"]), [300., 300.]));
    undone(&deleted).apply(&mut now);
    assert_eq!(arrows(&now), ["Shop > Mail: order"]);
    check(&now, "arrow to a box that moved");
    // A box that they added, with a text since.
    let added = after(&before, |drawing| drawing.draw("d", Kind::Box, Rect::new([0., 700.], [100., 60.])));
    let mut now = after(&added, |drawing| drawing.write("d", "Till"));
    undone(&added).apply(&mut now);
    assert_eq!(now.words("d"), "Till");
}

#[test]
fn what_the_owner_changed_comes_back_when_somebody_took_it_away_meanwhile() {
    let before = shop();
    let without = after(&before, |drawing| drawing.delete(&ids(["b"])));
    let apply = |change: &dyn Fn(&mut Drawing)| {
        let mut now = without.clone();
        Step::between(&before, &after(&before, change)).apply(&mut now);
        check(&now, &now.file());
        (texts(&now), arrows(&now))
    };
    let gone = (ids(["", "Shop", "Bank"]), Vec::new());
    // Somebody who only moves a box doesn't want it back.
    assert_eq!(apply(&|drawing| drawing.shift(&ids(["b"]), [50., 0.])), gone);
    assert_eq!(apply(&|drawing| drawing.write("e", "Mine")), gone);
    assert_eq!(apply(&|drawing| drawing.write("b", "Mine")).0, ["", "Shop", "Bank", "Mine"]);
    let (texts, arrows) = apply(&|drawing| drawing.connect("f", ["b", "c"]));
    assert_eq!((&texts[3], arrows), (&"Mail".to_owned(), ids(["Mail > Bank"])));
}

/// In a file from Excalidraw, an arrow can lie below its boxes.
#[test]
fn undo_brings_an_arrow_back_that_lies_below_its_box() {
    let mut drawing = Drawing::default();
    add_box(&mut drawing, "a", "Shop", [0., 0.]);
    drawing.draw_line("e", Kind::Arrow, [[50., 30.], [600., 30.]]);
    drawing.write("e", "order");
    add_box(&mut drawing, "b", "Mail", [500., 0.]);
    drawing.pull_end("e", 1, [550., 30.]);
    assert_eq!(arrows(&drawing), ["Shop > Mail: order"]);
    let deleted = after(&drawing, |drawing| drawing.delete(&ids(["b"])));
    let mut now = deleted.clone();
    Step::between(&drawing, &deleted).undone().apply(&mut now);
    assert!(now.is_like(&drawing), "{}", now.file());
    check(&now, "back again");
}

/// What the owner wants of one thing.
#[derive(Clone, Debug, Default, PartialEq)]
struct Wanted {
    words: Option<String>,
    place: Option<[f64; 2]>,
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

/// The owner works in the window with what they saw last, while agents answer and nothing arrives at once. All that they did
/// stays, all that they took back is gone, and nobody loses what an agent did meanwhile.
#[test]
fn whatever_comes_in_between_what_the_owner_did_stays() {
    let parts: Vec<_> =
        (0..4).map(|part| std::thread::spawn(move || random_owners(part * 100..part * 100 + 100))).collect();
    let mut all = [0; 4];
    for counts in parts.into_iter().map(|part| part.join().unwrap()) {
        all.iter_mut().zip(counts).for_each(|(all, count)| *all += count);
    }
    assert!(all.iter().all(|count| *count > 1_000), "{all:?}, so this proves little");
}

fn random_owners(seeds: std::ops::Range<u64>) -> [usize; 4] {
    let (mut changes, mut undone, mut late, mut refused) = (0, 0, 0, 0);
    for seed in seeds {
        let mut random = Random(seed);
        let mut board = Board::default();
        let mut shown = Drawing::default();
        let mut on_the_way: VecDeque<Step> = VecDeque::new();
        // With what they wanted before that.
        let mut done: Vec<(Step, BTreeMap<String, Option<Wanted>>)> = Vec::new();
        let mut wanted: BTreeMap<String, Wanted> = BTreeMap::new();
        // What agents made, until somebody takes it away.
        let mut made: Vec<String> = Vec::new();
        for round in 1..60 {
            // Somebody asks an agent for something, and that can be about what the owner did. Sometimes they regret it.
            if on_the_way.is_empty() && random.below(20) == 0 {
                let old = board.clone();
                let all: Vec<_> = old.drawing().things().map(|thing| thing.id().to_owned()).collect();
                let held = random.one_of(&all).filter(|_| random.below(2) == 0);
                board.hold(held.as_slice());
                let name = |random: &mut Random| random.one_of(&all).unwrap_or("x".into());
                let boxes = serde_json::json!([
                    { "id": name(&mut random), "text": "Asked", "color": "green", "x": random.about(500), "y": random.about(500) },
                    { "id": name(&mut random), "group": "Asked", "kind": "diamond" },
                ]);
                let lines =
                    serde_json::json!([{ "from": name(&mut random), "to": name(&mut random), "text": "asked" }]);
                let change = serde_json::json!({ "boxes": boxes, "arrows": lines, "remove": [name(&mut random)] });
                let outcome = board.change(Agent::Asked, serde_json::from_value(change.clone()).unwrap());
                let told = format!("seed {seed}, round {round}: {change}");
                check(board.drawing(), &told);
                for id in held.iter().filter(|id| old.drawing().thing(id).unwrap().holder().is_none()) {
                    let is = board.drawing().thing(id).map(|thing| (thing.kind(), board.drawing().words(id)));
                    let was = old.drawing().thing(id).map(|thing| (thing.kind(), old.drawing().words(id)));
                    assert_eq!(is, was, "{id}, {told}");
                }
                if random.below(2) == 0 {
                    board.edit(&outcome.step.undone());
                    let ids =
                        |board: &Board| board.drawing().things().map(|thing| thing.id().to_owned()).collect::<Vec<_>>();
                    let left = Step::between(old.drawing(), board.drawing());
                    assert!(
                        board.drawing().is_like(old.drawing()),
                        "{told}\n{:?}\n{:?}\n{left:#?}",
                        ids(&old),
                        ids(&board)
                    );
                } else {
                    let is_same = |id: &str| {
                        let [old, new] =
                            [&old, &board].map(|board| (board.drawing().thing(id), board.drawing().label(id)));
                        old == new
                    };
                    // They have no other opinion on what they asked for.
                    wanted
                        .iter_mut()
                        .filter(|(id, _)| !is_same(id))
                        .for_each(|(_, wanted)| *wanted = Wanted::default());
                    made.retain(|id| board.drawing().thing(id).is_some());
                    done.clear();
                }
                board.hold(&[]);
                shown = board.drawing().clone();
            }
            let of = |drawing: &Drawing, kinds: &[Kind]| -> Vec<String> {
                let all = drawing.things().filter(|thing| kinds.contains(&thing.kind()) && thing.holder().is_none());
                all.map(|thing| thing.id().to_owned()).collect()
            };
            let boxes = of(&shown, &[Kind::Box, Kind::Ellipse, Kind::Diamond]);
            let lines = of(&shown, &[Kind::Arrow]);
            let new = format!("mine-{round}");
            let mut wants = BTreeMap::new();
            let mut view = shown.clone();
            match random.below(15) {
                0 | 9 => {
                    if let Some(id) = random.one_of(&boxes) {
                        view.shift(std::slice::from_ref(&id), [random.about(200), random.about(200)]);
                        // What is grouped with it goes along.
                        for id in boxes.iter().filter(|id| rect(&shown, id) != rect(&view, id)) {
                            let place = Some([rect(&view, id).x, rect(&view, id).y]);
                            wants.insert(id.clone(), Wanted { place, ..Wanted::default() });
                        }
                    }
                }
                10 => {
                    let all = [&boxes[..], &lines[..]].concat();
                    let some: Vec<_> = (0..1 + random.below(5)).filter_map(|_| random.one_of(&all)).collect();
                    match random.below(4) {
                        0 => {
                            let all = [Layer::Front, Layer::Forward, Layer::Backward, Layer::Back];
                            view.layer(&some, all[random.below(4)]);
                        }
                        1 => view.bundle(&some, &new),
                        2 => view.unbundle(&some),
                        _ => {
                            view.duplicate(&some, [40., 40.], &new);
                            let copies = [Kind::Box, Kind::Ellipse, Kind::Diamond, Kind::Arrow];
                            let copies = of(&view, &copies).into_iter();
                            for id in copies.filter(|id| shown.thing(id).is_none()) {
                                wants.insert(id, Wanted { is_there: Some(true), ..Wanted::default() });
                            }
                        }
                    }
                }
                11 => {
                    let some: Vec<_> = random.one_of(&lines).into_iter().collect();
                    view.corner(&some, random.below(3) > 0);
                    view.pull(
                        &some,
                        Grip::Between(random.below(3)),
                        [[0., 0.], [random.about(400), 90.]],
                        Default::default(),
                    );
                }
                1 | 2 | 8 => {
                    let all = if random.below(3) == 0 { &lines } else { &boxes };
                    if let Some(id) = random.one_of(all) {
                        let words = format!("Mine {round}{}", " and more".repeat(random.below(8)));
                        view.write(&id, &words);
                        wants.insert(id, Wanted { words: Some(words), is_there: Some(true), place: None });
                    }
                }
                3 => {
                    let at = [random.below(900) as f64, random.below(900) as f64];
                    view.draw(&new, Kind::Box, Rect::new(at, [150., 60.]));
                    wants.insert(new.clone(), Wanted { place: Some(at), is_there: Some(true), words: None });
                }
                4 | 5 => {
                    let all = if random.below(2) == 0 { &lines } else { &boxes };
                    if let Some(id) = random.one_of(all) {
                        let gone = shown.arrows(&id).map(|arrow| arrow.id().to_owned()).chain([id.clone()]);
                        wants.extend(gone.map(|id| (id, Wanted { is_there: Some(false), ..Wanted::default() })));
                        view.delete(&[id]);
                    }
                }
                6 => {
                    if let Some((from, to)) = random.one_of(&boxes).zip(random.one_of(&boxes))
                        && from != to
                        && view.arrow([&from, &to]).is_none()
                    {
                        view.connect(&new, [&from, &to]);
                        wants.insert(new.clone(), Wanted { is_there: Some(true), ..Wanted::default() });
                    }
                }
                // They take back the last thing that they did.
                7 => {
                    if let Some((step, before)) = done.pop() {
                        let step = step.undone();
                        step.apply(&mut shown);
                        for (id, before) in before {
                            let is_mine = id.starts_with("mine");
                            assert!(
                                !is_mine || before.is_some() || shown.thing(&id).is_none(),
                                "{id}: {}",
                                shown.file()
                            );
                            match before {
                                Some(before) => drop(wanted.insert(id, before)),
                                None => drop(wanted.remove(&id)),
                            }
                        }
                        on_the_way.push_back(step);
                        undone += 1;
                        view = shown.clone();
                    }
                }
                // An agent changes the board of this moment.
                _ => {
                    let old = board.drawing().clone();
                    let known: Vec<_> = old.things().map(|thing| thing.id().to_owned()).collect();
                    let names = ids(["a", "b", "c", "d", "nothing"]);
                    let mut name = || {
                        let all = if known.is_empty() || random.below(3) == 0 { &names } else { &known };
                        random.one_of(all).unwrap()
                    };
                    let names = [name(), name(), name(), name(), name()];
                    let words = ["Shop", "Office", "Bank", "Mail", "Stock", "Till", "Van"];
                    let color = ["red", "none", "blue"][random.below(3)];
                    let boxes: Vec<_> = (0..random.below(4))
                        .map(|at| {
                            let mut new = serde_json::json!({ "id": names[at], "text": words[random.below(7)] });
                            match random.below(6) {
                                0 => new["group"] = "East".into(),
                                1 => new["group"] = "".into(),
                                2 => new["color"] = color.into(),
                                3 => new["kind"] = "ellipse".into(),
                                4 => (new["x"], new["y"]) = (random.about(500).into(), random.about(500).into()),
                                _ => {}
                            }
                            new
                        })
                        .collect();
                    let lines: Vec<_> = (0..random.below(4))
                        .map(|at| serde_json::json!({ "from": names[at], "to": names[at + 1], "text": "then" }))
                        .collect();
                    let gone = &names[..random.below(2)];
                    let change = serde_json::json!({ "boxes": boxes, "arrows": lines, "remove": gone });
                    let outcome =
                        board.change(Agent::ByItself, serde_json::from_value::<Change>(change.clone()).unwrap());
                    refused += outcome.refused.len();
                    let now = board.drawing();
                    check(now, &format!("seed {seed}, round {round}: {change}"));
                    for id in &known {
                        let is_kept = now.thing(id).is_none() || old.words(id).is_empty() || !now.words(id).is_empty();
                        assert!(is_kept, "{id} lost its text, seed {seed}, round {round}: {change} {}", old.file());
                    }
                    made.retain(|id| now.thing(id).is_some());
                    let new = now.things().map(|thing| thing.id().to_owned()).filter(|id| old.thing(id).is_none());
                    made.extend(new.filter(|id| now.thing(id).unwrap().holder().is_none()));
                    changes += 1;
                }
            }
            let step = Step::between(&shown, &view);
            if !step.is_empty() {
                // As long as nobody else changes anything, everything lies as they see it.
                let order = |drawing: &Drawing| drawing.things().map(|thing| thing.id().to_owned()).collect::<Vec<_>>();
                let mut same = shown.clone();
                step.apply(&mut same);
                assert_eq!(order(&same), order(&view), "seed {seed}, round {round}");
                step.clone().undone().apply(&mut same);
                assert_eq!(order(&same), order(&shown), "seed {seed}, round {round}, taken back");
                let before = wants.keys().map(|id| (id.clone(), wanted.get(id).cloned())).collect();
                wants.into_iter().for_each(|(id, new)| wanted.entry(id).or_default().then(new));
                shown = view;
                done.push((step.clone(), before));
                on_the_way.push_back(step);
            }

            // Some of it arrives.
            while random.below(3) > 0
                && let Some(step) = on_the_way.pop_front()
            {
                board.edit(&step);
                check(board.drawing(), &format!("seed {seed}, round {round}"));
            }
            late += on_the_way.len();
            if random.below(3) == 0 && on_the_way.is_empty() {
                shown = board.drawing().clone();
                let told = format!("seed {seed}, round {round}: {}\n{wanted:#?}", board.read());
                for (id, Wanted { words, place, is_there }) in &wanted {
                    let there = shown.thing(id);
                    let is_arrow = there.is_none_or(|thing| thing.kind() == Kind::Arrow);
                    match is_there {
                        Some(false) => assert!(there.is_none(), "{id} came back, {told}"),
                        // An arrow goes with its box.
                        Some(true) if !is_arrow => assert!(there.is_some(), "{id} is gone, {told}"),
                        _ => {}
                    }
                    if there.is_some() {
                        assert!(
                            words.as_ref().is_none_or(|words| *words == shown.words(id)),
                            "{id}: {words:?}, {told}"
                        );
                        let is = [rect(&shown, id).x, rect(&shown, id).y];
                        assert!(place.is_none_or(|at| at == is), "{id}: {place:?} and not {is:?}, {told}");
                    }
                }
                for id in &made {
                    let is_wanted = wanted.get(id).is_none_or(|wanted| wanted.is_there != Some(false));
                    let is_arrow = id.starts_with('a');
                    assert!(shown.thing(id).is_some() || !is_wanted || is_arrow, "{id} of the agent is gone, {told}");
                }
            }
        }
    }
    [changes, undone, late, refused]
}
