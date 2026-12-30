//! The Notes of a Call, with made-up answers in place of a model.

mod common;

use std::collections::{HashMap, HashSet};

use common::Random;

use serde_json::{Value, json};
use steno_core::{
    SAMPLE_RATE,
    transcript::{SourceId, TurnId},
    word_lists::WordLists,
};
use steno_notes::{Call, Error, Kind, Line, Notes, Request, Said};

const MINUTE: u64 = 60 * SAMPLE_RATE as u64;
const ROOM: usize = 4096;

/// Turns that start a minute apart, from "Speaker: text".
fn turns<'a>(lines: &[&'a str]) -> Vec<Said<'a>> {
    let turn = |(number, line): (usize, &&'a str)| {
        let (speaker, text) = line.split_once(": ").unwrap();
        Said { turn: id(number as u32), start: number as u64 * MINUTE, speaker, text }
    };
    lines.iter().enumerate().map(turn).collect()
}

fn id(number: u32) -> TurnId {
    TurnId { source: SourceId(0), number }
}

fn call<'a>(turns: &'a [Said<'a>], lists: &'a WordLists) -> Call<'a> {
    Call { turns, lists, language: Some("English"), room: ROOM }
}

/// The number that the model sees in front of the line with these words.
fn number_of(request: &Request, words: &str) -> u64 {
    let mut lines = request.text.lines().filter(|line| line.starts_with(|char: char| char.is_ascii_digit()));
    let line = lines.find(|line| line.contains(words)).expect("the model doesn't see it");
    line.split_once('.').unwrap().0.parse().unwrap()
}

fn answer(todos: Value, open: Value, decisions: Value) -> String {
    json!({ "todos": todos, "open": open, "decisions": decisions }).to_string()
}

fn decision(request: &Request, words: &str, replaces: &str, text: &str) -> String {
    let from = number_of(request, words);
    answer(json!([]), json!([]), json!([{ "from": [from], "replaces": replaces, "text in English": text }]))
}

const NOTHING: &str = r#"{"outcome in English": "They talk.", "todos": [], "open": [], "decisions": []}"#;

fn texts(notes: &Notes) -> Vec<String> {
    notes.lines().iter().map(Line::to_string).collect()
}

const TRIP: [&str; 4] = [
    "Ann: Let's meet in the park on Thursday, then.",
    "Bo: Yes, the park on Thursday, that is a good plan.",
    "Ann: Wait, I have to work on Thursday. Can we do Friday?",
    "Bo: Friday is even better for me. So we meet on Friday.",
];

#[test]
fn a_line_follows_people_who_change_their_minds() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..2], &lists), 2 * MINUTE).unwrap();
    notes.take(&request, &decision(&request, "Yes, the park", "new", "Meet in the park on Thursday")).unwrap();
    let request = notes.during(&call(&turns, &lists), 4 * MINUTE).unwrap();
    assert!(request.text.contains("N1 decision: Meet in the park on Thursday"));
    notes.take(&request, &decision(&request, "Friday is even", "N1", "Meet in the park on Friday")).unwrap();
    assert_eq!(texts(&notes), ["Meet in the park on Friday"]);
    assert_eq!(notes.lines()[0].turns, [id(1), id(3)]);
}

#[test]
fn a_mind_can_change_within_one_long_turn() {
    let text = format!("Ann: We take the train. {} No, we take the bus after all.", "And so on. ".repeat(1_000));
    let (turns, lists) = (turns(&[&text]), WordLists::default());
    let call = call(&turns, &lists);
    let mut notes = Notes::default();
    let request = notes.during(&call, MINUTE).unwrap();
    notes.take(&request, &decision(&request, "the train", "new", "Take the train")).unwrap();
    let request = notes.during(&call, 2 * MINUTE).unwrap();
    notes.take(&request, &decision(&request, "the bus", "N1", "Take the bus")).unwrap();
    assert_eq!(texts(&notes), ["Take the bus"]);
}

/// Notes with these lines, each from the turn with this number, and the first request of the last pass.
fn before_the_last_pass(call: &Call, lines: &[(u64, &str)]) -> (Notes, Request) {
    lines_before_the_last_pass(call, lines, Kind::Decision)
}

fn lines_before_the_last_pass(call: &Call, lines: &[(u64, &str)], kind: Kind) -> (Notes, Request) {
    let mut notes = Notes::default();
    let request = notes.during(call, 9 * MINUTE).unwrap();
    let line = |(from, text): &(u64, &str)| json!({ "from": [from], "replaces": "new", "text in English": text });
    let lines = lines.iter().map(line).collect();
    let [mut todos, mut open, mut decisions] = [json!([]), json!([]), json!([])];
    *match kind {
        Kind::ToDo => &mut todos,
        Kind::Question => &mut open,
        Kind::Decision => &mut decisions,
    } = lines;
    notes.take(&request, &answer(todos, open, decisions)).unwrap();
    let request = notes.after(call).unwrap();
    (notes, request)
}

/// A handful is quickly read.
#[test]
fn a_few_lines_stay_without_asking() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let call = call(&turns, &lists);
    let mut notes = Notes::default();
    let request = notes.during(&call, 9 * MINUTE).unwrap();
    let line = json!({ "from": [4], "replaces": "new", "text in English": "Meet on Friday" });
    let lines = json!(vec![line; 4]);
    notes.take(&request, &answer(lines.clone(), lines.clone(), lines)).unwrap();
    assert!(notes.after(&call).is_none());
    assert_eq!(notes.lines().len(), 12);
}

fn entries(entries: &[(&[&str], &str)]) -> String {
    let entry = |(notes, keep): &(&[&str], &str)| json!({ "about": "it", "notes": notes, "keep": keep });
    json!({ "entries": entries.iter().map(entry).collect::<Vec<_>>() }).to_string()
}

#[test]
fn the_last_pass_makes_one_line_of_all_that_say_the_same() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let call = call(&turns, &lists);
    let lines = [
        (1, "Meet on Thursday"),
        (3, "Ann works on Thursday"),
        (2, "Meet in the park"),
        (4, "They get together on Friday"),
        (4, "Bo hates Fridays"),
    ];
    let (mut notes, request) = before_the_last_pass(&call, &lines);
    // Every turn was read already, so the lines are all that the model gets.
    assert!(request.text.starts_with("N1: Meet on Thursday\nN2: ") && !request.text.contains("Let's meet"));
    let answer = entries(&[(&["N4", "N1"], "yes"), (&["N2", "N9"], "no"), (&["N1", "N3"], "yes")]);
    let (mut todos, same_request) = lines_before_the_last_pass(&call, &lines, Kind::ToDo);
    notes.take(&request, &answer).unwrap();
    todos.take(&same_request, &answer).unwrap();
    // The later one counts, a line belongs to the first entry that names it, and what the model forgot stays.
    assert_eq!(texts(&todos), ["They get together on Friday", "Meet in the park", "Bo hates Fridays"]);
    // A decision is only joined with others, because a small model can't tell which ones matter.
    let expected = ["They get together on Friday", "Ann works on Thursday", "Meet in the park", "Bo hates Fridays"];
    assert_eq!(texts(&notes), expected);
    let turns_of: Vec<_> = todos.lines().iter().map(|line| line.turns.clone()).collect();
    assert_eq!(turns_of, [vec![id(0), id(3)], vec![id(1)], vec![id(3)]]);
    // The window leads to the last turn and shows its time.
    assert!(todos.lines().iter().all(|line| line.turns.last() == Some(&id((line.at / MINUTE) as u32))));
    assert!(notes.after(&call).is_none(), "one request was enough");
}

/// A model answers while the owner's change is on its way.
#[test]
fn a_change_to_a_line_that_just_went_away_is_a_line_of_the_owner() {
    let mut notes = Notes::default();
    let id = notes.add(Kind::ToDo, "Bring cake");
    let line = notes.lines()[0].clone();
    notes.remove(id);
    for text in ["Bring cake at noon", "Bring two cakes"] {
        notes.edit(Line { text: text.into(), is_from_owner: false, ..line.clone() });
        let [line] = notes.lines() else { panic!("{:?}", notes.lines()) };
        assert_eq!((line.id, line.text.as_str(), line.is_from_owner), (id, text, true));
    }
    // Nobody else gets its number.
    assert_ne!(notes.add(Kind::ToDo, "Buy a ball"), id);
    notes.remove(id);
    assert_eq!(texts(&notes), ["Buy a ball"]);
}

#[test]
fn a_model_never_changes_or_removes_what_the_owner_wrote() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let call = call(&turns, &lists);
    let lines =
        [(4, "Meet on Friday"), (3, "Meet at noon"), (2, "Go to the park"), (1, "Take the bus"), (1, "Be there early")];
    let (mut notes, request) = lines_before_the_last_pass(&call, &lines, Kind::ToDo);
    let mut line = notes.lines()[0].clone();
    line.text = "Meet on Friday at noon".into();
    notes.edit(line);
    let all = entries(&[(&["N1", "N2"], "yes"), (&["N3"], "yes"), (&["N4"], "no")]);
    assert_eq!(notes.take(&request, &all), Err(Error::Late), "it was about the old line");
    let mut gone = notes.clone();

    let request = notes.after(&call).unwrap();
    assert!(request.text.starts_with("N1: Meet on Friday at noon\n"));
    // What says the same as the owner isn't needed beside it.
    notes.take(&request, &all).unwrap();
    assert_eq!(texts(&notes), ["Meet on Friday at noon", "Go to the park", "Be there early"]);
    gone.take(&request, &entries(&[(&["N1"], "no")])).unwrap();
    assert_eq!(gone.lines()[0], notes.lines()[0]);
}

/// While people talk, a model without a schema can name any line.
#[test]
fn a_new_line_stands_beside_the_one_of_the_owner() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let mut notes = Notes::default();
    notes.add(Kind::Decision, "Meet on Thursday");
    let request = notes.during(&call(&turns, &lists), 4 * MINUTE).unwrap();
    notes.take(&request, &decision(&request, "Friday is even", "N1", "Meet on Friday")).unwrap();
    assert_eq!(texts(&notes), ["Meet on Thursday", "Meet on Friday"]);
}

#[test]
fn a_broken_answer_of_the_last_pass_loses_nothing() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let call = call(&turns, &lists);
    let (mut notes, request) = before_the_last_pass(&call, &[(1, "Meet on Thursday"); 5]);
    let before = notes.lines().to_vec();
    assert_eq!(notes.take(&request, r#"{"entries": [{"notes": ["N1"#), Err(Error::Broken));
    assert_eq!(notes.lines(), before);
    assert!(notes.after(&call).is_none(), "the same question would get the same answer");
}

#[test]
fn a_line_needs_a_turn_and_only_keeps_a_name_and_a_day_that_were_said() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns, &lists), 4 * MINUTE).unwrap();
    let todo = |from: Value, text, who, when| json!({ "from": from, "replaces": "new", "text in English": text, "who": who, "when": when });
    let todos = json!([
        todo(json!([]), "Buy bread", "Ann", "Friday"),
        todo(json!([99]), "Buy milk", "Ann", "Friday"),
        todo(json!([4]), "Tell the others", "Bo", "Friday"),
        todo(json!([4]), "Book a table on Friday", "Bo", "Friday"),
        todo(json!([2]), "Pack a bag", "Carla", "Friday"),
    ]);
    notes.take(&request, &answer(todos, json!([]), json!([]))).unwrap();
    assert_eq!(texts(&notes), ["Tell the others (Bo, Friday)", "Book a table on Friday (Bo)", "Pack a bag"]);
}

#[test]
fn a_broken_answer_loses_nothing_and_the_next_request_is_shorter() {
    let long = "word ".repeat(100);
    let lines: Vec<_> = (0..8).map(|number| format!("Ann: This is part {number}. {long}")).collect();
    let (turns, lists) = (turns(&lines.iter().map(String::as_str).collect::<Vec<_>>()), WordLists::default());
    let call = call(&turns, &lists);
    let mut notes = Notes::default();
    let request = notes.during(&call, 8 * MINUTE).unwrap();
    let cut_off = &decision(&request, "part 0", "new", "Take the train")[..60];
    assert_eq!(notes.take(&request, cut_off), Err(Error::Broken));
    assert_eq!(notes.lines(), []);

    let shorter = notes.during(&call, 9 * MINUTE).unwrap();
    assert!(shorter.text.contains("part 0") && shorter.text.len() < request.text.len());
    notes.take(&shorter, NOTHING).unwrap();
    // It goes on where the short one ended.
    let next = notes.during(&call, 10 * MINUTE).unwrap();
    assert!(next.text.contains("part 7"));
}

#[test]
fn an_answer_that_comes_after_another_one_changes_nothing() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let mut notes = Notes::default();
    let slow = notes.during(&call(&turns[..2], &lists), 2 * MINUTE).unwrap();
    // The app gave up on the first one and asked again.
    let fast = notes.during(&call(&turns, &lists), 4 * MINUTE).unwrap();
    notes.take(&fast, &decision(&fast, "Friday is even", "new", "Meet on Friday")).unwrap();
    assert_eq!(notes.take(&slow, &decision(&slow, "Yes, the park", "new", "Meet on Thursday")), Err(Error::Late));
    assert_eq!(texts(&notes), ["Meet on Friday"]);
}

#[test]
fn asks_at_most_once_a_minute_and_not_about_nothing() {
    let turns = turns(&["Ann: Hello!", "Bo: Hi.", "Ann: So, we have to talk about the holiday in the mountains."]);
    let lists = WordLists::default();
    let mut notes = Notes::default();
    assert!(notes.during(&call(&turns, &lists), MINUTE - 1).is_none());
    assert!(notes.during(&call(&turns[..2], &lists), 2 * MINUTE).is_none());
    let request = notes.during(&call(&turns, &lists), 3 * MINUTE).unwrap();
    assert!(notes.during(&call(&turns, &lists), 4 * MINUTE - 1).is_none());
    assert!(notes.during(&call(&turns, &lists), 4 * MINUTE).is_some());
    notes.take(&request, NOTHING).unwrap();
    assert!(notes.during(&call(&turns, &lists), 9 * MINUTE).is_none());
}

#[test]
fn a_call_without_anything_to_note_has_a_title_and_no_lines() {
    let (turns, lists) = (turns(&["Ann: What a lovely day.", "Bo: It really is."]), WordLists::default());
    let call = call(&turns, &lists);
    let mut notes = Notes::default();
    let request = notes.after(&call).unwrap();
    notes.take(&request, &NOTHING.replace("They talk.", "They like the weather.")).unwrap();
    let request = notes.after(&call).unwrap();
    assert!(request.text.contains("They like the weather."));
    notes.take(&request, r#"{"title": "The weather", "summary": "It is a lovely day."}"#).unwrap();
    assert!(notes.after(&call).is_none());
    assert_eq!((notes.title.as_str(), notes.summary.as_str()), ("The weather", "It is a lovely day."));
    assert_eq!(notes.lines(), []);

    let mut silent = Notes::default();
    assert!(silent.after(&Call { turns: &[], ..call }).is_none());
}

/// Two hours from two Sources, with one turn that is longer than a whole request.
#[test]
fn the_last_pass_reads_two_hours_in_parts_that_fit() {
    let texts: Vec<_> = (0..1200)
        .map(|number| match number {
            600 => (0..3000).map(|word| format!("long{word}. ")).collect(),
            _ => format!("This is what was said as number{number}, and then some more words to fill the time."),
        })
        .collect();
    let said = |(number, text): (usize, &'_ String)| {
        let turn = TurnId { source: SourceId(number as u32 % 2), number: number as u32 / 2 };
        (turn, number as u64 * 6 * u64::from(SAMPLE_RATE), text.clone())
    };
    let kept: Vec<_> = texts.iter().enumerate().map(said).collect();
    let turns: Vec<_> =
        kept.iter().map(|(turn, start, text)| Said { turn: *turn, start: *start, speaker: "Ann", text }).collect();
    let lists = WordLists::default();
    let call = call(&turns, &lists);

    let (mut notes, mut seen) = (Notes::default(), String::new());
    let (mut found, mut judged) = (0, 0);
    while let Some(request) = notes.after(&call) {
        let size = request.system.len() + request.text.len();
        assert!(size / 3 + request.max_tokens as usize <= ROOM, "{size} bytes");
        let fields = &request.schema.as_ref().unwrap()["properties"];
        if fields["todos"].is_object() {
            let new = request.text.split_once("New:\n").unwrap().1;
            seen += new;
            // Many lines, and a long outcome.
            let from = new.split_once('.').unwrap().0.parse::<u64>().unwrap();
            let line = |number| json!({ "from": [from], "replaces": "new", "text in English": format!("Line {number}. {}", "x".repeat(80)) });
            let lines: Value = (0..8).map(line).collect();
            let mut all: Value = serde_json::from_str(&answer(json!([]), json!([]), lines)).unwrap();
            all["outcome in English"] = "They talk on. ".repeat(20).into();
            found += 8;
            notes.take(&request, &all.to_string()).unwrap();
        } else if fields["title"].is_object() {
            notes.take(&request, r#"{"title": "Numbers", "summary": "Many."}"#).unwrap();
        } else {
            judged += request.text.lines().count();
            notes.take(&request, r#"{"entries": []}"#).unwrap();
        }
    }
    assert_eq!((judged, notes.lines().len()), (found, found));
    let mut counts = HashMap::new();
    for word in seen.split(|char: char| !char.is_alphanumeric()) {
        *counts.entry(word).or_insert(0) += 1;
    }
    assert!((0..1200).filter(|number| *number != 600).all(|number| counts[format!("number{number}").as_str()] == 1));
    assert!((0..3000).all(|word| counts[format!("long{word}").as_str()] == 1));
    assert_eq!(notes.title, "Numbers");
}

/// The speech helper broke, and only gave the last words after a restart of the app.
#[test]
fn words_that_come_after_the_last_pass_get_into_the_notes() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let mut notes = Notes::default();
    let early = call(&turns[..2], &lists);
    let request = notes.after(&early).unwrap();
    let lines = json!(vec![json!({ "from": [2], "replaces": "new", "text in English": "Meet on Thursday" }); 5]);
    let mut found: Value = serde_json::from_str(&answer(json!([]), json!([]), lines)).unwrap();
    found["outcome in English"] = "They meet on Thursday.".into();
    notes.take(&request, &found.to_string()).unwrap();
    let request = notes.after(&early).unwrap();
    notes.take(&request, &entries(&[(&["N1", "N2"], "yes")])).unwrap();
    let request = notes.after(&early).unwrap();
    notes.take(&request, r#"{"title": "Thursday", "summary": "They meet on Thursday."}"#).unwrap();
    assert!(notes.after(&early).is_none());

    let mut notes: Notes = serde_json::from_str(&serde_json::to_string(&notes).unwrap()).unwrap();
    let whole = call(&turns, &lists);
    let request = notes.after(&whole).unwrap();
    assert!(request.text.split_once("New:\n").unwrap().1.starts_with("3. Ann: Wait"));
    let found = decision(&request, "Friday is even", "new", "Meet on Friday");
    notes.take(&request, &found.replacen('{', r#"{"outcome in English": "It becomes Friday.","#, 1)).unwrap();
    let request = notes.after(&whole).unwrap();
    notes.take(&request, &entries(&[(&["N1", "N3", "N4", "N5", "N6"], "yes")])).unwrap();
    let request = notes.after(&whole).unwrap();
    assert!(
        request.text.contains("Summary so far: They meet on Thursday.") && request.text.contains("It becomes Friday.")
    );
    notes.take(&request, r#"{"title": "Friday", "summary": "They meet on Friday."}"#).unwrap();
    assert!(notes.after(&whole).is_none());
    assert_eq!((texts(&notes), notes.title.as_str()), (vec!["Meet on Friday".into()], "Friday"));
}

#[test]
fn writes_in_the_language_that_was_spoken_most_and_spells_terms_like_the_dictionary() {
    let turns = turns(&[
        "Ann: Oké, zullen we even kijken waar we staan met het nieuwe ontwerp van de website?",
        "Bo: Ja, ik heb gisteren alles nagekeken, en volgens mij kunnen we het morgen laten zien.",
        "Ann: Great, let's do that.",
    ]);
    let lists = WordLists { dictionary: vec!["DuckDB".into()], ..WordLists::default() };
    let spoken = Call { language: None, ..call(&turns, &lists) };
    let mut notes = Notes::default();
    let request = notes.during(&spoken, 3 * MINUTE).unwrap();
    assert!(request.system.contains("in Dutch"));
    let found = json!([{ "from": [1], "replaces": "new", "text in Dutch": "We gebruiken duckdb." }]);
    notes.take(&request, &answer(json!([]), json!([]), found)).unwrap();
    assert_eq!(texts(&notes), ["We gebruiken DuckDB."]);

    let chosen = Notes::default().during(&call(&turns, &lists), 3 * MINUTE).unwrap();
    assert!(chosen.system.contains("in English") && !chosen.system.contains("Dutch"));
}

/// The app has Notes in its store from before.
#[test]
fn opens_notes_from_an_earlier_version() {
    let line = r#"{"id":0,"kind":"todo","text":"Call Sam","who":"","when":"","turns":[],"at":0,"is_from_owner":true}"#;
    let old = format!(
        r#"{{"title":"","summary":"","lines":[{line}],"past":[{{"line":{line},"until":null}}],"line_count":1,
            "reader":{{"position":{{}},"round":3,"limit":null}},"asked_at":0,"step":"Tidy"}}"#
    );
    let notes: Notes = serde_json::from_str(&old).unwrap();
    assert_eq!(texts(&notes), ["Call Sam"]);
}

#[test]
fn goes_on_from_what_was_stored() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns, &lists), 4 * MINUTE).unwrap();
    notes.take(&request, &decision(&request, "Friday is even", "new", "Meet on Friday")).unwrap();
    let mut notes: Notes = serde_json::from_str(&serde_json::to_string(&notes).unwrap()).unwrap();
    assert_eq!(texts(&notes), ["Meet on Friday"]);
    assert!(notes.during(&call(&turns, &lists), 9 * MINUTE).is_none());
}

/// A question with an answer that nobody has to do anything with, and a to-do that nobody has to do any more.
#[test]
fn what_is_settled_leaves_the_notes() {
    let turns = turns(&[
        "Ann: How many people fit in the hall? And I'll print the flyers.",
        "Bo: Let me look that up. It says that two hundred people fit in there.",
        "Ann: Great. Then forget the flyers, everybody knows already.",
    ]);
    let lists = WordLists::default();
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..1], &lists), MINUTE).unwrap();
    let line = |text| json!([{ "from": [1], "replaces": "new", "text in English": text }]);
    let found = answer(line("Print the flyers"), line("How many people fit in the hall?"), json!([]));
    notes.take(&request, &found).unwrap();
    notes.add(Kind::Question, "Is there a piano?");
    let before = texts(&notes);

    let request = notes.during(&call(&turns, &lists), 3 * MINUTE).unwrap();
    let settled = |settled: Value| json!({ "todos": [], "decisions": [], "open": [], "settled": settled }).to_string();
    let (hall, flyers) = (number_of(&request, "two hundred"), number_of(&request, "forget the flyers"));
    // Without a new turn that says so, and for a line of the owner, it changes nothing.
    let mut refused = notes.clone();
    let earlier = number_of(&request, "How many people fit");
    let wrong = json!([
        { "from": [], "note": "N1" }, { "from": [earlier], "note": "N2" }, { "from": [hall], "note": "N3" },
    ]);
    refused.take(&request, &settled(wrong)).unwrap();
    assert_eq!(texts(&refused), before);

    let right = json!([{ "from": [flyers], "note": "N1" }, { "from": [hall], "note": "N2" }]);
    notes.take(&request, &settled(right)).unwrap();
    assert_eq!(texts(&notes), ["Is there a piano?"]);
}

#[test]
fn an_answer_worth_keeping_takes_the_place_of_its_question() {
    let turns = turns(&["Ann: Where do we meet on Friday?", "Bo: In the park, that is the nicest place."]);
    let lists = WordLists::default();
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..1], &lists), MINUTE).unwrap();
    let open = json!([{ "from": [1], "replaces": "new", "text in English": "Where to meet?" }]);
    notes.take(&request, &answer(json!([]), open, json!([]))).unwrap();
    let request = notes.during(&call(&turns, &lists), 2 * MINUTE).unwrap();
    let from = number_of(&request, "In the park");
    let both = json!({
        "todos": [],
        "decisions": [{ "from": [from], "replaces": "N1", "text in English": "Meet in the park" }],
        "open": [],
        "settled": [{ "from": [from], "note": "N1" }],
    });
    notes.take(&request, &both.to_string()).unwrap();
    assert_eq!((texts(&notes), notes.lines()[0].kind), (vec!["Meet in the park".into()], Kind::Decision));
    assert_eq!(notes.lines()[0].turns, [id(0), id(1)]);
}

/// Two settled at once, of which one gets something in its place.
#[test]
fn settling_one_line_leaves_the_others_alone() {
    let turns = turns(&[
        "Ann: I'll print the flyers, book the hall and send the budget.",
        "Bo: No flyers, please. And the budget has to be there on Friday.",
    ]);
    let lists = WordLists::default();
    let todo = |from: u64, replaces: &str, text: &str| json!({ "from": [from], "replaces": replaces, "text in English": text });
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..1], &lists), MINUTE).unwrap();
    let first = json!([todo(1, "new", "Print the flyers"), todo(1, "new", "Send the budget")]);
    notes.take(&request, &answer(first, json!([]), json!([]))).unwrap();
    let request = notes.during(&call(&turns, &lists), 2 * MINUTE).unwrap();
    let from = number_of(&request, "No flyers");
    let both = json!({
        "todos": [todo(from, "N2", "Send the budget on Friday")],
        "decisions": [],
        "open": [],
        "settled": [{ "from": [from], "note": "N1" }, { "from": [from], "note": "N2" }],
    });
    notes.take(&request, &both.to_string()).unwrap();
    assert_eq!(texts(&notes), ["Send the budget on Friday"]);
    assert_eq!(notes.lines()[0].turns, [id(0), id(1)]);
}

/// An answer that names a line is about that line alone, whatever the others say.
#[test]
fn a_named_line_changes_by_itself() {
    let turns = turns(&[
        "Ann: We rehearse on Monday and on Tuesday. And Bo and Ann both send the budget.",
        "Bo: Monday becomes Tuesday.",
        "Ann: And the old Tuesday becomes Wednesday. Bo sends his budget on Friday.",
    ]);
    let lists = WordLists::default();
    let line = |from: u64, replaces, text, who, when| json!({ "from": [from], "replaces": replaces, "text in English": text, "who": who, "when": when });
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..1], &lists), MINUTE).unwrap();
    let first = json!([
        line(1, "new", "Rehearse", "", "Monday"),
        line(1, "new", "Rehearse", "", "Tuesday"),
        line(1, "new", "Send the budget", "Bo", ""),
        line(1, "new", "Send the budget", "Ann", ""),
    ]);
    notes.take(&request, &answer(first, json!([]), json!([]))).unwrap();
    assert_eq!(notes.lines().len(), 4);

    let request = notes.during(&call(&turns, &lists), 3 * MINUTE).unwrap();
    let [first, last] = ["Monday becomes", "the old Tuesday"].map(|words| number_of(&request, words));
    let changes = [
        line(first, "N1", "Rehearse", "", "Tuesday"),
        line(last, "N2", "Rehearse", "", "Wednesday"),
        line(last, "N3", "Send the budget", "", "Friday"),
    ];
    let expected =
        ["Rehearse (Tuesday)", "Rehearse (Wednesday)", "Send the budget (Bo, Friday)", "Send the budget (Ann)"];
    for order in [[0, 1, 2], [1, 0, 2], [2, 1, 0]] {
        let mut notes = notes.clone();
        let changes = order.map(|index: usize| changes[index].clone());
        notes.take(&request, &answer(json!(changes), json!([]), json!([]))).unwrap();
        assert_eq!(texts(&notes), expected);
    }
}

#[test]
fn two_results_of_one_question_are_two_lines() {
    let turns = turns(&["Ann: Who tells Legal?", "Bo: They hear it on Monday, and I'll mail them."]);
    let lists = WordLists::default();
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..1], &lists), MINUTE);
    assert!(request.is_none(), "too short to ask about");
    let request = notes.during(&call(&turns, &lists), MINUTE).unwrap();
    let line = |replaces: &str, text: &str| json!([{ "from": [2], "replaces": replaces, "text in English": text }]);
    notes.take(&request, &answer(json!([]), line("new", "Who tells Legal?"), json!([]))).unwrap();
    let both = answer(line("N1", "Mail Legal"), json!([]), line("N1", "Legal hears it on Monday"));
    let more = [Said { turn: id(2), start: 9 * MINUTE, speaker: "Bo", text: "So Monday it is, and a mail." }];
    let turns = [&turns[..], &more].concat();
    let request = notes.during(&call(&turns, &lists), 10 * MINUTE).unwrap();
    notes.take(&request, &both.replace("[2]", "[3]")).unwrap();
    assert_eq!(texts(&notes), ["Mail Legal", "Legal hears it on Monday"]);
}

/// N1 was found first, but it says what holds now.
#[test]
fn joined_lines_say_what_was_said_last() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..2], &lists), 2 * MINUTE).unwrap();
    let line = |from: u64, replaces, text| json!({ "from": [from], "replaces": replaces, "text in English": text });
    let first = json!([
        line(1, "new", "Meet on Thursday"),
        line(2, "new", "The day is Thursday"),
        line(2, "new", "Meet in the park"),
        line(2, "new", "The park is the place"),
        line(1, "new", "Bo likes the plan"),
    ]);
    notes.take(&request, &answer(json!([]), json!([]), first)).unwrap();
    let request = notes.during(&call(&turns, &lists), 4 * MINUTE).unwrap();
    notes.take(&request, &decision(&request, "Friday is even", "N1", "Meet on Friday")).unwrap();

    let request = notes.after(&call(&turns, &lists)).unwrap();
    notes.take(&request, &entries(&[(&["N1", "N2"], "yes"), (&["N3", "N4"], "yes")])).unwrap();
    // Two from the same turn: the one that was found last counts.
    assert_eq!(texts(&notes), ["Meet on Friday", "The park is the place", "Bo likes the plan"]);
    let line = &notes.lines()[0];
    assert_eq!((line.id.to_string().as_str(), line.at), ("N1", 3 * MINUTE));
    assert_eq!((line.turns.len(), line.turns.last()), (3, Some(&id(3))));
}

/// The line that was said last names nobody, and it was found first. Lee was named after Kim.
#[test]
fn joined_lines_keep_the_name_that_was_said_last() {
    let turns = turns(&[
        "Ann: Kim, can you print the flyers for us?",
        "Bo: Lee has the big printer, so Lee prints the flyers.",
        "Ann: Fine. The flyers have to be printed on Friday.",
        "Bo: And the hall, the food, the music and the lights are still open.",
    ]);
    let lists = WordLists::default();
    let call = call(&turns, &lists);
    let mut notes = Notes::default();
    let request = notes.during(&call, 9 * MINUTE).unwrap();
    let line = |from: u64, text, who| json!({ "from": [from], "replaces": "new", "text in English": text, "who": who, "when": "" });
    let todos = json!([
        line(4, "Book the hall", ""),
        line(3, "Print the flyers on Friday", ""),
        line(1, "Print some flyers", "Kim"),
        line(2, "Print the flyers", "Lee"),
        line(4, "Order the food", ""),
    ]);
    notes.take(&request, &answer(todos, json!([]), json!([]))).unwrap();
    let request = notes.after(&call).unwrap();
    notes.take(&request, &entries(&[(&["N4", "N3", "N2"], "yes")])).unwrap();
    assert_eq!(texts(&notes), ["Book the hall", "Print the flyers on Friday (Lee)", "Order the food"]);
    let line = &notes.lines()[1];
    assert_eq!((line.id.to_string().as_str(), &line.turns[..]), ("N2", &[id(0), id(1), id(2)][..]));
}

/// A long turn on one side ends after a short, later one on the other side.
#[test]
fn what_was_said_earlier_never_undoes_a_newer_line() {
    let lists = WordLists::default();
    let long = Said {
        turn: TurnId { source: SourceId(1), number: 0 },
        start: 0,
        speaker: "Ann",
        text: "Forget the flyers, nobody reads them. And so on, and so on.",
    };
    let short = Said { turn: id(0), start: MINUTE, speaker: "Bo", text: "No, I'll print the flyers after all." };
    let mut notes = Notes::default();
    let request = notes.during(&call(&[short], &lists), 2 * MINUTE).unwrap();
    let line = |text| json!([{ "from": [1], "replaces": "new", "text in English": text }]);
    notes.take(&request, &answer(line("Print the flyers"), json!([]), json!([]))).unwrap();

    let turns = [long, short];
    let request = notes.during(&call(&turns, &lists), 4 * MINUTE).unwrap();
    let from = number_of(&request, "Forget the flyers");
    let settled =
        json!({ "todos": [], "decisions": [], "open": [], "settled": [{ "from": [from], "note": "N1" }] }).to_string();
    for answer in [settled, decision(&request, "Forget the flyers", "N1", "No flyers")] {
        let mut notes = notes.clone();
        notes.take(&request, &answer).unwrap();
        assert_eq!(texts(&notes), ["Print the flyers"]);
        assert_eq!((notes.lines()[0].kind, notes.lines()[0].at), (Kind::ToDo, MINUTE));
    }
}

/// The app gives an empty answer when the request or the answer was too long.
#[test]
fn a_broken_summary_is_asked_again_with_half_of_what_happened() {
    let said: Vec<_> = (0..8).map(|number| format!("Ann: This is what we do in week {number}.")).collect();
    let (turns, lists) = (turns(&said.iter().map(String::as_str).collect::<Vec<_>>()), WordLists::default());
    let mut notes = Notes::default();
    for count in 1..=turns.len() {
        let request = notes.during(&call(&turns[..count], &lists), count as u64 * MINUTE).unwrap();
        notes.take(&request, &NOTHING.replace("They talk.", &format!("Outcome {count}."))).unwrap();
    }
    let call = call(&turns, &lists);
    let outcomes = |request: &Request| -> Vec<usize> {
        (1..=8).filter(|number| request.text.contains(&format!("Outcome {number}."))).collect()
    };
    // Which outcomes break the answer, what is asked, and what gets into the summary.
    for (broken, asked, summed_up) in [
        (vec![3], vec![1..=8, 1..=4, 1..=2, 3..=8, 3..=5, 3..=3, 4..=8], vec![1, 2, 4, 5, 6, 7, 8]),
        (vec![1, 2, 3, 4, 5, 6, 7, 8], vec![], vec![]),
    ] {
        for broken_answer in ["", r#"{"title": "Weeks", "summ"#] {
            let (mut notes, mut requests, mut good) = (notes.clone(), Vec::new(), Vec::new());
            while let Some(request) = notes.after(&call) {
                let shown = outcomes(&request);
                requests.push(shown.clone());
                assert!(requests.len() < 40, "it never ends: {requests:?}");
                if shown.iter().any(|number| broken.contains(number)) {
                    assert_eq!(notes.take(&request, broken_answer), Err(Error::Broken));
                } else {
                    notes.take(&request, r#"{"title": "Weeks", "summary": "Eight weeks."}"#).unwrap();
                    good.extend(shown);
                }
            }
            assert_eq!(good, summed_up, "{requests:?}");
            assert_eq!(notes.title.is_empty(), summed_up.is_empty());
            if !asked.is_empty() {
                assert_eq!(requests, asked.iter().cloned().map(Vec::from_iter).collect::<Vec<_>>());
            }
        }
    }
}

/// A model that answers anything.
struct Nonsense {
    random: Random,
    /// Every line that it named.
    named: HashSet<String>,
    /// How many lines of the transcript it sees.
    seen: usize,
}

impl Nonsense {
    fn text(&mut self) -> String {
        let count = 1 + self.random.below(3);
        let words = ["send", "budget", "book", "hall", "Friday", "Ann", "not"];
        (0..count).map(|_| self.random.one_of(&words)).collect::<Vec<_>>().join(" ")
    }

    fn note(&mut self) -> String {
        let note = format!("N{}", self.random.below(12));
        self.named.insert(note.clone());
        note
    }

    fn from(&mut self) -> Vec<usize> {
        // Mostly the newest ones, sometimes none, and sometimes one that isn't there.
        (0..self.random.below(4)).map(|_| (self.seen + 1).saturating_sub(self.random.below(4))).collect()
    }

    fn lines(&mut self) -> Value {
        let count = self.random.below(4);
        let line = |_| {
            let replaces = if self.random.below(2) == 0 { "new".into() } else { self.note() };
            let (who, when) = (self.random.one_of(&["", "Ann", "Bo"]), self.random.one_of(&["", "Friday"]));
            json!({
                "from": self.from(), "replaces": replaces, "text in English": self.text(), "who": who, "when": when,
            })
        };
        (0..count).map(line).collect()
    }

    fn answer(&mut self, request: &Request) -> String {
        self.named.clear();
        self.seen = request.text.lines().filter(|line| line.starts_with(|char: char| char.is_ascii_digit())).count();
        let fields = &request.schema.as_ref().unwrap()["properties"];
        let settled_count = self.random.below(3);
        let answer = if fields["todos"].is_object() {
            let settled = |_| json!({ "from": self.from(), "note": self.note() });
            let settled: Value = (0..settled_count).map(settled).collect();
            json!({
                "outcome in English": "They talk.",
                "todos": self.lines(), "decisions": self.lines(), "open": self.lines(), "settled": settled,
            })
        } else if fields["title"].is_object() {
            json!({ "title": "Plan", "summary": "A plan" })
        } else {
            let count = self.random.below(5);
            let entry = |_| {
                let notes: Vec<_> = (0..self.random.below(4)).map(|_| self.note()).collect();
                json!({ "about": "it", "notes": notes, "keep": self.random.one_of(&["yes", "yes", "no", "what?"]) })
            };
            json!({ "entries": (0..count).map(entry).collect::<Vec<_>>() })
        };
        if self.random.below(8) == 0 { "{".into() } else { answer.to_string() }
    }
}

/// Whatever a model answers, a line that it doesn't name stays exactly as it was, and so does every line of the owner. What
/// is there stands on something that was said.
#[test]
fn random_answers_only_touch_the_lines_that_they_name() {
    let said: Vec<_> = (0..12).map(|number| format!("Ann: On Friday Bo does thing {number} with the hall.")).collect();
    let (turns, lists) = (turns(&said.iter().map(String::as_str).collect::<Vec<_>>()), WordLists::default());
    let (mut gone, mut changed) = (0, 0);
    for seed in 0..400 {
        let mut model = Nonsense { random: Random(seed), named: HashSet::new(), seen: 0 };
        let mut notes = Notes::default();
        for step in 1..60 {
            let now = call(&turns[..turns.len().min(step)], &lists);
            let is_over = step > turns.len();
            let request = if is_over { notes.after(&now) } else { notes.during(&now, step as u64 * MINUTE) };
            let Some(request) = request else { break };
            // The owner does something while the model thinks.
            if let Some(line) = notes.lines().get(model.random.below(40)).cloned() {
                match model.random.below(3) {
                    0 => notes.remove(line.id),
                    1 => notes.edit(Line { text: format!("Mine {step}"), ..line }),
                    _ => drop(notes.add(Kind::ToDo, &format!("Also mine {step}"))),
                }
            }
            let (before, answer) = (notes.clone(), model.answer(&request));
            // Broken and late ones too.
            let is_taken = notes.take(&request, &answer).is_ok();

            for line in before.lines() {
                let after = notes.lines().iter().find(|after| after.id == line.id);
                let can_change = is_taken && !line.is_from_owner && model.named.contains(&line.id.to_string());
                assert!(
                    after == Some(line) || can_change,
                    "seed {seed}, step {step}: {line:?} is {after:?} by {answer}"
                );
                (gone, changed) = (gone + usize::from(after.is_none()), changed + usize::from(after != Some(line)));
            }
            let is_main = |line: &Line| line.turns.last() == Some(&id((line.at / MINUTE) as u32));
            let is_said = |line: &Line| line.is_from_owner || is_main(line) && !line.text.is_empty();
            assert!(notes.lines().iter().all(is_said), "seed {seed}, step {step}");
        }
        assert!(notes.after(&call(&turns, &lists)).is_none(), "seed {seed} never ends");
    }
    assert!(gone > 500 && changed > 1_000, "{gone} and {changed}, so this proves little");
}
