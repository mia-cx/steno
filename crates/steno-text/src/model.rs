use std::sync::Arc;

use serde_json::Value;

use crate::{Error, Reply, anthropic, llama, openai};

/// Where Anthropic answers.
pub const ANTHROPIC: &str = "https://api.anthropic.com";

/// A model that writes text. Clones share it. A llama server that Steno started stops with the last clone.
#[derive(Clone)]
pub struct Model(Arc<Kind>);

enum Kind {
    Anthropic(::anthropic::Client, String),
    OpenAi(openai::Server),
    Llama(Box<llama::Server>),
}

pub struct Request {
    pub prompt: Prompt,
    /// The longest answer, in tokens. A model that thinks first uses them for that too.
    pub max_tokens: u32,
}

pub enum Prompt {
    /// Goes on where the text stops, for Tab. Uses the Adapter if the model was opened with one.
    Continue(String),
    /// Answers a conversation, with the unchanged model.
    Chat {
        system: String,
        messages: Vec<Message>,
        /// A JSON schema that the answer has to follow. Cloud models want `additionalProperties: false` and every
        /// property under `required`.
        schema: Option<Value>,
    },
}

pub struct Message {
    pub role: Role,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

impl Model {
    /// A model at Anthropic. `url` is [`ANTHROPIC`], or a gateway in front of it.
    pub fn anthropic(url: &str, key: &str, model: &str) -> Result<Self, Error> {
        Ok(Self(Arc::new(Kind::Anthropic(anthropic::client(url, key)?, model.into()))))
    }

    /// A model behind OpenAI's protocol. `url` goes up to and including the version: `https://api.openai.com/v1`.
    pub fn openai(url: &str, key: Option<&str>, model: &str) -> Result<Self, Error> {
        Ok(Self(Arc::new(Kind::OpenAi(openai::Server::new(url, key, model)?))))
    }

    pub(crate) fn from_llama(server: llama::Server) -> Self {
        Self(Arc::new(Kind::Llama(Box::new(server))))
    }

    pub fn ask(&self, request: Request) -> Reply {
        let model = self.0.clone();
        Reply::start(async move |mut link, mut stop| {
            let result = match &*model {
                Kind::Anthropic(client, name) => stop.or(anthropic::ask(client, name, request, &mut link)).await,
                Kind::OpenAi(server) => stop.or(server.ask(request, None, &mut link)).await,
                Kind::Llama(server) => stop.or(server.ask(request, &mut link)).await,
            };
            (link, result)
        })
    }
}
