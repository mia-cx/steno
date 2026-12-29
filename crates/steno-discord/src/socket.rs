//! A WebSocket to Textile that notices when nobody is there any more.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::{RequestBuilder, Response, Upgraded};
use tokio::time::{Instant, Interval, interval};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Bytes, Message as Frame,
        handshake::{client::generate_key, derive_accept_key},
        protocol::Role,
    },
};

use crate::Error;

const PING: Duration = Duration::from_secs(10);
/// After this long without an answer the connection is lost. A shorter gap closes by itself, and nothing is missing then.
const DEAD: Duration = Duration::from_secs(20);

pub struct Socket {
    stream: WebSocketStream<Upgraded>,
    ping: Interval,
    /// When something last came in.
    pub heard: Instant,
}

pub enum Message {
    Text(String),
    Sound(Bytes),
}

/// Why it closed, as one of WebSocket's numbers, or `None` when the connection was lost.
pub type Closed = Option<u16>;

impl Socket {
    pub fn key() -> String {
        generate_key()
    }

    pub fn ask(request: RequestBuilder, key: &str) -> RequestBuilder {
        request
            .header("connection", "upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", key)
    }

    pub async fn open(response: Response, key: &str) -> Result<Self, Error> {
        let accepted = response.headers().get("sec-websocket-accept").map(|accept| accept.as_bytes());
        if accepted != Some(derive_accept_key(key.as_bytes()).as_bytes()) {
            return Err(Error::Garbled);
        }
        let stream = WebSocketStream::from_raw_socket(response.upgrade().await?, Role::Client, None).await;
        Ok(Self { stream, ping: interval(PING), heard: Instant::now() })
    }

    /// The next message. It can be cancelled without losing one.
    pub async fn next(&mut self) -> Result<Message, Closed> {
        loop {
            tokio::select! {
                // What waits already comes first, so a slow app doesn't look like a lost connection.
                biased;
                frame = self.stream.next() => {
                    let Some(Ok(frame)) = frame else { return Err(None) };
                    self.heard = Instant::now();
                    match frame {
                        Frame::Text(text) => return Ok(Message::Text(text.as_str().into())),
                        Frame::Binary(sound) => return Ok(Message::Sound(sound)),
                        Frame::Close(reason) => return Err(reason.map(|reason| reason.code.into())),
                        _ => {}
                    }
                }
                _ = self.ping.tick() => {
                    if self.heard.elapsed() >= DEAD || self.stream.send(Frame::Ping(Bytes::new())).await.is_err() {
                        return Err(None);
                    }
                }
            }
        }
    }

    pub async fn send(&mut self, text: String) -> Result<(), Closed> {
        self.stream.send(Frame::text(text)).await.map_err(|_| None)
    }
}
