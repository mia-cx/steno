//! Claude Code, over the same lines of JSON that Anthropic's own SDK for it uses.

use std::{ffi::OsStr, path::Path};

use serde_json::{Value, json};

use crate::{
    Error, Event, Task, Tools,
    harness::REFUSAL,
    process::Process,
    reply::{Link, Questions, text},
};

pub struct Claude {
    process: Process,
    done: bool,
}

impl Claude {
    pub fn start(program: &Path, tools: &Tools, task: &Task) -> Result<Self, Error> {
        // Two slashes make it a path from the root. This rule covers every tool that writes files.
        let drafts = format!("Edit(/{}/**)", task.drafts.display());
        let mut args: Vec<&OsStr> = [
            "--output-format=stream-json",
            "--input-format=stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool=stdio",
            // No commands, no web, none of the owner's own settings, and files only in the two folders.
            "--restricted",
            "--strict-mcp-config",
            "--tools=Read,Glob,Grep,Write,Edit,AskUserQuestion",
            "--allowedTools",
            &drafts,
            "--add-dir",
        ]
        .map(OsStr::new)
        .into();
        args.push(task.drafts.as_os_str());
        for (option, value) in [("--model", &task.model), ("--resume", &task.conversation)] {
            if let Some(value) = value {
                args.extend([OsStr::new(option), OsStr::new(value)]);
            }
        }
        Ok(Self { process: Process::start(program, &args, &task.project, tools)?, done: false })
    }

    pub async fn run(&mut self, task: Task, link: &mut Link) -> Result<bool, Error> {
        let message = json!({ "role": "user", "content": task.prompt });
        self.process.send(json!({ "type": "user", "message": message, "parent_tool_use_id": null })).await;

        let mut questions = Questions::default();
        let mut started = false;
        let mut failure = None;
        loop {
            let message = tokio::select! {
                message = self.process.receive(!questions.is_empty()) => message?,
                answer = link.answered() => {
                    if let Some((request, answers)) = questions.answer(answer) {
                        let mut input = request["request"]["input"].clone();
                        input["answers"] = answers.into();
                        self.respond(&request, json!({ "behavior": "allow", "updatedInput": input })).await;
                    }
                    continue;
                }
            };
            match text(&message["type"]) {
                "system" if message["subtype"] == "init" && !started => {
                    started = true;
                    link.send(Event::Started(text(&message["session_id"]).into()));
                }
                "stream_event" => {
                    let event = &message["event"];
                    if event["content_block"]["type"] == "text" {
                        link.new_message();
                    }
                    link.text(text(&event["delta"]["text"]));
                }
                "assistant" if message["error"].is_string() => failure = Some(failed(text(&message["error"]))),
                "control_request" if message["request"]["subtype"] == "can_use_tool" => {
                    if message["request"]["tool_name"] == "AskUserQuestion" {
                        let asked = message["request"]["input"]["questions"].clone();
                        questions.ask(link, message, &asked, "question");
                    } else {
                        self.respond(&message, json!({ "behavior": "deny", "message": REFUSAL })).await;
                    }
                }
                // Claude Code took a question back.
                "control_cancel_request" => questions.retain(|request| request["request_id"] != message["request_id"]),
                "result" => {
                    self.done = true;
                    return match message["is_error"].as_bool() {
                        Some(false) => Ok(message["stop_reason"] == "max_tokens"),
                        _ => Err(failure.unwrap_or(failed(""))),
                    };
                }
                _ => {}
            }
        }
    }

    async fn respond(&mut self, request: &Value, response: Value) {
        let response = json!({ "subtype": "success", "request_id": request["request_id"], "response": response });
        self.process.send(json!({ "type": "control_response", "response": response })).await;
    }

    pub async fn close(mut self) {
        if !self.done {
            let request = json!({ "subtype": "interrupt" });
            let _ =
                self.process.send(json!({ "type": "control_request", "request_id": "stop", "request": request })).await;
        }
        self.process.close().await;
    }
}

fn failed(kind: &str) -> Error {
    match kind {
        "authentication_failed" | "oauth_org_not_allowed" | "cloud_credential_error" => Error::SignIn,
        "rate_limit" | "billing_error" => Error::Limit,
        "model_not_found" => Error::NoModel,
        _ => Error::Failed("Claude Code"),
    }
}
