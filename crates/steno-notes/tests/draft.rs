//! Markdown documents from a Call, with made-up answers in place of a model.

mod common;

use common::Random;
use serde_json::{Value, json};
use steno_core::{
    transcript::{SourceId, TurnId},
    word_lists::WordLists,
};
use steno_notes::{Call, Draft, Error, Kind, Notes, Said};

const LISTS: &WordLists = &WordLists { dictionary: Vec::new(), corrections: Vec::new(), replacements: Vec::new() };

fn turns<'a>(texts: &[&'a str]) -> Vec<Said<'a>> {
    let turn = |(number, text): (usize, &&'a str)| Said {
        turn: TurnId { source: SourceId(0), number: number as u32 },
        start: number as u64,
        speaker: "Ann",
        text,
    };
    texts.iter().enumerate().map(turn).collect()
}

fn call<'a>(turns: &'a [Said<'a>]) -> Call<'a> {
    Call { turns, lists: LISTS, language: Some("English"), room: 4096 }
}

fn changes(changes: Value) -> String {
    json!({ "changes": changes }).to_string()
}

const TALK: [&str; 2] = ["We need a login page with a big button.", "Oh, and the button should be green."];
const SPEC: &str = "# Login\n\n- A big button\n- A picture\n";

#[test]
fn is_written_from_the_request_the_notes_and_the_transcript() {
    let turns = turns(&TALK);
    let (mut draft, mut notes) = (Draft::new("a spec for this"), Notes::default());
    notes.add(Kind::Question, "Who draws the picture?");
    let request = draft.next(&call(&turns), &notes).unwrap();
    for words in ["a spec for this", "Who draws the picture?", "a big button", "should be green"] {
        assert!(request.text.contains(words), "{words}");
    }
    draft.take(&request, &format!("```markdown\n{SPEC}```"), false).unwrap();
    assert_eq!(draft.text(), SPEC);
    assert!(draft.next(&call(&turns), &notes).is_none());
    assert_eq!(draft.take(&request, "Something else", false), Err(Error::Late));
    assert_eq!(draft.text(), SPEC);
}

#[test]
fn the_last_pass_keeps_what_the_owner_wrote_and_does_not_bring_back_what_they_removed() {
    let turns = turns(&TALK);
    let (mut draft, notes) = (Draft::new("a spec"), Notes::default());
    let request = draft.next(&call(&turns[..1]), &notes).unwrap();
    draft.take(&request, SPEC, false).unwrap();
    draft.edit("# Login\n\n- A big button, on the left\n- Works on a phone\n- For everybody\n");

    draft.read_again();
    let request = draft.next(&call(&turns), &notes).unwrap();
    let answer = changes(json!([
        { "how": "replace", "line": 1, "text": "# The login page" },
        { "how": "replace", "line": 3, "text": "- A green button" },
        { "how": "add", "line": 3, "text": "- The button is green\n- A picture" },
        { "how": "replace", "line": 4, "text": "" },
    ]));
    draft.take(&request, &answer, false).unwrap();
    let expected =
        "# The login page\n\n- A big button, on the left\n- The button is green\n- Works on a phone\n- For everybody\n";
    assert_eq!(draft.text(), expected);
    assert!(draft.next(&call(&turns), &notes).is_none());
}

/// The app hides who somebody is from a model that isn't on this computer.
#[test]
fn hidden_details_stay_hidden_in_the_next_request() {
    let turns = turns(&TALK);
    let (mut draft, notes) = (Draft::new("a mail"), Notes::default());
    let shown = |line: &str| line.replace("[person 1]", "Sam").replace("[person 2]", "Robin");
    let request = draft.next(&call(&turns), &notes).unwrap();
    draft.take(&request, "Hi [person 1]\nAsk [person 2]\nBye", false).unwrap();
    assert_eq!(shown(&draft.text()), "Hi Sam\nAsk Robin\nBye\n");
    // The owner sees the names, removes one line and writes another.
    draft.edit_shown("Hi Sam\nThe button is green\nBye\n", shown);
    assert_eq!(draft.text(), "Hi [person 1]\nThe button is green\nBye\n");
    draft.read_again();
    let request = draft.next(&call(&turns), &notes).unwrap();
    assert!(request.text.contains("1| Hi [person 1]\n2| The button is green") && !request.text.contains("Sam"));
    let answer = changes(json!([
        { "how": "replace", "line": 1, "text": "Dear [person 1]" },
        { "how": "replace", "line": 2, "text": "" },
        { "how": "add", "line": 2, "text": "Ask [person 2]" },
    ]));
    draft.take(&request, &answer, false).unwrap();
    assert_eq!(draft.text(), "Dear [person 1]\nThe button is green\nBye\n");
}

/// Its line numbers are about the text from before the edit.
#[test]
fn an_answer_from_before_an_edit_is_refused_and_asked_again() {
    let turns = turns(&TALK);
    let (mut draft, notes) = (Draft::new("a spec"), Notes::default());
    let request = draft.next(&call(&turns[..1]), &notes).unwrap();
    draft.take(&request, SPEC, false).unwrap();
    let request = draft.next(&call(&turns), &notes).unwrap();
    draft.edit("My own first line\n# Login\n");
    let answer = changes(json!([{ "how": "replace", "line": 1, "text": "# Green" }]));
    assert_eq!(draft.take(&request, &answer, false), Err(Error::Late));
    assert_eq!(draft.text(), "My own first line\n# Login\n");
    assert!(draft.next(&call(&turns), &notes).unwrap().text.contains("1| My own first line"));
}

#[test]
fn a_broken_answer_leaves_the_document_as_it_was() {
    let turns = turns(&TALK);
    let (mut draft, notes) = (Draft::new("a spec"), Notes::default());
    let request = draft.next(&call(&turns), &notes).unwrap();
    assert_eq!(draft.take(&request, "", false), Err(Error::Broken));
    let request = draft.next(&call(&turns), &notes).unwrap();
    draft.take(&request, "# Login\n- A big but", true).unwrap();
    assert_eq!(draft.text(), "# Login\n");
    let request = draft.next(&call(&turns), &notes).unwrap();
    assert_eq!(draft.take(&request, r#"{"changes": [{"how": "add", "#, true), Err(Error::Broken));
    assert_eq!(draft.text(), "# Login\n");
}

/// Every change is about the text that the model saw, also when several are about one line.
#[test]
fn changes_to_one_line_keep_their_place_and_order() {
    let turns = turns(&TALK);
    let (mut draft, notes) = (Draft::new("a plan"), Notes::default());
    let request = draft.next(&call(&turns[..1]), &notes).unwrap();
    draft.take(&request, "# Plan\nThursday in the library\nBring cake", false).unwrap();
    let request = draft.next(&call(&turns), &notes).unwrap();
    let answer = changes(json!([
        { "how": "replace", "line": 3, "text": "" },
        { "how": "add", "line": 3, "text": "Bring tea" },
        { "how": "add", "line": 1, "text": "First" },
        { "how": "replace", "line": 2, "text": "Friday in the park" },
        { "how": "add", "line": 1, "text": "Second" },
        { "how": "add", "line": 3, "text": "Thursday in the library" },
    ]));
    draft.take(&request, &answer, false).unwrap();
    let expected = "# Plan\nFirst\nSecond\nFriday in the park\nBring tea\nThursday in the library\n";
    assert_eq!(draft.text(), expected);
}

#[test]
fn a_line_that_the_owner_wrote_or_deleted_twice_stays_that_way() {
    let turns = turns(&TALK);
    let (mut draft, notes) = (Draft::new("a plan"), Notes::default());
    let request = draft.next(&call(&turns), &notes).unwrap();
    draft.take(&request, "## Next\nCall Bo\n## Next\nCall Cy", false).unwrap();
    // The owner deletes one of two, and adds a copy of another.
    draft.edit("## Next\nCall Bo\nCall Cy\nCall Bo\n");
    draft.read_again();
    let request = draft.next(&call(&turns), &notes).unwrap();
    let answer = changes(json!([
        { "how": "replace", "line": 2, "text": "Call Dee" },
        { "how": "add", "line": 2, "text": "## Next" },
        { "how": "replace", "line": 4, "text": "" },
    ]));
    draft.take(&request, &answer, false).unwrap();
    assert_eq!(draft.text(), "## Next\nCall Bo\nCall Cy\nCall Bo\n");
}

#[test]
fn a_draft_that_the_owner_emptied_stays_empty() {
    let turns = turns(&TALK);
    let (mut draft, notes) = (Draft::new("a spec"), Notes::default());
    // Before anything is written, there is nothing to empty.
    draft.edit("");
    let request = draft.next(&call(&turns), &notes).unwrap();
    draft.take(&request, SPEC, false).unwrap();
    draft.edit("");
    draft.read_again();
    assert!(draft.next(&call(&turns), &notes).is_none());
    assert_eq!(draft.text(), "");
    // It goes on once they write something themselves.
    draft.edit("My own words\n");
    assert!(draft.next(&call(&turns), &notes).is_some());
}

/// The model gets the lines that the new part is about, and can only change those.
#[test]
fn a_long_document_still_fits_and_only_lines_that_were_shown_can_change() {
    let texts = ["The green button has to go to the left side."; 3];
    let turns = turns(&texts);
    let (mut draft, notes) = (Draft::new("a spec"), Notes::default());
    let request = draft.next(&call(&turns[..1]), &notes).unwrap();
    let mut lines: Vec<_> = (0..900).map(|number| format!("- Part {number} is about something else")).collect();
    lines[700] = "- The green button is on the right side".into();
    lines[5] = "x".repeat(20_000);
    draft.take(&request, &lines.join("\n"), false).unwrap();
    let request = draft.next(&call(&turns), &notes).unwrap();
    let size = request.system.len() + request.text.len();
    assert!(size / 3 + request.max_tokens as usize <= 4096, "{size} bytes");
    assert!(request.text.contains("701| - The green button") && !request.text.contains("900| "));
    let answer = changes(json!([
        { "how": "replace", "line": 701, "text": "- The green button is on the left side" },
        { "how": "replace", "line": 900, "text": "" },
    ]));
    draft.take(&request, &answer, false).unwrap();
    let text = draft.text();
    assert!(text.contains("left side") && !text.contains("right side") && text.lines().count() == 900);
}

#[test]
fn a_document_that_the_model_emptied_is_written_again() {
    let texts =
        ["We book the hall for the party.", "No, forget the hall and the party.", "Let's have dinner in the library."];
    let turns = turns(&texts);
    let (mut draft, notes) = (Draft::new("a plan"), Notes::default());
    let request = draft.next(&call(&turns[..1]), &notes).unwrap();
    draft.take(&request, "Book the hall\nBring a cake\n", false).unwrap();
    draft.edit("Book the hall\n");
    let request = draft.next(&call(&turns[..2]), &notes).unwrap();
    draft.take(&request, &changes(json!([{ "how": "replace", "line": 1, "text": "" }])), false).unwrap();
    assert_eq!(draft.text(), "");
    let request = draft.next(&call(&turns), &notes).unwrap();
    // The owner deleted the cake, and it stays away.
    draft.take(&request, "Dinner in the library\nBring a cake", false).unwrap();
    assert_eq!(draft.text(), "Dinner in the library\n");
}

/// Whatever a model answers, the owner's lines stay, in order, what they deleted stays away, and nothing gets there twice.
#[test]
fn random_changes_keep_what_the_owner_did() {
    const WORDS: [&str; 6] = ["Bring cake", "Bring tea", "Bring coffee", "Book the hall", "", "Call Bo"];
    let turns = turns(&["We need a plan for the party in the hall."; 40]);
    let notes = Notes::default();
    for seed in 0..400 {
        let mut random = Random(seed);
        let mut draft = Draft::new("a plan");
        let request = draft.next(&call(&turns[..1]), &notes).unwrap();
        draft.take(&request, "Bring cake\nBring tea\nBring coffee\nInvite people", false).unwrap();
        // The owner deletes a line, and writes one.
        let deleted = random.one_of(&["Bring cake", "Bring tea", "Bring coffee"]);
        let own = random.one_of(&["Mine", "Bring cake", "Bring tea"]);
        if own == deleted {
            continue; // They only moved it.
        }
        let mut lines: Vec<_> = draft.text().lines().filter(|line| *line != deleted).map(str::to_owned).collect();
        lines.insert(random.below(lines.len() + 1), own.into());
        draft.edit(&(lines.join("\n") + "\n"));
        let own_count = lines.iter().filter(|line| *line == own).count();
        for until in 2..30 {
            let Some(request) = draft.next(&call(&turns[..until]), &notes) else { break };
            let before = draft.text();
            let count = random.below(5);
            let change = |_| {
                let two = format!("{}\n{}", random.one_of(&WORDS), random.one_of(&WORDS));
                let text = if random.below(2) == 0 { random.one_of(&WORDS) } else { &two };
                json!({ "how": random.one_of(&["replace", "add"]), "line": random.below(7), "text": text })
            };
            let all: Value = (0..count).map(change).collect();
            draft.take(&request, &changes(all.clone()), false).unwrap();
            let text = draft.text();
            let place = format!("seed {seed}: {before:?} became {text:?} after {all}");
            let count = |text: &str, of: &str| text.lines().filter(|line| *line == of).count();
            assert_eq!(count(&text, own), own_count, "{place}");
            assert_eq!(count(&text, deleted), 0, "{place}");
            for line in WORDS.iter().filter(|line| !line.is_empty()) {
                assert!(count(&text, line) <= count(&before, line).max(1), "{place}");
            }
        }
    }
}

/// From the moment that they open the editor until they are done.
#[test]
fn no_model_works_on_a_document_while_the_owner_writes_in_it() {
    let (turns, notes) = (turns(&TALK), Notes::default());
    let lists = WordLists::default();
    let call = |turns| Call { turns, lists: &lists, language: None, room: 4096 };
    let mut draft = Draft::new("a mail");
    let request = draft.next(&call(&turns[..1]), &notes).unwrap();
    draft.take(&request, "Hi Sam\n", false).unwrap();
    let asked = draft.next(&call(&turns), &notes).unwrap();
    draft.begin();
    assert!(draft.is_written_in() && draft.next(&call(&turns), &notes).is_none(), "before the first letter");
    assert!(draft.take(&asked, &changes(json!([])), false).is_err(), "nor does an answer that was on its way");
    draft.type_in("Hi Sam\n4111 1");
    assert_eq!((draft.text().as_str(), draft.settled().as_str()), ("Hi Sam\n4111 1", "Hi Sam\n"));
    draft.end();
    assert_eq!(draft.settled(), "Hi Sam\n4111 1\n");
    assert!(draft.next(&call(&turns), &notes).is_some());
}
