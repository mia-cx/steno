//! Speaks with the server as an agent does.
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    path::Path,
    process::{Command, Stdio},
    thread,
};
use steno_mcp::{Answer, Ask, KEY, NOT_THERE, OTHER_KEY, Part, Question, serve};

/// Sends these messages, and gives the answers and what was asked of Steno.
fn talk(messages: &[Value]) -> (Vec<Value>, Vec<Ask>) {
    let input: String = messages.iter().map(|message| format!("{message}\n")).collect();
    let (mut output, asked) = (Vec::new(), RefCell::new(Vec::new()));
    let ask = |ask: &Ask| {
        asked.borrow_mut().push(ask.clone());
        match ask {
            Ask::Read { call: 7, .. } => Err("There is no Call 7.".to_owned()),
            Ask::LookAtBoard { .. } => Ok(vec![Part::Png { png: "iVBOR".into() }]),
            _ => Ok(vec!["one\ntwo".to_owned().into(), "the end".to_owned().into()]),
        }
    };
    serve(input.as_bytes(), &mut output, ask).unwrap();
    let answers = String::from_utf8(output).unwrap();
    (answers.lines().map(|line| serde_json::from_str(line).unwrap()).collect(), asked.into_inner())
}

fn message(id: i64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

#[test]
fn an_agent_gets_the_tools_and_their_answers() {
    let (answers, asked) = talk(&[
        message(0, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {} })),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        message(1, "tools/list", json!({})),
        message(2, "tools/call", json!({ "name": "list_calls" })),
        message(3, "tools/call", json!({ "name": "read", "arguments": { "call": 7, "what": "notes" } })),
        message(4, "ping", json!({})),
        message(5, "tools/call", json!({ "name": "look_at_board", "arguments": { "call": 1, "board": "a" } })),
    ]);
    assert_eq!(answers.iter().map(|answer| answer["id"].as_i64().unwrap()).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
    let picture = json!({ "type": "image", "data": "iVBOR", "mimeType": "image/png" });
    assert_eq!(answers[5]["result"]["content"], json!([picture]));
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    let tools = answers[1]["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["list_calls", "read", "add_document", "change_board", "look_at_board"]);
    let changes = |tool: &&Value| tool["annotations"]["destructiveHint"] == true;
    assert_eq!(tools.iter().filter(changes).map(|tool| &tool["name"]).collect::<Vec<_>>(), ["change_board"]);
    assert_eq!(answers[2]["result"]["content"][0], json!({ "type": "text", "text": "one\ntwo" }));
    assert_eq!((&answers[2]["result"]["isError"], &answers[3]["result"]["isError"]), (&json!(false), &json!(true)));
    assert_eq!(answers[3]["result"]["content"][0]["text"], "There is no Call 7.");
    let read = Ask::Read { call: 7, what: "notes".into(), from: None };
    let look = Ask::LookAtBoard { call: 1, board: "a".into() };
    assert_eq!(asked, [Ask::ListCalls { from: None }, read, look]);
}

/// Steno never hears of these.
#[test]
fn what_is_no_tool_is_refused() {
    let (answers, asked) = talk(&[
        message(1, "tools/call", json!({ "name": "delete_call", "arguments": { "call": 1 } })),
        message(2, "tools/call", json!({ "name": "read", "arguments": { "call": "one", "what": "notes" } })),
        message(3, "tools/call", json!({ "name": "read", "arguments": { "call": 1, "what": "notes", "path": "/" } })),
        message(4, "resources/list", json!({})),
        json!("nothing"),
    ]);
    let codes: Vec<_> = answers.iter().map(|answer| answer["error"]["code"].as_i64().unwrap()).collect();
    assert_eq!(codes, [-32602, -32602, -32602, -32601]);
    assert_eq!(asked, []);
    // One that nobody knows yet gets the newest of these, and so does the one that puts more messages on a line.
    for version in ["2031-01-01", "2025-03-26"] {
        let (answers, _) = talk(&[message(1, "initialize", json!({ "protocolVersion": version }))]);
        assert_eq!(answers[0]["result"]["protocolVersion"], "2025-11-25");
    }
}

/// Starts the program as an agent does, and gives what it says when it is asked for the Calls.
fn list_calls(socket: &Path, key: Option<&str>) -> Value {
    let mut program = Command::new(env!("CARGO_BIN_EXE_steno-mcp"));
    program.arg(socket).env_remove(KEY).stdin(Stdio::piped()).stdout(Stdio::piped());
    if let Some(key) = key {
        program.env(KEY, key);
    }
    let mut program = program.spawn().unwrap();
    let asked = message(1, "tools/call", json!({ "name": "list_calls", "arguments": {} }));
    writeln!(program.stdin.take().unwrap(), "{asked}").unwrap();
    let output = program.wait_with_output().unwrap();
    assert!(output.status.success(), "it ends when the agent is gone");
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["result"].clone()
}

#[test]
fn the_program_passes_a_question_on_with_its_key() {
    let folder = std::env::temp_dir().join(format!("steno-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let socket = folder.join("s");
    let text = |result: &Value| result["content"][0]["text"].as_str().unwrap().to_owned();
    assert_eq!(text(&list_calls(&socket, Some("key"))), NOT_THERE);
    let steno = UnixListener::bind(&socket).unwrap();
    let steno = thread::spawn(move || {
        let (mut guest, _) = steno.accept().unwrap();
        let mut question = String::new();
        BufReader::new(&guest).read_line(&mut question).unwrap();
        let answer: Answer = Ok(vec!["[]".to_owned().into()]);
        writeln!(guest, "{}", serde_json::to_string(&answer).unwrap()).unwrap();
        // The next one gets no answer.
        drop(steno.accept().unwrap());
        serde_json::from_str::<Question>(&question).unwrap()
    });
    let answer = list_calls(&socket, Some("the key"));
    assert_eq!((text(&answer).as_str(), &answer["isError"]), ("[]", &json!(false)));
    let answer = list_calls(&socket, Some("the key"));
    assert!(text(&answer).contains("stopped") && answer["isError"] == true);
    let question = steno.join().unwrap();
    assert_eq!((question.key.as_str(), &question.ask["name"]), ("the key", &json!("list_calls")));
    assert_eq!(text(&list_calls(&socket, None)), OTHER_KEY);
    std::fs::remove_dir_all(folder).unwrap();
}
