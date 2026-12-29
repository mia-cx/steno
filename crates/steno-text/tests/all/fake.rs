use std::{
    fs,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::{Value, json};
use steno_text::{Answer, Error, Event, Message, Prompt, Reply, Request, Role, Tools};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Notify,
    time::{sleep, timeout},
};

/// A request that a fake server got.
#[derive(Clone)]
pub struct Seen {
    pub path: String,
    pub head: String,
    pub body: Value,
}

/// What a fake server says back.
pub struct Response {
    pub status: u16,
    pub kind: &'static str,
    pub text: String,
    /// Says nothing more after `text`, but keeps the connection open.
    pub stalls: bool,
}

pub fn json(status: u16, body: Value) -> Response {
    Response { status, kind: "application/json", text: body.to_string(), stalls: false }
}

/// Server-sent events, each with its name, as Anthropic wants. Others ignore the name.
pub fn events(events: &[Value]) -> Response {
    let name = |event: &Value| event["type"].as_str().unwrap_or("message").to_owned();
    let text = events.iter().map(|event| format!("event: {}\ndata: {event}\n\n", name(event))).collect();
    Response { status: 200, kind: "text/event-stream", text, stalls: false }
}

pub struct Server {
    pub url: String,
    pub seen: Arc<Mutex<Vec<Seen>>>,
    /// Rings when a client leaves a stalled answer.
    pub left: Arc<Notify>,
}

impl Server {
    pub fn last(&self) -> Seen {
        self.seen.lock().unwrap().last().unwrap().clone()
    }

    pub fn paths(&self) -> Vec<String> {
        self.seen.lock().unwrap().iter().map(|seen| seen.path.clone()).collect()
    }
}

pub async fn serve(answer: impl Fn(&Seen) -> Response + Send + Sync + 'static) -> Server {
    serve_at(TcpListener::bind("127.0.0.1:0").await.unwrap(), answer)
}

pub fn serve_at(listener: TcpListener, answer: impl Fn(&Seen) -> Response + Send + Sync + 'static) -> Server {
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (seen, left, answer) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Notify::new()), Arc::new(answer));
    let server = Server { url, seen: seen.clone(), left: left.clone() };
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (seen, left, answer) = (seen.clone(), left.clone(), answer.clone());
            tokio::spawn(async move {
                let Some(request) = read(&mut socket).await else { return };
                let Response { status, kind, text, stalls } = answer(&request);
                seen.lock().unwrap().push(request);
                let head = format!("HTTP/1.1 {status} -\r\ncontent-type: {kind}\r\nconnection: close\r\n\r\n{text}");
                let _ = socket.write_all(head.as_bytes()).await;
                if stalls {
                    let _ = socket.read(&mut [0]).await;
                    left.notify_one();
                }
            });
        }
    });
    server
}

async fn read(socket: &mut TcpStream) -> Option<Seen> {
    let mut bytes = Vec::new();
    let end = loop {
        if let Some(end) = bytes.windows(4).position(|four| four == b"\r\n\r\n") {
            break end + 4;
        }
        if socket.read_buf(&mut bytes).await.ok()? == 0 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..end]).to_lowercase();
    let length = head.split("content-length: ").nth(1).and_then(|rest| rest.lines().next()?.parse().ok()).unwrap_or(0);
    while bytes.len() < end + length {
        socket.read_buf(&mut bytes).await.ok()?;
    }
    let path = head.split(' ').nth(1)?.to_owned();
    Some(Seen { path, head, body: serde_json::from_slice(&bytes[end..]).unwrap_or_default() })
}

pub fn chat(text: &str) -> Request {
    let messages = vec![Message { role: Role::User, text: text.into() }];
    Request { prompt: Prompt::Chat { system: "Be brief.".into(), messages, schema: None }, max_tokens: 100 }
}

/// Puts a shell script in `folder` that plays a command line tool.
pub fn script(folder: &Path, name: &str, script: &str) -> Tools {
    let text = folder.join(format!("{name}.txt"));
    fs::write(&text, format!("#!/bin/sh\ncd '{}'\n{script}", folder.display())).unwrap();
    // Another program makes the script. Were it open here for writing, a test that starts a process at that moment
    // would pass that on, and the script couldn't start.
    let made = Command::new("install").args(["-m", "755"]).arg(text).arg(folder.join(name)).status();
    assert!(made.unwrap().success());
    Tools::new(format!("{}:/usr/bin:/bin", folder.display()))
}

/// This test program again, to play a part in another process.
pub fn play(part: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--ignored", "--exact", "--nocapture", part]);
    command
}

/// The next event that isn't text, and all text before it.
pub async fn skip_text(reply: &mut Reply) -> (String, Event) {
    let mut text = String::new();
    loop {
        match soon(reply.next()).await.expect("the reply has ended") {
            Event::Text(piece) => text.push_str(&piece),
            event => return (text, event),
        }
    }
}

pub async fn failure(reply: Reply) -> Error {
    match soon(reply.finish()).await {
        Ok(Answer { text, .. }) => panic!("expected an error and got {text:?}"),
        Err(error) => error,
    }
}

/// Everything here takes milliseconds, so a test that hangs says so soon.
pub async fn soon<T>(work: impl Future<Output = T>) -> T {
    timeout(Duration::from_secs(20), work).await.expect("took too long")
}

/// Waits until the process whose number is in `file` is gone.
pub async fn gone(file: &Path) {
    let id = soon(async {
        loop {
            match fs::read_to_string(file).unwrap_or_default().trim() {
                "" => sleep(Duration::from_millis(10)).await,
                id => return id.to_owned(),
            }
        }
    });
    let id = id.await;
    soon(async {
        while runs(&id) {
            sleep(Duration::from_millis(10)).await
        }
    })
    .await;
}

pub fn runs(id: &str) -> bool {
    let state = Command::new("ps").args(["-o", "state=", "-p", id]).output().unwrap().stdout;
    // A zombie has ended, and only waits for its parent to notice.
    !state.is_empty() && !state.starts_with(b"Z")
}

/// One step of an answer in OpenAI's form.
pub fn delta(text: &str) -> Value {
    json!({ "choices": [{ "delta": { "content": text }, "finish_reason": null }] })
}

pub fn finish(reason: &str) -> Value {
    json!({ "choices": [{ "delta": {}, "finish_reason": reason }] })
}
