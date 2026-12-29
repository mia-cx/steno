use std::{fs, path::Path, time::Duration};

use serde_json::{Value, json};
use steno_text::{Error, Event, Harness, Reply, Task};
use tempfile::TempDir;
use tokio::time::sleep;

use crate::fake::{failure, gone, script, skip_text, soon};

/// Prints one line of JSON. Goes before every script.
const SAY: &str = "say() { printf '%s\\n' \"$1\"; }\n";

fn folders() -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("project")).unwrap();
    fs::create_dir(folder.path().join("my drafts")).unwrap();
    folder
}

fn task(folder: &Path, conversation: Option<&str>) -> Task {
    Task {
        prompt: "Write it".into(),
        project: folder.join("project"),
        drafts: folder.join("my drafts"),
        model: Some("big".into()),
        conversation: conversation.map(Into::into),
    }
}

fn claude(folder: &Path, play: &str, conversation: Option<&str>) -> Reply {
    let tools = script(folder, "claude", &format!("{SAY}{play}"));
    Harness::claude(&tools).unwrap().ask(task(folder, conversation))
}

fn codex(folder: &Path, play: &str, conversation: Option<&str>) -> Reply {
    let tools = script(folder, "codex", &format!("{SAY}{play}"));
    Harness::codex(&tools).unwrap().ask(task(folder, conversation))
}

/// The lines of JSON that a script kept in a file.
fn kept(folder: &Path, file: &str) -> Vec<Value> {
    let text = fs::read_to_string(folder.join(file)).unwrap();
    text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

const CLAUDE_START: &str = r#"
echo "$@" > args
read -r line; printf "%s\n" "$line" > got
say '{"type":"system","subtype":"init","session_id":"c1"}'
"#;

#[tokio::test]
async fn claude_streams_asks_and_is_refused() {
    let folder = folders();
    let play = r#"
say 'a warning that is not JSON'
say '{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text","text":""}}}'
say '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Let me "}}}'
say '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"look."}}}'
say '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"/etc/x"}}}'
read -r line; printf "%s\n" "$line" >> got
say '{"type":"control_request","request_id":"r2","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which?","options":[{"label":"A"},{"label":"B"}]},{"question":"Why?","options":[]}]}}}'
read -r line; printf "%s\n" "$line" >> got
say '{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text","text":""}}}'
say '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Done."}}}'
say '{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"}'
read -r line"#;
    let mut reply = claude(folder.path(), &format!("{CLAUDE_START}{play}"), Some("c0"));

    let Some(Event::Started(id)) = soon(reply.next()).await else { panic!("not started") };
    assert_eq!(id, "c1");
    let (text, Event::Question(which)) = skip_text(&mut reply).await else { panic!("no question") };
    assert_eq!(
        (text.as_str(), which.text.as_str(), which.options),
        ("Let me look.", "Which?", vec!["A".into(), "B".into()])
    );
    let (_, Event::Question(why)) = skip_text(&mut reply).await else { panic!("no second question") };
    reply.answer(&why.id, "Because");
    reply.answer("nonsense", "ignored");
    reply.answer(&which.id, "B");
    let (_, Event::End(Ok(answer))) = skip_text(&mut reply).await else { panic!("no answer") };
    assert_eq!(answer.text, "Let me look.\n\nDone.");
    // Too late, and harmless.
    reply.answer(&which.id, "A");
    assert!(reply.next().await.is_none());

    let got = kept(folder.path(), "got");
    assert_eq!(got[0]["message"]["content"], "Write it");
    let refused = &got[1]["response"];
    assert_eq!((&refused["request_id"], &refused["response"]["behavior"]), (&json!("r1"), &json!("deny")));
    let answers = &got[2]["response"]["response"]["updatedInput"]["answers"];
    assert_eq!(*answers, json!({ "Which?": "B", "Why?": "Because" }));
    let args = fs::read_to_string(folder.path().join("args")).unwrap();
    assert!(args.contains("--restricted") && args.contains("--resume c0") && args.contains("--model big"));
    assert!(!args.contains("Write it"), "everybody can see arguments");
}

/// A tool that ignores every kind request to stop, and started a program of its own.
const STUBBORN: &str = r#"
trap '' TERM INT HUP
sleep 1000 & echo $! > child
echo $$ > tool
while :; do sleep 1000; done"#;

#[tokio::test]
async fn nothing_is_left_after_a_stop() {
    let folder = folders();
    let mut reply = claude(folder.path(), &format!("{CLAUDE_START}{STUBBORN}"), None);
    assert!(matches!(soon(reply.next()).await, Some(Event::Started(_))));
    soon(async {
        while !folder.path().join("tool").exists() {
            tokio::task::yield_now().await
        }
    })
    .await;
    soon(reply.stop()).await.unwrap();
    for process in ["tool", "child"] {
        let id = fs::read_to_string(folder.path().join(process)).unwrap();
        assert!(!crate::fake::runs(id.trim()), "{process} still runs");
    }
}

/// Proves that a stop doesn't wait for a tool that no longer reads what it is told.
#[tokio::test]
async fn a_tool_that_stopped_reading_is_stopped_too() {
    let folder = folders();
    let tools = script(folder.path(), "claude", STUBBORN);
    // More than a pipe holds.
    let task = Task { prompt: "x".repeat(1 << 20), ..task(folder.path(), None) };
    let reply = Harness::claude(&tools).unwrap().ask(task);
    soon(async {
        while !folder.path().join("tool").exists() {
            sleep(Duration::from_millis(10)).await
        }
    })
    .await;
    // Until the pipe is full.
    sleep(Duration::from_millis(300)).await;
    soon(reply.stop()).await.unwrap();
    for process in ["tool", "child"] {
        let id = fs::read_to_string(folder.path().join(process)).unwrap();
        assert!(!crate::fake::runs(id.trim()), "{process} still runs");
    }
}

/// Proves that a mistake in the app can't make the project writable.
#[tokio::test]
async fn nested_folders_are_refused_before_the_tool_starts() {
    let folder = folders();
    let path = |name: &str| folder.path().join(name);
    fs::create_dir(path("project/drafts")).unwrap();
    std::os::unix::fs::symlink(path("project/drafts"), path("elsewhere")).unwrap();
    let tools = script(folder.path(), "claude", "touch started");
    let tools_too = script(folder.path(), "codex", "touch started");
    let harnesses = [Harness::claude(&tools).unwrap(), Harness::codex(&tools_too).unwrap()];
    let cases = [
        ("project", "project"),
        ("project", "project/drafts"),
        ("project/drafts", "project"),
        ("project", "elsewhere"),
        ("project", "my drafts/../project/drafts"),
    ];
    for harness in &harnesses {
        for (project, drafts) in cases {
            let task = Task { project: path(project), drafts: path(drafts), ..task(folder.path(), None) };
            let error = failure(harness.ask(task)).await;
            assert!(matches!(error, Error::NestedFolders), "{project} and {drafts}: {error:?}");
        }
    }
    assert!(!path("started").exists());
    // Names that only look alike are fine.
    fs::create_dir(path("project 2")).unwrap();
    let task = Task { drafts: path("project 2"), ..task(folder.path(), None) };
    assert!(matches!(failure(harnesses[0].ask(task)).await, Error::BrokenOff));
}

#[tokio::test]
async fn a_dropped_reply_stops_too() {
    let folder = folders();
    let mut reply = claude(folder.path(), &format!("{CLAUDE_START}{STUBBORN}"), None);
    assert!(matches!(soon(reply.next()).await, Some(Event::Started(_))));
    drop(reply);
    gone(&folder.path().join("tool")).await;
    gone(&folder.path().join("child")).await;
}

#[tokio::test]
async fn claude_fails_clearly() {
    let sign_in = r#"say '{"type":"assistant","error":"authentication_failed"}'
say '{"type":"result","subtype":"success","is_error":true}'"#;
    let folder = folders();
    assert!(matches!(failure(claude(folder.path(), sign_in, None)).await, Error::SignIn));
    let folder = folders();
    assert!(matches!(failure(claude(folder.path(), CLAUDE_START, None)).await, Error::BrokenOff));
}

/// Codex up to the start of a turn. The numbers are those of the four calls before it.
const CODEX_START: &str = r#"
next() { read -r line && printf "%s\n" "$line" >> got; }
next; say '{"id":1,"result":{}}'
next; next; say '{"id":2,"result":{"config":{"mcp_servers":{"owner.files":{"command":"x"}}}}}'
next; say '{"method":"thread/started","params":{}}'; say '{"id":3,"result":{"thread":{"id":"t1"}}}'
next; say '{"id":4,"result":{"turn":{"id":"u1"}}}'
"#;

#[tokio::test]
async fn codex_streams_asks_and_is_refused() {
    let folder = folders();
    let play = r#"
say '{"method":"item/agentMessage/delta","params":{"itemId":"i1","delta":"Let me "}}'
say '{"method":"item/agentMessage/delta","params":{"itemId":"i1","delta":"look."}}'
say '{"id":70,"method":"item/commandExecution/requestApproval","params":{"command":"rm"}}'; next
say '{"id":71,"method":"item/permissions/requestApproval","params":{}}'; next
say '{"id":72,"method":"item/tool/requestUserInput","params":{"questions":[{"id":"q","question":"Which?","options":null}]}}'; next
say '{"method":"item/agentMessage/delta","params":{"itemId":"i2","delta":"Done."}}'
say '{"method":"turn/completed","params":{"turn":{"id":"u1","status":"completed"}}}'
next"#;
    let mut reply = codex(folder.path(), &format!("{CODEX_START}{play}"), None);
    let Some(Event::Started(id)) = soon(reply.next()).await else { panic!("not started") };
    assert_eq!(id, "t1");
    let (_, Event::Question(question)) = skip_text(&mut reply).await else { panic!("no question") };
    reply.answer(&question.id, "That one");
    let (_, Event::End(Ok(answer))) = skip_text(&mut reply).await else { panic!("no answer") };
    assert_eq!(answer.text, "Let me look.\n\nDone.");

    let got = kept(folder.path(), "got");
    let project = folder.path().canonicalize().unwrap();
    let config = &got[3]["params"]["config"];
    let folders = &config["permissions"]["drafts"]["filesystem"];
    assert_eq!(got[3]["method"], "thread/start");
    assert_eq!(folders[":root"], "deny");
    assert_eq!(folders[project.join("project").to_str().unwrap()], "read");
    assert_eq!(folders[project.join("my drafts").to_str().unwrap()], "write");
    assert_eq!(config["mcp_servers"], json!({ "owner.files": { "enabled": false } }));
    assert_eq!(got[4]["params"]["input"][0]["text"], "Write it");
    assert_eq!(got[5]["result"]["decision"], "decline");
    assert!(got[6]["error"].is_object());
    assert_eq!(got[7]["result"]["answers"], json!({ "q": { "answers": ["That one"] } }));
}

#[tokio::test]
async fn codex_is_interrupted_and_continues_later() {
    let folder = folders();
    let mut reply = codex(folder.path(), &format!("{CODEX_START}next; next"), Some("t1"));
    assert!(matches!(soon(reply.next()).await, Some(Event::Started(_))));
    soon(async {
        while fs::read_to_string(folder.path().join("got")).unwrap().lines().count() < 5 {
            tokio::task::yield_now().await;
        }
        // Until the answer to the last call has been read too.
        sleep(Duration::from_millis(200)).await;
    })
    .await;
    soon(reply.stop()).await.unwrap();
    let got = kept(folder.path(), "got");
    assert_eq!((&got[3]["method"], &got[3]["params"]["threadId"]), (&json!("thread/resume"), &json!("t1")));
    assert_eq!(got[5]["method"], "turn/interrupt");
    assert_eq!(got[5]["params"], json!({ "threadId": "t1", "turnId": "u1" }));
}

#[tokio::test]
async fn codex_reports_a_usage_limit() {
    let folder = folders();
    let play = r#"say '{"method":"turn/completed","params":{"turn":{"status":"failed","error":{"message":"x","codexErrorInfo":"usageLimitExceeded"}}}}'"#;
    let reply = codex(folder.path(), &format!("{CODEX_START}{play}"), None);
    assert!(matches!(failure(reply).await, Error::Limit));
}
