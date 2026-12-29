//! Signing in at Textile: OAuth in the browser, which comes back to a port on this computer.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Client, RequestBuilder, Url, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

use crate::Error;

const CONNECT: Duration = Duration::from_secs(5);
/// Textile itself waits up to 15 seconds for Discord.
pub const ANSWER: Duration = Duration::from_secs(30);
/// Textile forgets a sign-in after this long.
const SIGN_IN: Duration = Duration::from_secs(600);
/// A browser opens connections that it never uses, so none gets long to say something.
const ASK: Duration = Duration::from_secs(1);
const LONGEST_REQUEST: usize = 16 * 1024;

/// The owner's sign-in at Textile. It is secret, so keep it in the system's password store.
#[derive(Clone, Serialize, Deserialize)]
pub struct Login {
    pub(crate) server: String,
    pub(crate) client_id: String,
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    /// In seconds since 1970.
    pub(crate) expires_at: u64,
}

/// Lets Steno through Cloudflare Access, which stands before Textile's staging. The public Textile needs none.
#[derive(Clone, Serialize, Deserialize)]
pub struct Access {
    pub client_id: String,
    pub client_secret: String,
}

impl Access {
    pub(crate) fn add(access: Option<&Self>, request: RequestBuilder) -> RequestBuilder {
        match access {
            Some(Self { client_id, client_secret }) => {
                request.header("cf-access-client-id", client_id).header("cf-access-client-secret", client_secret)
            }
            None => request,
        }
    }
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

/// A sign-in that waits for the owner.
pub struct SignIn {
    url: String,
    server: Url,
    access: Option<Access>,
    client_id: String,
    redirect: String,
    state: String,
    verifier: String,
    listener: TcpListener,
}

impl SignIn {
    /// Starts signing in at a Textile, such as `https://textile.cx`. Then open [`url`](Self::url) in the owner's browser.
    pub async fn start(server: &str, access: Option<Access>) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct Registered {
            client_id: String,
        }
        let server = address(server)?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let redirect = format!("http://127.0.0.1:{}/callback", listener.local_addr()?.port());
        let registration = json!({
            "client_name": "Steno",
            "redirect_uris": [redirect],
            "token_endpoint_auth_method": "none",
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
        });
        let request = client()?.post(at(&server, "/register")).json(&registration).timeout(ANSWER);
        let response = Access::add(access.as_ref(), request).send().await?;
        if !response.status().is_success() {
            return Err(Error::Unavailable(response.status().as_u16()));
        }
        let Registered { client_id } = response.json().await?;
        let (state, verifier) = (random(), random());
        let mut url = at(&server, "/authorize");
        url.query_pairs_mut().extend_pairs([
            ("client_id", client_id.as_str()),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("code_challenge_method", "S256"),
            ("code_challenge", &URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier))),
            ("scope", "mcp"),
            ("resource", at(&server, "/mcp").as_str()),
            ("state", &state),
        ]);
        Ok(Self { url: url.into(), server, access, client_id, redirect, state, verifier, listener })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Waits until the owner is done in the browser. Drop it to cancel.
    pub async fn finish(&self) -> Result<Login, Error> {
        let code = timeout(SIGN_IN, self.code()).await.map_err(|_| Error::Cancelled)??;
        let resource = at(&self.server, "/mcp");
        let form = [
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &self.verifier),
            ("client_id", &self.client_id),
            ("redirect_uri", &self.redirect),
            ("resource", resource.as_str()),
        ];
        let tokens = tokens(&client()?, &self.server, self.access.as_ref(), &form).await?;
        Ok(Login::new(self.server.to_string(), self.client_id.clone(), tokens))
    }

    /// The code that the browser brings back.
    async fn code(&self) -> Result<String, Error> {
        loop {
            let (mut browser, _) = self.listener.accept().await?;
            let Ok(Some(url)) = timeout(ASK, asked(&mut browser)).await else { continue };
            let find = |name| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
            let is_ours = url.path() == "/callback"
                && find("state").as_ref() == Some(&self.state)
                && find("iss") == Some(self.server.origin().ascii_serialization());
            let (status, text, result) = match (is_ours, find("code"), find("error")) {
                (true, Some(code), None) => ("200 OK", "You are signed in. Go back to Steno.", Some(Ok(code))),
                (true, _, Some(error)) if error == "access_denied" => {
                    ("200 OK", "Steno was not signed in. Go back to Steno.", Some(Err(Error::Cancelled)))
                }
                (true, _, Some(_)) => {
                    ("200 OK", "Textile could not sign you in. Go back to Steno.", Some(Err(Error::Unavailable(503))))
                }
                _ => ("404 Not Found", "This page belongs to a sign-in in Steno.", None),
            };
            let answer = format!(
                "HTTP/1.1 {status}\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: {}\r\n\
                cache-control: no-store\r\nreferrer-policy: no-referrer\r\nconnection: close\r\n\r\n{text}",
                text.len()
            );
            // The sign-in goes on when the browser is gone already.
            let _ = browser.write_all(answer.as_bytes()).await;
            if let Some(result) = result {
                return result;
            }
        }
    }
}

impl Login {
    fn new(server: String, client_id: String, tokens: Tokens) -> Self {
        let Tokens { access_token, refresh_token, expires_in } = tokens;
        Self { server, client_id, access_token, refresh_token, expires_at: now() + expires_in }
    }

    /// Whether it ends within a day.
    pub(crate) fn ends_soon(&self) -> bool {
        self.expires_at < now() + 24 * 60 * 60
    }

    /// A new login in place of this one, which stops working.
    pub(crate) async fn refresh(&self, client: &Client, access: Option<&Access>) -> Result<Self, Error> {
        let server = address(&self.server)?;
        let resource = at(&server, "/mcp");
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", self.refresh_token.as_str()),
            ("client_id", &self.client_id),
            ("resource", resource.as_str()),
        ];
        let tokens = tokens(client, &server, access, &form).await?;
        Ok(Self::new(self.server.clone(), self.client_id.clone(), tokens))
    }
}

async fn tokens(
    client: &Client,
    server: &Url,
    access: Option<&Access>,
    form: &[(&str, &str)],
) -> Result<Tokens, Error> {
    let request = client.post(at(server, "/token")).form(form).timeout(ANSWER);
    let response = Access::add(access, request).send().await?;
    match response.status().as_u16() {
        200 => Ok(response.json().await?),
        400 | 401 => Err(Error::SignIn),
        status => Err(Error::Unavailable(status)),
    }
}

/// Never follows a redirect, because that would carry the login and the bot's token to another place. WebSockets need
/// HTTP/1.
pub fn client() -> Result<Client, Error> {
    Ok(Client::builder().connect_timeout(CONNECT).redirect(Policy::none()).http1_only().build()?)
}

/// Checks the address of a Textile. Without encryption it can only be on this computer.
pub fn address(server: &str) -> Result<Url, Error> {
    let url = Url::parse(server).map_err(|_| Error::Insecure)?;
    let is_here = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
    if url.scheme() == "https" || url.scheme() == "http" && is_here { Ok(url) } else { Err(Error::Insecure) }
}

/// This path at a Textile.
pub fn at(server: &Url, path: &str) -> Url {
    let mut url = server.clone();
    url.set_path(path);
    url
}

/// The address that a browser asks for.
async fn asked(browser: &mut TcpStream) -> Option<Url> {
    let mut request = Vec::new();
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        if request.len() > LONGEST_REQUEST || browser.read_buf(&mut request).await.ok()? == 0 {
            return None;
        }
    }
    let request = String::from_utf8(request).ok()?;
    let path = request.strip_prefix("GET ")?.split(' ').next()?;
    Url::parse("http://127.0.0.1").ok()?.join(path).ok()
}

fn random() -> String {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).expect("the system gives random numbers");
    URL_SAFE_NO_PAD.encode(bytes)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
