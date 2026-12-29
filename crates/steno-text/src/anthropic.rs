//! Anthropic, through its own SDK.

use anthropic::{
    ApiErrorKind, CallError, Client, ClientBuilder, StreamError,
    types::messages::{JsonOutputFormat, MessageCreateParams, MessageParam, OutputConfig, StopReason},
};

use crate::{Error, Prompt, Request, Role, SILENCE, reply::Link};

/// Doesn't look at the environment, where another program's key or address can be.
pub fn client(url: &str, key: &str) -> Result<Client, Error> {
    let builder = ClientBuilder::new().base_url(url).api_key(key);
    builder.read_timeout(SILENCE).build().map_err(|_| Error::Unreachable)
}

pub async fn ask(client: &Client, model: &str, request: Request, link: &mut Link) -> Result<bool, Error> {
    let Prompt::Chat { system, messages, schema } = request.prompt else { return Err(Error::OnlyChat) };
    let messages = messages.into_iter().map(|message| match message.role {
        Role::User => MessageParam::user(message.text),
        Role::Assistant => MessageParam::assistant(message.text),
    });
    let mut params = MessageCreateParams::new(model, messages.collect::<Vec<_>>(), request.max_tokens.into());
    if !system.is_empty() {
        params = params.system(system);
    }
    if let Some(schema) = schema {
        params = params.output_config(OutputConfig::new().format(JsonOutputFormat::new(schema)));
    }

    let mut stream = client.messages().create_stream(params).accumulate().await?;
    while let Some(event) = stream.try_next().await? {
        if let Some(piece) = event.text_delta() {
            link.text(piece);
        }
    }
    match stream.final_message().await?.stop_reason {
        Some(StopReason::MaxTokens) => Ok(true),
        Some(StopReason::Refusal) => Err(Error::Declined),
        Some(StopReason::ModelContextWindowExceeded) => Err(Error::TooLong),
        Some(StopReason::SchemaEnforcementFailed) => Err(Error::Garbled),
        Some(_) => Ok(false),
        None => Err(Error::BrokenOff),
    }
}

impl From<CallError> for Error {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Api(error) => refused(error.kind(), error.status().as_u16()),
            CallError::Timeout(_) => Self::Silent,
            CallError::Connection(_) => Self::Unreachable,
            _ => Self::Garbled,
        }
    }
}

impl From<StreamError> for Error {
    fn from(error: StreamError) -> Self {
        match error {
            // An error halfway has no status of its own.
            StreamError::Event(error) => refused(error.kind(), 500),
            StreamError::Timeout(_) => Self::Silent,
            StreamError::Connection(_) => Self::BrokenOff,
            _ => Self::Garbled,
        }
    }
}

fn refused(kind: ApiErrorKind, status: u16) -> Error {
    match kind {
        ApiErrorKind::Authentication | ApiErrorKind::PermissionDenied => Error::SignIn,
        ApiErrorKind::RateLimit | ApiErrorKind::PaymentRequired => Error::Limit,
        ApiErrorKind::NotFound => Error::NoModel,
        ApiErrorKind::ContentTooLarge => Error::TooLong,
        _ => Error::Refused(status),
    }
}
