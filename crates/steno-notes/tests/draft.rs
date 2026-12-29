//! Markdown documents from a Call, with made-up answers in place of a model.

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
