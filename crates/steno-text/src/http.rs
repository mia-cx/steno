//! Reading answers over HTTP.

use std::time::Duration;

use reqwest::{Client, Response};
use serde_json::Value;
use tokio::time::timeout;

use crate::{Error, SILENCE, reply::text};

const CONNECT: Duration = Duration::from_secs(5);

/// A client for other machines.
pub fn remote() -> Result<Client, Error> {
    Ok(Client::builder().connect_timeout(CONNECT).build()?)
}

/// A client for servers on this computer or the owner's network, which a proxy can't reach.
pub fn local() -> Result<Client, Error> {
    Ok(Client::builder().connect_timeout(CONNECT).no_proxy().build()?)
}

/// Passes on a good answer, and says what is wrong with any other.
pub async fn check(response: Response) -> Result<Response, Error> {
    let status = response.status().as_u16();
    if status < 400 {
        return Ok(response);
    }
    let body = timeout(CONNECT, response.json::<Value>()).await;
    Err(refused(status, &body.ok().and_then(Result::ok).unwrap_or_default()["error"]))
}

/// What an error in OpenAI's form means. llama's own errors have the same form.
pub fn refused(status: u16, error: &Value) -> Error {
    if [&error["code"], &error["type"]]
        .iter()
        .any(|kind| ["context_length_exceeded", "exceed_context_size_error"].contains(&text(kind)))
    {
        return Error::TooLong;
    }
    match status {
        401 | 403 => Error::SignIn,
        402 | 429 => Error::Limit,
        404 => Error::NoModel,
        413 => Error::TooLong,
        _ => Error::Refused(status),
    }
}

/// The messages of a stream of server-sent events.
pub struct Events {
    response: Response,
    buffer: Vec<u8>,
}

impl Events {
    pub fn new(response: Response) -> Self {
        Self { response, buffer: Vec::new() }
    }

    /// The next message, or `None` when the server closed the stream.
    pub async fn next(&mut self) -> Result<Option<String>, Error> {
        loop {
            while let Some(end) = self.buffer.iter().position(|byte| *byte == b'\n') {
                let line: Vec<_> = self.buffer.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line);
                if let Some(data) = line.strip_prefix("data:") {
                    return Ok(Some(data.trim().into()));
                }
            }
            match timeout(SILENCE, self.response.chunk()).await.map_err(|_| Error::Silent)?? {
                Some(chunk) => self.buffer.extend_from_slice(&chunk),
                None => return Ok(None),
            }
        }
    }
}
