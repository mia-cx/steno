//! Everything that speaks OpenAI's protocol, llama servers included.

use reqwest::Client;
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::{
    Error, Prompt, Request, Role, SILENCE,
    http::{self, Events},
    reply::{Link, text},
};

pub struct Server {
    client: Client,
    url: String,
    key: Option<String>,
    model: String,
}

impl Server {
    pub fn new(url: &str, key: Option<&str>, model: &str) -> Result<Self, Error> {
        // A proxy would get the key in the open, because nothing on this computer needs `https`.
        let client = if http::on_this_computer(url).is_empty() { http::service() } else { http::local() };
        Ok(Self::with(client?, url, key, model))
    }

    pub fn with(client: Client, url: &str, key: Option<&str>, model: &str) -> Self {
        Self { client, url: url.trim_end_matches('/').into(), key: key.map(Into::into), model: model.into() }
    }

    /// `extra` holds fields that only this kind of server knows.
    pub async fn ask(&self, request: Request, extra: Option<Value>, link: &mut Link) -> Result<bool, Error> {
        let (path, mut body) = match request.prompt {
            Prompt::Continue(prompt) => {
                ("completions", json!({ "prompt": prompt, "max_tokens": request.max_tokens, "temperature": 0 }))
            }
            Prompt::Chat { system, messages, schema } => {
                let system = (!system.is_empty()).then(|| json!({ "role": "system", "content": system }));
                let messages = messages.into_iter().map(|message| match message.role {
                    Role::User => json!({ "role": "user", "content": message.text }),
                    Role::Assistant => json!({ "role": "assistant", "content": message.text }),
                });
                let messages: Vec<_> = system.into_iter().chain(messages).collect();
                // Not `max_tokens`, which OpenAI's newer models refuse. Old releases of Ollama only know that one.
                let mut body = json!({ "messages": messages, "max_completion_tokens": request.max_tokens });
                if let Some(schema) = schema {
                    let format = json!({ "name": "answer", "strict": true, "schema": schema });
                    body["response_format"] = json!({ "type": "json_schema", "json_schema": format });
                }
                ("chat/completions", body)
            }
        };
        body["model"] = self.model.as_str().into();
        body["stream"] = true.into();
        if let (Some(body), Some(Value::Object(extra))) = (body.as_object_mut(), extra) {
            body.extend(extra);
        }

        let mut call = self.client.post(format!("{}/{path}", self.url)).json(&body);
        if let Some(key) = &self.key {
            call = call.bearer_auth(key);
        }
        let response = timeout(SILENCE, call.send()).await.map_err(|_| Error::Silent)??;
        let mut events = Events::new(http::check(response).await?);
        while let Some(event) = events.next().await? {
            if event == "[DONE]" {
                break;
            }
            let event: Value = serde_json::from_str(&event).map_err(|_| Error::Garbled)?;
            if !event["error"].is_null() {
                let status = event["error"]["code"].as_u64().and_then(|code| code.try_into().ok());
                return Err(http::refused(status.unwrap_or(500), &event["error"]));
            }
            let choice = &event["choices"][0];
            link.text(text(&choice["text"]));
            link.text(text(&choice["delta"]["content"]));
            if !text(&choice["delta"]["refusal"]).is_empty() {
                return Err(Error::Declined);
            }
            match choice["finish_reason"].as_str() {
                Some("length") => return Ok(true),
                Some("content_filter") => return Err(Error::Declined),
                Some(_) => return Ok(false),
                None => {}
            }
        }
        Err(Error::BrokenOff)
    }
}
