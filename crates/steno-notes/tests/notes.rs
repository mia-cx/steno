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

const NOTHING: &str = r#"{"todos": [], "open": [], "decisions": []}"#;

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
fn a_line_follows_people_who_change_their_minds_and_the_last_pass_does_not_bring_the_old_one_back() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..2], &lists), 2 * MINUTE).unwrap();
    notes.take(&request, &decision(&request, "Yes, the park", "new", "Meet in the park on Thursday")).unwrap();
    let request = notes.during(&call(&turns, &lists), 4 * MINUTE).unwrap();
    assert!(request.text.contains("N1 decision: Meet in the park on Thursday"));
    notes.take(&request, &decision(&request, "Friday is even", "N1", "Meet in the park on Friday")).unwrap();
    assert_eq!(texts(&notes), ["Meet in the park on Friday"]);
    assert_eq!(notes.lines()[0].turns, [id(1), id(3)]);

    let request = notes.after(&call(&turns, &lists)).unwrap();
    notes.take(&request, &decision(&request, "Yes, the park", "new", "They will meet on Thursday")).unwrap();
    assert_eq!(texts(&notes), ["Meet in the park on Friday"]);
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

/// A small model forgets to say that a line replaces another, and the shorter of two may be the newer.
#[test]
fn the_newest_of_two_lines_with_the_same_words_stays() {
    let turns = turns(&[
        "Ann: Then we don't book the photographer, that is too much money.",
        "Bo: No, wait. Let's book the photographer after all.",
    ]);
    let lists = WordLists::default();
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..1], &lists), MINUTE).unwrap();
    notes.take(&request, &decision(&request, "Ann", "new", "Don't book the photographer.")).unwrap();
    let request = notes.during(&call(&turns, &lists), 2 * MINUTE).unwrap();
    notes.take(&request, &decision(&request, "Bo", "new", "Book the photographer.")).unwrap();
    assert_eq!(texts(&notes), ["Book the photographer."]);
}

#[test]
fn doubles_become_one_line_with_all_turns() {
    let (turns, lists) = (turns(&TRIP), WordLists::default());
    let call = call(&turns, &lists);
    let mut notes = Notes::default();
    let request = notes.after(&call).unwrap();
    let line =
        |words, text| json!({ "from": [number_of(&request, words)], "replaces": "new", "text in English": text });
    let found = json!([
        line("Can we do Friday", "Meet on Friday"),
        line("Friday is even", "They will meet on Friday."),
        line("Bo: Yes", "The park is where they get together"),
        line("Friday is even", "They get together in the big park"),
        line("Can we do", "Ann works on Thursday"),
    ]);
    notes.take(&request, &answer(json!([]), json!([]), found)).unwrap();
    assert_eq!(notes.lines().len(), 4);
    assert_eq!(notes.lines()[0].turns, [id(2), id(3)]);

    // Only a model sees that the next two are the same. It also pairs lines that have nothing in common.
    let request = notes.after(&call).unwrap();
    notes.take(&request, r#"{"pairs": [["N2", "N3"], ["N1", "N4"]]}"#).unwrap();
    let expected = ["They will meet on Friday.", "They get together in the big park", "Ann works on Thursday"];
    assert_eq!(texts(&notes), expected);
    assert_eq!(notes.lines()[1].turns, [id(1), id(3)]);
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
    let mut notes = Notes::default();
    let request = notes.during(&call, 4 * MINUTE).unwrap();
    notes.take(&request, &decision(&request, "Friday is even", "new", "Meet on Friday")).unwrap();
    let mut line = notes.lines()[0].clone();
    line.text = "Meet on Friday at noon".into();
    notes.edit(line);
    notes.add(Kind::ToDo, "Bring cake");
    let gone = notes.add(Kind::ToDo, "Buy a ball");
    notes.remove(gone);
    let owners = notes.lines().to_vec();

    let request = notes.after(&call).unwrap();
    assert!(request.text.contains("Meet on Friday at noon") && request.text.contains("Bring cake"));
    // It takes the owner's line over, finds the version from before, and brings back what the owner removed.
    let line = |words, replaces: &str, text| json!([{ "from": [number_of(&request, words)], "replaces": replaces, "text in English": text }]);
    let mut found = line("Can we do Friday", "N1", "Ann can meet at noon");
    found.as_array_mut().unwrap().extend(line("Friday is even", "new", "Meet on Friday").as_array().unwrap().clone());
    notes.take(&request, &answer(line("Bo: Yes", "new", "Buy a ball"), json!([]), found)).unwrap();
    assert_eq!(notes.lines()[..2], owners);
    assert_eq!(texts(&notes)[2..], ["Ann can meet at noon"]);

    let request = notes.after(&call).unwrap();
    notes.take(&request, r#"{"pairs": [["N1", "N2"], ["N1", "N4"]]}"#).unwrap();
    assert_eq!(notes.lines(), owners);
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
    notes.take(&request, NOTHING).unwrap();
    let request = notes.after(&call).unwrap();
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
    while let Some(request) = notes.after(&call) {
        let size = request.system.len() + request.text.len();
        assert!(size / 3 + request.max_tokens as usize <= ROOM, "{size} bytes");
        if request.schema.as_ref().unwrap()["properties"]["title"].is_null() {
            seen += request.text.split_once("New:\n").unwrap().1;
            notes.take(&request, NOTHING).unwrap();
        } else {
            notes.take(&request, r#"{"title": "Numbers", "summary": "Many."}"#).unwrap();
        }
    }
    let mut counts = HashMap::new();
    for word in seen.split(|char: char| !char.is_alphanumeric()) {
        *counts.entry(word).or_insert(0) += 1;
    }
    assert!((0..1200).filter(|number| *number != 600).all(|number| counts[format!("number{number}").as_str()] == 1));
    assert!((0..3000).all(|word| counts[format!("long{word}").as_str()] == 1));
    assert_eq!(notes.title, "Numbers");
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
fn what_is_settled_leaves_the_notes_and_stays_away() {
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
    // The last pass reads the first turn again.
    let request = notes.after(&call(&turns, &lists)).unwrap();
    notes.take(&request, &found).unwrap();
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

/// The same line, once found without its day or its name.
#[test]
fn a_line_that_is_found_again_keeps_and_gains_who_and_when() {
    let turns = turns(&["Ann: I will send the budget on Friday.", "Bo: Nice, so Ann sends the budget."]);
    let lists = WordLists::default();
    let todo = |request: &Request, words, who, when| {
        let from = number_of(request, words);
        let line = json!({
            "from": [from], "replaces": "new", "text in English": "Send the budget", "who": who, "when": when,
        });
        answer(json!([line]), json!([]), json!([]))
    };
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..1], &lists), MINUTE).unwrap();
    notes.take(&request, &todo(&request, "I will send", "Ann", "")).unwrap();
    let request = notes.after(&call(&turns, &lists)).unwrap();
    let mut later = notes.clone();
    notes.take(&request, &todo(&request, "I will send", "", "Friday")).unwrap();
    assert_eq!(texts(&notes), ["Send the budget (Ann, Friday)"]);
    later.take(&request, &todo(&request, "Bo: Nice", "", "")).unwrap();
    assert_eq!(texts(&later), ["Send the budget (Ann)"]);
}

/// The live pass missed that somebody repeated the first choice, and the last pass finds it.
#[test]
fn a_choice_that_was_repeated_before_it_was_replaced_stays_away() {
    let turns = turns(&[
        "Ann: Let's travel by train, that is the easiest.",
        "Bo: Yes, travel by train, I like that.",
        "Ann: The train is full. We hire a minibus.",
        "Bo: No, wait, there is room again. We travel by train.",
    ]);
    let lists = WordLists::default();
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..1], &lists), MINUTE).unwrap();
    notes.take(&request, &decision(&request, "Let's travel", "new", "Travel by train")).unwrap();
    let request = notes.during(&call(&turns[..3], &lists), 3 * MINUTE).unwrap();
    notes.take(&request, &decision(&request, "hire a minibus", "N1", "Hire a minibus")).unwrap();
    let mut back = notes.clone();

    let request = notes.after(&call(&turns[..3], &lists)).unwrap();
    notes.take(&request, &decision(&request, "Yes, travel", "new", "Travel by train")).unwrap();
    assert_eq!(texts(&notes), ["Hire a minibus"]);
    // Somebody who really goes back to it later is heard.
    let request = back.during(&call(&turns, &lists), 4 * MINUTE).unwrap();
    back.take(&request, &decision(&request, "there is room", "N1", "Travel by train")).unwrap();
    assert_eq!(texts(&back), ["Travel by train"]);
}

/// The live pass missed the day that was named first, and dropped later. The last pass finds it.
#[test]
fn the_last_pass_does_not_bring_back_a_dropped_day() {
    let turns = turns(&[
        "Ann: Somebody has to send the budget on Friday.",
        "Bo: Send the budget whenever you like, there is no hurry any more.",
    ]);
    let lists = WordLists::default();
    let todo = |request: &Request, words, when| {
        let from = number_of(request, words);
        let line = json!({ "from": [from], "replaces": "new", "text in English": "Send the budget", "when": when });
        answer(json!([line]), json!([]), json!([]))
    };
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns, &lists), 2 * MINUTE).unwrap();
    notes.take(&request, &todo(&request, "whenever", "")).unwrap();
    let request = notes.after(&call(&turns, &lists)).unwrap();
    notes.take(&request, &todo(&request, "Somebody has to", "Friday")).unwrap();
    assert_eq!(texts(&notes), ["Send the budget"]);
    assert_eq!(notes.lines()[0].turns, [id(0), id(1)]);
}

/// Two settled at once, of which one gets something in its place, and a task that shares its turn with a settled one.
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

    let request = notes.after(&call(&turns, &lists)).unwrap();
    let again = json!([todo(1, "new", "Print all the flyers"), todo(1, "new", "Book the hall")]);
    notes.take(&request, &answer(again, json!([]), json!([]))).unwrap();
    assert_eq!(texts(&notes), ["Send the budget on Friday", "Book the hall"]);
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

    // Nobody knows whose budget this is, so nobody's changes.
    let unclear = json!([line(last, "new", "Send the budget", "", "Friday")]);
    notes.take(&request, &answer(unclear, json!([]), json!([]))).unwrap();
    assert_eq!(texts(&notes)[2..], ["Send the budget (Bo)", "Send the budget (Ann)", "Send the budget (Friday)"]);
}

/// Two results of one question, and a task that looks like one that was replaced.
#[test]
fn what_only_looks_like_an_old_line_is_still_added() {
    let turns = turns(&[
        "Ann: Who tells Legal? And please send the draft to Legal and to Finance.",
        "Bo: I'll book a review with Legal instead. Finance still needs the draft. We tell Legal on Monday, by mail.",
    ]);
    let lists = WordLists::default();
    let line = |from: &[u64], replaces: &str, text: &str| json!({ "from": from, "replaces": replaces, "text in English": text });
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns[..1], &lists), MINUTE).unwrap();
    let todo = json!([line(&[1], "new", "Send the draft to Legal")]);
    let open = json!([line(&[1], "new", "Who tells Legal?")]);
    notes.take(&request, &answer(todo, open, json!([]))).unwrap();
    let ids: Vec<_> = notes.lines().iter().map(|line| (line.kind, line.id.to_string())).collect();
    assert_eq!(ids, [(Kind::ToDo, "N1".into()), (Kind::Question, "N2".into())]);

    let request = notes.during(&call(&turns, &lists), 2 * MINUTE).unwrap();
    let from = [number_of(&request, "book a review")];
    let todos = json!([line(&from, "N1", "Book a review with Legal"), line(&from, "N2", "Mail them")]);
    let decisions = json!([line(&from, "N2", "Legal hears it on Monday")]);
    notes.take(&request, &answer(todos, json!([]), decisions)).unwrap();
    assert_eq!(texts(&notes), ["Book a review with Legal", "Legal hears it on Monday", "Mail them"]);

    let request = notes.after(&call(&turns, &lists)).unwrap();
    let missed = json!([line(&[1, 2], "new", "Send the draft to Finance")]);
    notes.take(&request, &answer(missed, json!([]), json!([]))).unwrap();
    assert_eq!(texts(&notes)[3..], ["Send the draft to Finance"]);
}

/// A model that answers anything, and which lines it named.
struct Nonsense {
    random: Random,
    /// The ones that get something in their place, and the ones that it wants gone.
    replaced: Vec<String>,
    dropped: Vec<String>,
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
        format!("N{}", self.random.below(12))
    }

    fn dropped(&mut self) -> String {
        let note = self.note();
        self.dropped.push(note.clone());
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
            self.replaced.push(replaces.clone());
            let (who, when) = (self.random.one_of(&["", "Ann", "Bo"]), self.random.one_of(&["", "Friday"]));
            json!({
                "from": self.from(), "replaces": replaces, "text in English": self.text(), "who": who, "when": when,
            })
        };
        (0..count).map(line).collect()
    }

    /// Something for every kind of request, and sometimes for none.
    fn answer(&mut self) -> String {
        self.replaced.clear();
        self.dropped.clear();
        if self.random.below(8) == 0 {
            return "{".into();
        }
        let (settled_count, pair_count) = (self.random.below(3), self.random.below(3));
        let settled = |_| json!({ "from": self.from(), "note": self.dropped() });
        let settled: Value = (0..settled_count).map(settled).collect();
        let pairs: Value = (0..pair_count).map(|_| json!([self.dropped(), self.dropped()])).collect();
        let (todos, decisions, open) = (self.lines(), self.lines(), self.lines());
        json!({
            "todos": todos, "decisions": decisions, "open": open, "settled": settled, "pairs": pairs,
            "title": "Plan", "summary": "A plan",
        })
        .to_string()
    }
}

/// Whatever a model answers, a line only goes when the answer wants it gone by its id, and gives nothing in its place. A line
/// of the owner stays as it is, and what they removed stays away. Nobody gets the to-do of somebody else, and nothing new
/// gets there twice.
#[test]
fn random_answers_never_lose_change_or_double_a_line() {
    let said: Vec<_> = (0..12).map(|number| format!("Ann: On Friday Bo does thing {number} with the hall.")).collect();
    let (turns, lists) = (turns(&said.iter().map(String::as_str).collect::<Vec<_>>()), WordLists::default());
    let words = |line: &Line| line.to_string().to_lowercase().replace(['(', ')', ','], "");
    // Without the lines that the answer changed, because it can make two the same on purpose.
    let doubles = |notes: &Notes, changed: &[String]| {
        let lines = notes.lines().iter().filter(|line| !changed.contains(&line.id.to_string()));
        let lines: Vec<_> = lines.map(words).collect();
        lines.len() - lines.iter().collect::<HashSet<_>>().len()
    };
    let mut gone = 0;
    for seed in 0..400 {
        let mut model = Nonsense { random: Random(seed), replaced: Vec::new(), dropped: Vec::new(), seen: 0 };
        let (mut notes, mut removed) = (Notes::default(), Vec::new());
        for step in 1..60 {
            let now = call(&turns[..turns.len().min(step)], &lists);
            let is_over = step > turns.len();
            let request = if is_over { notes.after(&now) } else { notes.during(&now, step as u64 * MINUTE) };
            let Some(request) = request else { break };
            // The owner does something while the model thinks.
            if let Some(line) = notes.lines().get(model.random.below(20)).cloned() {
                match model.random.below(3) {
                    0 => {
                        notes.remove(line.id);
                        removed.push(words(&line));
                    }
                    1 => notes.edit(Line { text: format!("Mine {step}"), ..line }),
                    _ => drop(notes.add(Kind::ToDo, &format!("Also mine {step}"))),
                }
            }
            let is_said = |line: &&str| line.starts_with(|char: char| char.is_ascii_digit());
            let is_tidying = !request.schema.as_ref().unwrap()["properties"]["pairs"].is_null();
            model.seen = request.text.lines().filter(is_said).count();
            let (before, answer) = (notes.clone(), model.answer());
            // Broken ones too.
            let _ = notes.take(&request, &answer);

            for line in before.lines() {
                let after = notes.lines().iter().find(|after| after.id == line.id);
                let id = line.id.to_string();
                let is_replaced = !is_tidying && model.replaced.contains(&id);
                let is_right = match after {
                    Some(after) if line.is_from_owner => after == line,
                    Some(after) => is_replaced || line.who.is_empty() || after.who == line.who,
                    None => !line.is_from_owner && !is_replaced && model.dropped.contains(&id),
                };
                assert!(is_right, "seed {seed}, step {step}: {line:?} became {after:?} after {answer}");
                gone += usize::from(after.is_none());
            }
            let (now, then) = (doubles(&notes, &model.replaced), doubles(&before, &model.replaced));
            assert!(now <= then, "seed {seed}, step {step}: {:?} after {answer}", texts(&notes));
            let was_there = |line: &Line| before.lines().iter().any(|before| words(before) == words(line));
            let is_back = |line: &&Line| !line.is_from_owner && removed.contains(&words(line)) && !was_there(line);
            assert_eq!(notes.lines().iter().find(is_back), None, "seed {seed}, step {step}");
        }
    }
    assert!(gone > 300, "only {gone} lines went, so this proves little");
}
