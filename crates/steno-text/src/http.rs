//! Reading answers over HTTP.

use std::{net::IpAddr, time::Duration};

use reqwest::{Client, Response, Url, redirect::Policy};
use serde_json::Value;
use tokio::time::timeout;

use crate::{Error, SILENCE, reply::text};

const CONNECT: Duration = Duration::from_secs(5);

/// A client for downloads.
pub fn remote() -> Result<Client, Error> {
    Ok(Client::builder().connect_timeout(CONNECT).build()?)
}

/// A client for a model on another machine. It stays with the address that it gets: a server that sends it somewhere else would send the text
/// there too.
pub fn service() -> Result<Client, Error> {
    Ok(Client::builder().connect_timeout(CONNECT).redirect(Policy::none()).build()?)
}

/// The same for servers on this computer or the owner's network, which a proxy can't reach.
pub fn local() -> Result<Client, Error> {
    Ok(Client::builder().connect_timeout(CONNECT).no_proxy().redirect(Policy::none()).build()?)
}

/// This address when it can only be on this computer, and nothing for every other one. Text that goes there needs no
/// redaction. A name could lead anywhere, so only `localhost` counts, as the two numbers that it stands for.
pub fn on_this_computer(address: &str) -> Vec<String> {
    let Ok(url) = Url::parse(address) else { return Vec::new() };
    let host = url.host_str().unwrap_or_default();
    let hosts = if host == "localhost" { vec!["127.0.0.1", "[::1]"] } else { vec![host] };
    let is_here = |host: &&str| host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok_and(|host| host.is_loopback());
    let address = |host: &str| {
        let mut url = url.clone();
        url.set_host(Some(host)).ok()?;
        Some(url.as_str().trim_end_matches('/').to_owned())
    };
    hosts.into_iter().filter(is_here).filter_map(address).collect()
}

/// Passes on a good answer, and says what is wrong with any other.
pub async fn check(response: Response) -> Result<Response, Error> {
    let status = response.status().as_u16();
    // Nothing here follows a server that points somewhere else.
    if status < 300 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_loopback_number_is_on_this_computer() {
        for (address, here) in [
            ("http://127.0.0.1:9931", &["http://127.0.0.1:9931"][..]),
            ("http://localhost:8080/", &["http://127.0.0.1:8080", "http://[::1]:8080"]),
            ("http://[::1]:8080", &["http://[::1]:8080"]),
            ("http://127.1:80/x", &["http://127.0.0.1/x"]),
            ("http://192.168.1.20:8080", &[]),
            ("http://localhost.example.com", &[]),
            ("http://127.0.0.1.example.com", &[]),
            ("http://127.0.0.1@example.com", &[]),
            ("http://my-mac.local:8080", &[]),
            ("http://0.0.0.0:8080", &[]),
            ("localhost:8080", &[]),
        ] {
            assert_eq!(on_this_computer(address), here, "{address}");
        }
    }
}
