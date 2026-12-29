//! Codex, through its app server: JSON-RPC in lines, without the version field.

use std::{ffi::OsStr, path::Path};

use serde_json::{Map, Value, json};

use crate::{
    CLIENT_NAME, Error, Event, Task, Tools,
    process::Process,
    reply::{Link, Questions, text},
};

pub struct Codex {
    process: Process,
    /// Codex itself, which its sandbox has to be able to read on Linux.
    program: String,
    last_id: u64,
    /// The thread and turn that run now.
    turn: Option<(String, String)>,
}

impl Codex {
    pub fn start(program: &Path, tools: &Tools, task: &Task) -> Result<Self, Error> {
        let process = Process::start(program, &[OsStr::new("app-server")], &task.project, tools)?;
        let program = program.canonicalize()?.to_string_lossy().into_owned();
        Ok(Self { process, program, last_id: 0, turn: None })
    }

    pub async fn run(&mut self, task: Task, link: &mut Link) -> Result<bool, Error> {
        let client = json!({ "name": CLIENT_NAME, "version": "0" });
        self.call("initialize", json!({ "clientInfo": client })).await?;
        self.process.send(json!({ "method": "initialized" })).await;

        let settings = self.call("config/read", json!({ "cwd": task.project })).await?;
        let mut params = json!({
            "cwd": task.project,
            "model": task.model,
            // Nobody is asked to let a command out of the sandbox. It just fails.
            "approvalPolicy": "never",
            "config": self.limits(&task, &settings["config"]["mcp_servers"]),
        });
        let thread = match &task.conversation {
            Some(id) => {
                params["threadId"] = id.as_str().into();
                self.call("thread/resume", params).await?
            }
            None => self.call("thread/start", params).await?,
        };
        let thread = text(&thread["thread"]["id"]).to_owned();
        link.send(Event::Started(thread.clone()));

        let input = json!([{ "type": "text", "text": task.prompt }]);
        let turn = self.call("turn/start", json!({ "threadId": thread, "input": input })).await?;
        self.turn = Some((thread, text(&turn["turn"]["id"]).into()));
        self.follow(link).await
    }

    /// Reads one folder, writes in the other, and nothing else: no network, no web search, and none of the owner's
    /// plugins, hooks and MCP servers, because the sandbox doesn't hold those.
    fn limits(&self, task: &Task, servers: &Value) -> Value {
        let folders = json!({
            ":root": "deny",
            ":minimal": "read",
            &self.program: "read",
            task.project.to_string_lossy(): "read",
            task.drafts.to_string_lossy(): "write",
        });
        let servers = servers.as_object().into_iter().flat_map(Map::keys);
        let servers: Map<_, _> = servers.map(|name| (name.clone(), json!({ "enabled": false }))).collect();
        json!({
            "default_permissions": "drafts",
            "permissions": { "drafts": { "filesystem": folders } },
            "web_search": "disabled",
            "features": { "apps": false, "connectors": false, "plugins": false, "hooks": false },
            "mcp_servers": servers,
        })
    }

    async fn follow(&mut self, link: &mut Link) -> Result<bool, Error> {
        let mut questions = Questions::default();
        let mut speaking = Value::Null;
        loop {
            let message = tokio::select! {
                message = self.process.receive(!questions.is_empty()) => message?,
                answer = link.answered() => {
                    if let Some((request, answers)) = questions.answer(answer) {
                        let answers = answers.into_iter().map(|(name, answer)| (name, json!({ "answers": [answer] })));
                        let answers: Map<_, _> = answers.collect();
                        self.process.send(json!({ "id": request, "result": { "answers": answers } })).await;
                    }
                    continue;
                }
            };
            let params = &message["params"];
            match text(&message["method"]) {
                "item/agentMessage/delta" => {
                    if speaking != params["itemId"] {
                        speaking = params["itemId"].clone();
                        link.new_message();
                    }
                    link.text(text(&params["delta"]));
                }
                "turn/completed" => {
                    self.turn = None;
                    return match text(&params["turn"]["status"]) {
                        "completed" => Ok(false),
                        "interrupted" => Err(Error::Stopped),
                        _ => Err(failed(&params["turn"]["error"]["codexErrorInfo"])),
                    };
                }
                "item/tool/requestUserInput" => {
                    questions.ask(link, message["id"].clone(), &params["questions"], "id");
                }
                // Codex took a question back.
                "serverRequest/resolved" => questions.retain(|request| *request != params["requestId"]),
                _ => self.refuse(&message).await,
            }
        }
    }

    /// Asks Codex something and waits for the result.
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, Error> {
        self.last_id += 1;
        self.process.send(json!({ "id": self.last_id, "method": method, "params": params })).await;
        loop {
            let mut message = self.process.receive(false).await?;
            if message["method"].is_null() && message["id"] == self.last_id {
                return match message["result"].take() {
                    Value::Null => Err(Error::Failed("Codex")),
                    result => Ok(result),
                };
            }
            self.refuse(&message).await;
        }
    }

    /// Says no to a request from Codex. Other messages need no answer.
    async fn refuse(&mut self, message: &Value) {
        if message["id"].is_null() || message["method"].is_null() {
            return;
        }
        let refusal = match text(&message["method"]) {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                json!({ "id": message["id"], "result": { "decision": "decline" } })
            }
            _ => json!({ "id": message["id"], "error": { "code": -32601, "message": "refused" } }),
        };
        self.process.send(refusal).await;
    }

    pub async fn close(mut self) {
        if let Some((thread, turn)) = self.turn.take() {
            let params = json!({ "threadId": thread, "turnId": turn });
            self.process.send(json!({ "id": 0, "method": "turn/interrupt", "params": params })).await;
        }
        self.process.close().await;
    }
}

fn failed(kind: &Value) -> Error {
    match text(kind) {
        "unauthorized" => Error::SignIn,
        "contextWindowExceeded" => Error::TooLong,
        "modelNotFound" => Error::NoModel,
        "cyberPolicy" | "bioPolicy" | "misalignmentPolicyViolation" => Error::Declined,
        limit if limit.ends_with("LimitExceeded") || limit == "sessionBudgetExceeded" => Error::Limit,
        _ => Error::Failed("Codex"),
    }
}
