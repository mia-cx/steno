use std::time::Duration;

use reqwest::Client;
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::{
    CLIENT_NAME, Error, Event, Reply,
    http::{self, Events},
    reply::{Link, Questions, text},
};

const NAME: &str = "T3 Code";
/// The version of MCP that this speaks.
const PROTOCOL: &str = "2025-06-18";
/// How long T3 Code waits for the end of a turn before Steno looks at what was written meanwhile.
const LOOK_EVERY: Duration = Duration::from_secs(5);
const LOOK_AGAIN: Duration = Duration::from_millis(200);
/// Longest wait for one answer of T3 Code itself.
const PATIENCE: Duration = Duration::from_secs(60);
/// How long an agent gets to end after a stop.
const STOPPING: Duration = Duration::from_secs(30);

/// A running T3 Code, through its MCP server.
///
/// It does the work in a thread that the owner can follow there. No mode of T3 Code keeps an agent within one folder,
/// so this is for work that the owner hands over with a click.
#[derive(Clone)]
pub struct T3 {
    client: Client,
    url: String,
    token: String,
}

/// One message to a thread in [`T3`].
pub struct T3Task {
    pub prompt: String,
    pub thread: T3Thread,
}

pub enum T3Thread {
    New {
        title: String,
        /// The id of a [`T3Project`]. Without one, T3 Code makes a scratch folder.
        project: Option<String>,
        /// The project's own default when empty.
        model: Option<T3Model>,
        mode: Mode,
    },
    /// A thread from [`Event::Started`]. It keeps its project, model and mode.
    Continue(String),
}

/// What an agent in T3 Code may do without asking. These are T3 Code's own four permission modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Supervised,
    AcceptEdits,
    Auto,
    FullAccess,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct T3Project {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct T3Model {
    /// Which of the owner's providers in T3 Code runs it.
    pub provider: String,
    pub model: String,
}

impl T3 {
    /// `url` is the address that T3 Code shows under "MCP URL". `token` is what the owner's approval in T3 Code gave;
    /// asking for that approval is up to the caller.
    pub fn new(url: &str, token: &str) -> Result<Self, Error> {
        Ok(Self { client: http::local()?, url: url.into(), token: token.into() })
    }

    pub async fn projects(&self) -> Result<Vec<T3Project>, Error> {
        let session = self.connect().await?;
        let mut projects = Vec::new();
        let mut page = json!({ "limit": 100 });
        loop {
            let found = session.call("t3_project_list", page.clone()).await?;
            projects.extend(
                list(&found["projects"]).map(|project| T3Project {
                    id: text(&project["id"]).into(),
                    title: text(&project["title"]).into(),
                }),
            );
            if found["nextCursor"].is_null() {
                return Ok(projects);
            }
            page["cursor"] = found["nextCursor"].clone();
        }
    }

    /// The models that T3 Code lists by itself: the owner's favourites and the newest.
    pub async fn models(&self) -> Result<Vec<T3Model>, Error> {
        let found = self.connect().await?.call("orchestrator_capabilities", json!({})).await?;
        let models = list(&found["providers"]).flat_map(|provider| {
            list(&provider["models"]).map(|model| T3Model {
                provider: text(&provider["providerInstanceId"]).into(),
                model: text(&model["id"]).into(),
            })
        });
        Ok(models.collect())
    }

    pub fn ask(&self, task: T3Task) -> Reply {
        let t3 = self.clone();
        Reply::start(async move |mut link, mut stop| {
            let result = async {
                // Not cut short by a stop, because then a thread could run that nobody knows of.
                let session = t3.connect().await?;
                let mut turn = session.begin(task).await?;
                link.send(Event::Started(turn.thread.clone()));
                match stop.or(turn.follow(&mut link)).await {
                    Err(Error::Stopped) => match timeout(STOPPING, turn.stop()).await {
                        Ok(Ok(())) => Err(Error::Stopped),
                        _ => Err(Error::MayStillRun),
                    },
                    // Losing sight of the agent doesn't end it.
                    Err(_) if !turn.ended => Err(Error::MayStillRun),
                    result => result,
                }
            };
            let result = result.await;
            (link, result)
        })
    }

    async fn connect(&self) -> Result<Session<'_>, Error> {
        let mut session = Session { t3: self, id: None };
        let client = json!({ "name": CLIENT_NAME, "version": "0" });
        let hello = json!({ "protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": client });
        let response = session.post(json!({ "id": 1, "method": "initialize", "params": hello })).await?;
        session.id = response.headers().get("mcp-session-id").and_then(|id| Some(id.to_str().ok()?.into()));
        // Read to the end, so that the server is ready for the next message.
        response.bytes().await?;
        session.post(json!({ "method": "notifications/initialized" })).await?;
        Ok(session)
    }
}

struct Session<'a> {
    t3: &'a T3,
    id: Option<String>,
}

impl Session<'_> {
    async fn post(&self, mut message: Value) -> Result<reqwest::Response, Error> {
        message["jsonrpc"] = "2.0".into();
        let mut call = self.t3.client.post(&self.t3.url).bearer_auth(&self.t3.token).json(&message).timeout(PATIENCE);
        call = call.header("accept", "application/json, text/event-stream").header("mcp-protocol-version", PROTOCOL);
        if let Some(id) = &self.id {
            call = call.header("mcp-session-id", id);
        }
        http::check(call.send().await?).await
    }

    async fn call(&self, tool: &str, arguments: Value) -> Result<Value, Error> {
        let params = json!({ "name": tool, "arguments": arguments });
        let response = self.post(json!({ "id": 2, "method": "tools/call", "params": params })).await?;
        let streams = response
            .headers()
            .get("content-type")
            .is_some_and(|kind| kind.as_bytes().starts_with(b"text/event-stream"));
        let mut answer = if streams {
            let mut events = Events::new(response);
            loop {
                let event = events.next().await?.ok_or(Error::BrokenOff)?;
                let event: Value = serde_json::from_str(&event).map_err(|_| Error::Garbled)?;
                // The server can send news of its own first.
                if event["id"] == 2 {
                    break event;
                }
            }
        } else {
            response.json().await?
        };
        match answer["result"].take() {
            result if result.is_null() || result["isError"] == true => Err(Error::Failed(NAME)),
            mut result => Ok(result["structuredContent"].take()),
        }
    }

    /// Hands over the message.
    async fn begin(&self, task: T3Task) -> Result<Turn<'_>, Error> {
        let mut position = json!(-1);
        let begun = match task.thread {
            T3Thread::New { title, project, model, mode } => {
                let mut thread = json!({ "title": title, "message": task.prompt, "runtimeMode": mode.name() });
                match project {
                    Some(project) => thread["projectId"] = project.into(),
                    None => thread["scratch"] = true.into(),
                }
                if let Some(T3Model { provider, model }) = model {
                    thread["modelSelection"] = json!({ "instanceId": provider, "model": model });
                }
                self.call("t3_thread_launch", thread).await.map_err(unsure)?
            }
            T3Thread::Continue(thread) => {
                let newest = self.call("t3_thread_read", json!({ "threadId": thread, "limit": 1 })).await?;
                if let Some(newest) = list(&newest["items"]).last() {
                    position = newest["position"].clone();
                }
                let message = json!({ "threadId": thread, "message": task.prompt, "mode": "queue" });
                self.call("t3_thread_send", message).await.map_err(unsure)?
            }
        };
        let thread = text(&begun["threadId"]).into();
        Ok(Turn { session: self, thread, run: begun["runId"].clone(), position, ended: false })
    }
}

/// One turn of an agent in a thread.
struct Turn<'a> {
    session: &'a Session<'a>,
    thread: String,
    run: Value,
    /// The last item that was passed on.
    position: Value,
    /// Whether T3 Code said that it is over.
    ended: bool,
}

impl Turn<'_> {
    async fn follow(&mut self, link: &mut Link) -> Result<bool, Error> {
        let mut questions = Questions::default();
        let mut approval = false;
        loop {
            let status = tokio::select! {
                status = self.wait() => status?,
                answer = link.answered() => {
                    if let Some((request, answers)) = questions.answer(answer) {
                        let answer = json!({ "threadId": self.thread, "action": "respond", "requestId": request, "answers": answers });
                        self.session.call("t3_pending_request", answer).await?;
                    }
                    continue;
                }
            };
            self.ended = has_ended(&status);
            let thread = self.read(link).await?;
            match status.as_str() {
                "completed" => return Ok(false),
                "failed" => return Err(Error::Failed(NAME)),
                _ if self.ended => return Err(Error::Stopped),
                _ => {}
            }

            let waiting: Vec<_> = list(&thread["pendingQuestionRequestIds"]).cloned().collect();
            // The owner can answer in T3 Code too.
            questions.retain(|request| waiting.contains(request));
            for request in &waiting {
                if !questions.has(request) {
                    let read = json!({ "threadId": self.thread, "action": "read", "requestId": request });
                    let asked = self.session.call("t3_pending_request", read).await?;
                    questions.ask(link, request.clone(), &asked["questions"], "id");
                }
            }
            let needs_approval = thread["pendingRequestCount"].as_u64() > Some(waiting.len() as u64);
            if needs_approval && !approval {
                link.send(Event::NeedsApproval);
            }
            approval = needs_approval;
            // A wait can come back at once.
            sleep(LOOK_AGAIN).await;
        }
    }

    /// Waits a while for the end, and returns the status.
    async fn wait(&self) -> Result<String, Error> {
        let wait = json!({ "threadId": self.thread, "runId": self.run, "timeoutMs": LOOK_EVERY.as_millis() as u64 });
        Ok(text(&self.session.call("t3_thread_wait", wait).await?["status"]).into())
    }

    /// Stops the agent, or takes the message back when it still waits its turn. T3 Code answers before that is done, so
    /// this waits for the end itself.
    async fn stop(&self) -> Result<(), Error> {
        loop {
            // Fails when the turn just ended, which the status then tells.
            let turn = json!({ "threadId": self.thread, "runId": self.run });
            let _ = self.session.call("t3_thread_interrupt", turn).await;
            if has_ended(&self.wait().await?) {
                return Ok(());
            }
            sleep(LOOK_AGAIN).await;
        }
    }

    /// Passes on the messages that are finished, in order, and returns the state of the thread.
    async fn read(&mut self, link: &mut Link) -> Result<Value, Error> {
        loop {
            let page = json!({ "threadId": self.thread, "afterPosition": self.position, "limit": 100 });
            let page = self.session.call("t3_thread_read", page).await?;
            for item in list(&page["items"]) {
                if item["type"] == "assistant_message" && item["runId"] == self.run {
                    if !self.ended && item["status"] != "completed" {
                        return Ok(page["thread"].clone());
                    }
                    link.new_message();
                    self.pass_on(item, link).await?;
                }
                self.position = item["position"].clone();
            }
            if page["hasMore"] != true {
                return Ok(page["thread"].clone());
            }
        }
    }

    /// Passes on one message. T3 Code cuts a long one into pages.
    async fn pass_on(&self, item: &Value, link: &mut Link) -> Result<(), Error> {
        link.text(text(&item["text"]));
        let mut offset = item["nextTextOffset"].clone();
        while offset.is_u64() {
            let rest = json!({ "threadId": self.thread, "itemId": item["itemId"], "textOffset": offset });
            let rest = self.session.call("t3_thread_read", rest).await?;
            link.text(text(&rest["items"][0]["text"]));
            offset = rest["items"][0]["nextTextOffset"].clone();
        }
        Ok(())
    }
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Supervised => "approval-required",
            Self::AcceptEdits => "auto-accept-edits",
            Self::Auto => "auto",
            Self::FullAccess => "full-access",
        }
    }
}

fn has_ended(status: &str) -> bool {
    ["completed", "failed", "interrupted", "cancelled", "rolled_back", "idle"].contains(&status)
}

/// Without a clear answer to a message, T3 Code can have started on it all the same.
fn unsure(error: Error) -> Error {
    match error {
        Error::BrokenOff | Error::Silent | Error::Garbled => Error::MayStillRun,
        error => error,
    }
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
