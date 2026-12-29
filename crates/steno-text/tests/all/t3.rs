use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use serde_json::{Value, json};
use steno_text::{Error, Event, Mode, T3, T3Model, T3Task, T3Thread};

use crate::fake::{Response, Seen, Server, events, failure, json, serve, skip_text, soon};

/// Plays T3 Code's MCP server. `tool` answers one call, by its name and arguments.
async fn t3(tool: impl Fn(&str, &Value) -> Value + Send + Sync + 'static) -> Server {
    serve(move |Seen { head, body, .. }: &Seen| {
        if !head.contains("authorization: bearer token") {
            return json(401, json!({ "error": "invalid_mcp_credential" }));
        }
        match body["method"].as_str().unwrap() {
            "initialize" => json(200, json!({ "jsonrpc": "2.0", "id": 1, "result": {} })),
            "tools/call" => {
                let result = tool(body["params"]["name"].as_str().unwrap(), &body["params"]["arguments"]);
                let result = json!({ "isError": result.is_null(), "structuredContent": result });
                // News first, which isn't the answer.
                let news = json!({ "jsonrpc": "2.0", "method": "notifications/progress" });
                events(&[news, json!({ "jsonrpc": "2.0", "id": 2, "result": result })])
            }
            _ => Response { text: String::new(), ..json(202, Value::Null) },
        }
    })
    .await
}

fn calls(server: &Server, tool: &str) -> Vec<Value> {
    let seen = server.seen.lock().unwrap();
    let calls = seen.iter().filter(|seen| seen.body["params"]["name"] == tool);
    calls.map(|seen| seen.body["params"]["arguments"].clone()).collect()
}

fn new_thread() -> T3Task {
    let model = Some(T3Model { provider: "codex".into(), model: "big".into() });
    let thread = T3Thread::New { title: "Spec".into(), project: Some("p1".into()), model, mode: Mode::Supervised };
    T3Task { prompt: "Write it".into(), thread }
}

fn message(position: u64, run: &str, status: &str, text: &str) -> Value {
    json!({ "position": position, "itemId": format!("i{position}"), "runId": run, "type": "assistant_message", "status": status, "text": text })
}

#[tokio::test]
async fn a_thread_reports_asks_and_finishes() {
    let answered = Arc::new(Mutex::new(false));
    let server = t3(move |tool, arguments| {
        let mut answered = answered.lock().unwrap();
        match tool {
            "t3_thread_launch" => json!({ "threadId": "t1", "runId": "r1" }),
            "t3_thread_wait" => json!({ "status": if *answered { "completed" } else { "waiting" } }),
            "t3_thread_read" if arguments["itemId"] == "i1" => json!({ "items": [{ "text": "look." }] }),
            "t3_thread_read" => {
                let mut long = message(1, "r1", "completed", "Let me ");
                long["nextTextOffset"] = 7.into();
                let last = message(2, "r1", if *answered { "completed" } else { "running" }, "Done.");
                let items: Vec<_> = [long, last]
                    .into_iter()
                    .filter(|item| item["position"].as_i64() > arguments["afterPosition"].as_i64())
                    .collect();
                let thread = if *answered {
                    json!({})
                } else {
                    json!({ "pendingRequestCount": 2, "pendingQuestionRequestIds": ["q1"] })
                };
                json!({ "thread": thread, "items": items, "hasMore": false })
            }
            "t3_pending_request" if arguments["action"] == "read" => {
                json!({ "questions": [{ "id": "which", "question": "Which?", "options": [{ "label": "A" }] }] })
            }
            "t3_pending_request" => {
                *answered = arguments["answers"] == json!({ "which": "A" });
                json!({})
            }
            _ => Value::Null,
        }
    })
    .await;

    let mut reply = T3::new(&server.url, "token").unwrap().ask(new_thread());
    let Some(Event::Started(thread)) = soon(reply.next()).await else { panic!("not started") };
    assert_eq!(thread, "t1");
    let (text, Event::Question(question)) = skip_text(&mut reply).await else { panic!("no question") };
    assert_eq!((text.as_str(), question.text.as_str()), ("Let me look.", "Which?"));
    assert!(matches!(soon(reply.next()).await, Some(Event::NeedsApproval)));
    reply.answer(&question.id, "A");
    let (_, Event::End(Ok(answer))) = skip_text(&mut reply).await else { panic!("no answer") };
    assert_eq!(answer.text, "Let me look.\n\nDone.");

    let launch = json!({ "title": "Spec", "message": "Write it", "projectId": "p1", "runtimeMode": "approval-required",
        "modelSelection": { "instanceId": "codex", "model": "big" } });
    assert_eq!(calls(&server, "t3_thread_launch"), [launch]);
}

#[tokio::test]
async fn a_thread_continues_with_only_what_is_new_and_stops() {
    // Ends a little after it was told to stop, as an agent does.
    let looks = AtomicUsize::new(0);
    let server = t3(move |tool, arguments| match tool {
        "t3_thread_read" if arguments["limit"] == 1 => json!({ "items": [message(7, "r1", "completed", "Old")] }),
        "t3_thread_read" => {
            json!({ "thread": {}, "items": [message(9, "r2", "completed", "New")], "hasMore": arguments["afterPosition"] == 7 })
        }
        "t3_thread_send" => json!({ "threadId": "t1", "runId": "r2" }),
        "t3_thread_interrupt" => {
            looks.fetch_add(1, Ordering::Relaxed);
            json!({ "status": "interrupt_requested" })
        }
        "t3_thread_wait" => {
            let running = looks.load(Ordering::Relaxed) < 2;
            json!({ "status": if running { "running" } else { "interrupted" }, "timedOut": running })
        }
        _ => json!({}),
    })
    .await;
    let task = T3Task { prompt: "More".into(), thread: T3Thread::Continue("t1".into()) };
    let mut reply = T3::new(&server.url, "token").unwrap().ask(task);
    assert!(matches!(soon(reply.next()).await, Some(Event::Started(_))));
    let Some(Event::Text(text)) = soon(reply.next()).await else { panic!("no text") };
    assert_eq!(text, "New");
    soon(reply.stop()).await.unwrap();
    // Not before T3 Code said that the turn ended.
    assert_eq!(calls(&server, "t3_thread_interrupt"), [(); 2].map(|()| json!({ "threadId": "t1", "runId": "r2" })));
    assert!(calls(&server, "t3_thread_read").iter().any(|read| read["afterPosition"] == 7));
}

/// Proves that a stop also ends what the agent handed to other threads, and waits for that.
#[tokio::test]
async fn an_own_thread_stops_with_all_that_it_handed_out() {
    let stops = AtomicUsize::new(0);
    let server = t3(move |tool, _| match tool {
        "t3_thread_launch" => json!({ "threadId": "t1", "runId": "r1" }),
        "t3_thread_interrupt" => {
            stops.fetch_add(1, Ordering::Relaxed);
            json!({ "status": "interrupt_requested" })
        }
        // The turn itself ends at once, and the other threads a little later.
        "t3_thread_wait" => match stops.load(Ordering::Relaxed) {
            0 => json!({ "status": "running", "timedOut": true }),
            stops => json!({ "status": "interrupted", "timedOut": stops < 2 }),
        },
        _ => json!({ "thread": {}, "items": [] }),
    })
    .await;
    let mut reply = T3::new(&server.url, "token").unwrap().ask(new_thread());
    assert!(matches!(soon(reply.next()).await, Some(Event::Started(_))));
    soon(reply.stop()).await.unwrap();
    assert_eq!(calls(&server, "t3_thread_interrupt"), [(); 2].map(|()| json!({ "threadId": "t1", "stop": true })));
    assert_eq!(calls(&server, "t3_thread_wait").last().unwrap()["untilDelegatedWorkSettled"], true);
}

/// Proves that Steno leaves other work in somebody else's thread alone, and says what it couldn't stop.
#[tokio::test]
async fn work_handed_out_in_a_continued_thread_may_go_on() {
    // The second T3 Code doesn't say whether anything goes on.
    for timed_out in [json!(true), Value::Null] {
        let stopped = AtomicUsize::new(0);
        let server = t3(move |tool, _| match tool {
            "t3_thread_send" => json!({ "threadId": "t1", "runId": "r2" }),
            "t3_thread_interrupt" => {
                stopped.store(1, Ordering::Relaxed);
                json!({ "status": "interrupt_requested" })
            }
            "t3_thread_wait" if stopped.load(Ordering::Relaxed) == 1 => {
                json!({ "status": "interrupted", "timedOut": timed_out })
            }
            "t3_thread_wait" => json!({ "status": "running", "timedOut": true }),
            _ => json!({ "thread": {}, "items": [] }),
        })
        .await;
        let task = T3Task { prompt: "More".into(), thread: T3Thread::Continue("t1".into()) };
        let mut reply = T3::new(&server.url, "token").unwrap().ask(task);
        assert!(matches!(soon(reply.next()).await, Some(Event::Started(_))));
        assert!(matches!(soon(reply.stop()).await, Err(Error::MayStillRun)));
        assert_eq!(calls(&server, "t3_thread_interrupt"), [json!({ "threadId": "t1", "runId": "r2" })]);
    }
}

/// Proves that a stop which T3 Code can't confirm isn't reported as one.
#[tokio::test]
async fn an_unconfirmed_stop_is_reported() {
    let stopping = AtomicUsize::new(0);
    let server = t3(move |tool, _| match tool {
        "t3_thread_launch" => json!({ "threadId": "t1", "runId": "r1" }),
        "t3_thread_interrupt" => {
            stopping.store(1, Ordering::Relaxed);
            Value::Null
        }
        "t3_thread_wait" if stopping.load(Ordering::Relaxed) == 1 => Value::Null,
        "t3_thread_wait" => json!({ "status": "running" }),
        _ => json!({ "thread": {}, "items": [] }),
    })
    .await;
    let mut reply = T3::new(&server.url, "token").unwrap().ask(new_thread());
    assert!(matches!(soon(reply.next()).await, Some(Event::Started(_))));
    assert!(matches!(soon(reply.stop()).await, Err(Error::MayStillRun)));

    // The same when Steno loses sight of the agent by itself.
    let blind = t3(|tool, _| match tool {
        "t3_thread_launch" => json!({ "threadId": "t1", "runId": "r1" }),
        _ => Value::Null,
    })
    .await;
    let mut reply = T3::new(&blind.url, "token").unwrap().ask(new_thread());
    assert!(matches!(soon(reply.next()).await, Some(Event::Started(_))));
    assert!(matches!(soon(reply.next()).await, Some(Event::End(Err(Error::MayStillRun)))));
    // Reading the end doesn't make it any more certain.
    assert!(matches!(soon(reply.stop()).await, Err(Error::MayStillRun)));
}

#[tokio::test]
async fn t3_lists_projects_and_models_and_fails_clearly() {
    let server = t3(|tool, arguments| match tool {
        "t3_project_list" if arguments["cursor"].is_null() => {
            json!({ "projects": [{ "id": "p1", "title": "One" }], "nextCursor": 1 })
        }
        "t3_project_list" => json!({ "projects": [{ "id": "p2", "title": "Two" }], "nextCursor": null }),
        "orchestrator_capabilities" => {
            json!({ "providers": [{ "providerInstanceId": "codex", "models": [{ "id": "big" }] }] })
        }
        _ => Value::Null,
    })
    .await;
    let t3 = T3::new(&server.url, "token").unwrap();
    let projects = soon(t3.projects()).await.unwrap();
    assert_eq!(projects.iter().map(|project| project.title.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
    assert_eq!(soon(t3.models()).await.unwrap(), [T3Model { provider: "codex".into(), model: "big".into() }]);
    assert!(matches!(failure(t3.ask(new_thread())).await, Error::Failed("T3 Code")));
    let stranger = T3::new(&server.url, "wrong").unwrap();
    assert!(matches!(failure(stranger.ask(new_thread())).await, Error::SignIn));
}
