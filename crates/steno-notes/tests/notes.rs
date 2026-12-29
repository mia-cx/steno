//! The Notes of a Call, with made-up answers in place of a model.

use std::collections::HashMap;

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
    let text = format!("Ann: We take the train. {} No, we take the bus after all.", "And so on. ".repeat(200));
    let (turns, lists) = (turns(&[&text]), WordLists::default());
    let mut notes = Notes::default();
    let request = notes.during(&call(&turns, &lists), MINUTE).unwrap();
    let last = request.text.lines().filter(|line| line.contains("Ann: ")).count();
    let line = |from, replaces, text| json!({ "from": [from], "replaces": replaces, "text in English": text });
    let found = json!([line(1, "new", "Take the train"), line(last, "N1", "Take the bus")]);
    notes.take(&request, &answer(json!([]), found, json!([]))).unwrap();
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
        todo(json!([2]), "Pack a bag", "Carla", "Friday"),
    ]);
    notes.take(&request, &answer(todos, json!([]), json!([]))).unwrap();
    assert_eq!(texts(&notes), ["Tell the others (Bo, Friday)", "Pack a bag"]);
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
