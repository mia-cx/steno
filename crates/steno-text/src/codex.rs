//! Codex, through its app server: JSON-RPC in lines, without the version field.
//!
//! It starts in the folder for drafts and never in the project. From the folder that it starts in, Codex takes a config file,
//! instructions, hooks, skills and MCP servers, when the owner trusts that folder. A project could loosen its limits that way, or
//! start a program. From another folder it only reads files, with the limits below.

use std::{ffi::OsStr, path::Path};

use serde_json::{Map, Value, json};

use crate::{
    CLIENT_NAME, Error, Event, Task, Tools,
    process::Process,
    reply::{Link, Questions, text},
};

pub struct Codex {
    process: Process,
    /// Codex itself, which has to run inside its own sandbox.
    program: String,
    /// The name of the limits. It is new every time, because Codex adds the limits of that name from the owner's own settings.
    limits: String,
    last_id: u64,
    /// The thread and turn that run now.
    turn: Option<(String, String)>,
}

impl Codex {
    pub fn start(program: &Path, tools: &Tools, task: &Task) -> Result<Self, Error> {
        // The sandbox goes by real places, and most people have a link to it.
        let program = program.canonicalize()?;
        let process = Process::start(&program, &[OsStr::new("app-server")], &task.drafts, tools)?;
        let limits = format!("local-app-{:016x}", getrandom::u64().expect("the system gives random numbers"));
        Ok(Self { process, program: program.to_string_lossy().into_owned(), limits, last_id: 0, turn: None })
    }

    pub async fn run(&mut self, task: Task, link: &mut Link) -> Result<bool, Error> {
        let client = json!({ "name": CLIENT_NAME, "version": "0" });
        self.call("initialize", json!({ "clientInfo": client })).await?;
        self.process.send(json!({ "method": "initialized" })).await;

        let servers = self.servers(&task).await?;
        let mut params = json!({
            "cwd": task.drafts,
            "model": task.model,
            // Nobody is asked to let a command out of the sandbox. It just fails.
            "approvalPolicy": "never",
            "config": self.limits(&task, &servers),
        });
        let thread = match &task.conversation {
            Some(id) => {
                params["threadId"] = id.as_str().into();
                self.call("thread/resume", params).await?
            }
            None => self.call("thread/start", params).await?,
        };
        // What counts is what Codex made of it, and the question only goes out when that is no more than this.
        if !self.is_limited(&task, &thread) || !self.servers(&task).await?.iter().all(|name| servers.contains(name)) {
            return Err(Error::TooFree);
        }
        let thread = text(&thread["thread"]["id"]).to_owned();
        link.send(Event::Started(thread.clone()));

        let input = json!([{ "type": "text", "text": task.prompt }]);
        let turn = self.call("turn/start", json!({ "threadId": thread, "input": input })).await?;
        self.turn = Some((thread, text(&turn["turn"]["id"]).into()));
        self.follow(link).await
    }

    /// The names of the MCP servers that Codex would start.
    async fn servers(&mut self, task: &Task) -> Result<Vec<String>, Error> {
        let settings = self.call("config/read", json!({ "cwd": task.drafts })).await?;
        Ok(settings["config"]["mcp_servers"].as_object().into_iter().flat_map(Map::keys).cloned().collect())
    }

    /// Whether these are the limits that this asked for, or narrower ones.
    fn is_limited(&self, task: &Task, thread: &Value) -> bool {
        let sandbox = &thread["sandbox"];
        let drafts = task.drafts.to_string_lossy();
        let writes = sandbox["writableRoots"].as_array().map_or(&[][..], Vec::as_slice);
        thread["approvalPolicy"] == "never"
            && thread["activePermissionProfile"]["id"] == self.limits.as_str()
            && thread["activePermissionProfile"]["extends"].is_null()
            && thread["cwd"] == *drafts
            && sandbox["type"] == "workspaceWrite"
            && sandbox["networkAccess"] == false
            && sandbox["excludeSlashTmp"] == true
            && sandbox["excludeTmpdirEnvVar"] == true
            && writes.iter().all(|folder| *folder == *drafts)
    }

    /// Reads one folder, writes in the other, and nothing else: no network, no web search, no other agents, and none of the
    /// owner's plugins, hooks, MCP servers and programs that hear about every answer, because the sandbox doesn't hold those.
    fn limits(&self, task: &Task, servers: &[String]) -> Value {
        let folders = json!({
            ":root": "deny",
            ":minimal": "read",
            &self.program: "read",
            task.project.to_string_lossy(): "read",
            task.drafts.to_string_lossy(): "write",
        });
        let servers: Map<_, _> = servers.iter().map(|name| (name.clone(), json!({ "enabled": false }))).collect();
        json!({
            "default_permissions": self.limits,
            "permissions": { &self.limits: { "filesystem": folders, "network": { "enabled": false } } },
            "web_search": "disabled",
            "features": { "apps": false, "connectors": false, "plugins": false, "hooks": false, "multi_agent": false },
            "notify": [],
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

    pub async fn close(self) {
        let interrupt = self.turn.map(|(thread, turn)| {
            json!({ "id": 0, "method": "turn/interrupt", "params": { "threadId": thread, "turnId": turn } })
        });
        self.process.close(interrupt).await;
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
