//! What Steno asks of Textile. Every call is one of the tools that Textile has for agents.

use std::sync::Arc;

use reqwest::{Client, RequestBuilder, Response, Url, header::HeaderValue};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, OnceCell},
    time::{Instant, timeout},
};

use crate::{
    Access, Commands, Error, Id, Login, Notice, Recording,
    sign_in::{ANSWER, address, at, client},
    socket::{Message, Socket},
};

/// The name under which Steno only asks who is signed in. Under its own it would replace the one that hears commands.
const ASKING: &str = "steno-asking";
const PROTOCOL: &str = "2025-06-18";
/// The type of an ordinary voice channel.
const VOICE: u64 = 2;
/// View channels, send messages, connect and speak. Textile only listens as a bot that may speak.
const PERMISSIONS: &str = "3148800";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Server {
    pub id: Id,
    pub name: String,
}

/// Where a voice channel is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Place {
    pub server: Id,
    pub channel: Id,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub place: Place,
    pub name: String,
}

/// Somebody in the channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// The key of their Source.
    pub id: Id,
    /// What this server calls them, or `None` when Discord didn't say.
    pub name: Option<String>,
    /// Whether it is the one who signed in to Textile. Their microphone would give the same words a second time.
    pub is_owner: bool,
    /// Another bot, such as one that plays music.
    pub is_bot: bool,
}

type Save = Arc<dyn Fn(&Login) + Send + Sync>;

/// The owner's bot at Textile.
pub struct Textile {
    client: Client,
    server: Url,
    login: Arc<Mutex<Login>>,
    bot_token: String,
    access: Option<Access>,
    save: Save,
    owner: OnceCell<Id>,
}

impl Textile {
    /// `save` keeps a new login in place of the old one, which stops working at that moment. When it isn't saved, the
    /// owner has to sign in again the next time that Steno starts.
    pub fn new(
        login: Login,
        bot_token: String,
        access: Option<Access>,
        save: impl Fn(&Login) + Send + Sync + 'static,
    ) -> Result<Arc<Self>, Error> {
        let (client, server) = (client()?, address(&login.server)?);
        Ok(Arc::new(Self {
            client,
            server,
            login: Arc::new(login.into()),
            bot_token,
            access,
            save: Arc::new(save),
            owner: OnceCell::new(),
        }))
    }

    /// The page where the owner adds the bot to a server.
    pub async fn invitation(&self) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct Bot {
            id: Id,
        }
        let Bot { id } = self.read("get_my_user", json!({}), json!({})).await?;
        Ok(format!("https://discord.com/oauth2/authorize?client_id={}&scope=bot&permissions={PERMISSIONS}", id.0))
    }

    /// The servers that the bot is in.
    pub async fn servers(&self) -> Result<Vec<Server>, Error> {
        self.read("list_my_guilds", json!({}), json!({})).await
    }

    /// The voice channels of a server, in the order that Discord shows them.
    pub async fn channels(&self, server: Id) -> Result<Vec<Channel>, Error> {
        #[derive(Deserialize)]
        struct Found {
            id: Id,
            name: Option<String>,
            r#type: u64,
            position: Option<i64>,
        }
        let mut found: Vec<Found> = self.read("list_guild_channels", json!({ "guild_id": server }), json!({})).await?;
        found.retain(|channel| channel.r#type == VOICE);
        found.sort_by_key(|channel| (channel.position, channel.id));
        let channel =
            |Found { id, name, .. }| Channel { place: Place { server, channel: id }, name: name.unwrap_or_default() };
        Ok(found.into_iter().map(channel).collect())
    }

    /// The voice channel of this server that somebody is in now.
    pub async fn channel_of(&self, server: Id, person: Id) -> Result<Option<Channel>, Error> {
        let path = json!({ "guild_id": server, "user_id": person });
        let Some(channel) = self.voice_state("get_voice_state", path).await? else { return Ok(None) };
        Ok(self.channels(server).await?.into_iter().find(|found| found.place.channel == channel))
    }

    /// The voice channel of this server that the bot is in now.
    pub(crate) async fn bot_channel(&self, server: Id) -> Result<Option<Id>, Error> {
        self.voice_state("get_self_voice_state", json!({ "guild_id": server })).await
    }

    async fn voice_state(&self, operation: &str, path: Value) -> Result<Option<Id>, Error> {
        #[derive(Deserialize)]
        struct State {
            channel_id: Option<Id>,
        }
        match self.read::<State>(operation, path, json!({})).await {
            Ok(state) => Ok(state.channel_id),
            Err(Error::Refused { status: Some(404), .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn person(&self, server: Id, id: Id, owner: Id) -> Result<Person, Error> {
        #[derive(Deserialize)]
        struct Member {
            nick: Option<String>,
            user: User,
        }
        #[derive(Deserialize)]
        struct User {
            username: String,
            global_name: Option<String>,
            #[serde(default)]
            bot: bool,
        }
        let path = json!({ "guild_id": server, "user_id": id });
        let Member { nick, user } = self.read("get_guild_member", path, json!({})).await?;
        let name = nick.or(user.global_name).unwrap_or(user.username);
        Ok(Person { id, name: Some(name), is_owner: id == owner, is_bot: user.bot })
    }

    /// Hears `/steno join` and `/steno leave`. One Steno at a time gets them: the last one that asked.
    pub fn commands(self: &Arc<Self>) -> Commands {
        Commands::start(self.clone())
    }

    /// Joins a voice channel, posts the notice there, and only then listens. `began` is when the Call began, from which
    /// every moment counts. Let this run to its end, because the bot can be in the channel already.
    pub async fn record(self: &Arc<Self>, place: Place, notice: &Notice, began: Instant) -> Result<Recording, Error> {
        let owner = *self.owner.get_or_try_init(|| async { self.agent(ASKING).await.map(|(_, owner)| owner) }).await?;
        match self.enter(place, Some(notice)).await {
            Ok(socket) => Ok(Recording::start(self.clone(), place, owner, began, socket)),
            Err(error) => {
                // The first error says more than this one.
                let _ = self.leave(place.server).await;
                Err(error)
            }
        }
    }

    /// Posts a new notice in a channel that is being recorded, when something in it changes. Do this before the change, and
    /// leave things as they are when it fails: nothing may go to a cloud model that people don't know about.
    pub async fn tell(&self, place: Place, notice: &Notice) -> Result<(), Error> {
        let body = json!({ "content": notice.text(), "allowed_mentions": { "parse": [] } });
        let message = json!({ "operationId": "create_message", "path": { "channel_id": place.channel }, "body": body });
        self.call::<Value>("discord_api_write", message).await.map(|_| ())
    }

    /// Brings the bot into the channel and listens. Everything that can fail comes before the notice, so that the channel
    /// rarely reads about a recording that doesn't start.
    pub(crate) async fn enter(&self, place: Place, notice: Option<&Notice>) -> Result<Socket, Error> {
        #[derive(Deserialize)]
        struct Joined {
            receiving: bool,
            reason: Option<String>,
        }
        let join = |receive: bool| {
            let input = json!({ "guildId": place.server, "channelId": place.channel, "receive": receive });
            self.call::<Joined>("discord_voice_join", input)
        };
        join(false).await?;
        let socket = self.listen(place.server).await?;
        if let Some(notice) = notice {
            self.tell(place, notice).await?;
        }
        match join(true).await? {
            Joined { receiving: true, .. } => Ok(socket),
            Joined { reason, .. } => Err(Error::NotListening(reason.unwrap_or_default())),
        }
    }

    /// Opens the socket with everybody's sound, for the channel that the bot is in. Only one can be open per server.
    pub(crate) async fn listen(&self, server: Id) -> Result<Socket, Error> {
        let mut url = at(&self.server, "/voice");
        url.query_pairs_mut().append_pair("guild_id", &String::from(server)).append_pair("codec", "opus-rtp");
        self.open(url).await
    }

    /// Connects as an agent, which the bot can reach by this name. Textile says first who is signed in.
    pub(crate) async fn agent(&self, name: &str) -> Result<(Socket, Id), Error> {
        #[derive(Deserialize)]
        struct Hello {
            ready: Ready,
        }
        #[derive(Deserialize)]
        struct Ready {
            #[serde(rename = "userId")]
            owner: Id,
        }
        let mut socket = self.open(at(&self.server, &format!("/agents/{name}"))).await?;
        let Ok(Ok(Message::Text(hello))) = timeout(ANSWER, socket.next()).await else {
            return Err(Error::Unreachable);
        };
        let Hello { ready } = serde_json::from_str(&hello).map_err(|_| Error::Garbled)?;
        Ok((socket, ready.owner))
    }

    async fn open(&self, url: Url) -> Result<Socket, Error> {
        let open = async {
            let key = Socket::key();
            let response = self.send(|client| Socket::ask(client.get(url.clone()), &key)).await?;
            match response.status().as_u16() {
                101 => Socket::open(response, &key).await,
                400 => Err(Error::OldTextile),
                409 => Err(Error::NotInChannel),
                status => Err(Error::Unavailable(status)),
            }
        };
        timeout(ANSWER, open).await.map_err(|_| Error::Unreachable)?
    }

    /// Takes the bot out of the server's voice channel. Also for a recording that a crash cut off, since the bot stays.
    pub async fn leave(&self, server: Id) -> Result<(), Error> {
        self.call::<Value>("discord_voice_leave", json!({ "guildId": server })).await.map(|_| ())
    }

    async fn read<T: DeserializeOwned>(&self, operation: &str, path: Value, query: Value) -> Result<T, Error> {
        self.call("discord_api_read", json!({ "operationId": operation, "path": path, "query": query })).await
    }

    /// Calls one of Textile's tools.
    async fn call<T: DeserializeOwned>(&self, tool: &str, input: Value) -> Result<T, Error> {
        let message = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": tool, "arguments": input },
        });
        let ask = |client: &Client| {
            client
                .post(at(&self.server, "/mcp"))
                .header("accept", "application/json, text/event-stream")
                .header("mcp-protocol-version", PROTOCOL)
                .json(&message)
                .timeout(ANSWER)
        };
        let response = self.send(ask).await?;
        if !response.status().is_success() {
            return Err(Error::Unavailable(response.status().as_u16()));
        }
        let text = response.text().await?;
        // The answer comes as it is, or as the last event of a stream that has ended already.
        let text = text.lines().rev().find_map(|line| line.strip_prefix("data:")).unwrap_or(&text);
        let mut answer: Value = serde_json::from_str(text).map_err(|_| Error::Garbled)?;
        let mut result = answer["result"]["structuredContent"].take();
        if result["ok"] == true {
            return serde_json::from_value(result["data"].take()).map_err(|_| Error::Garbled);
        }
        let error = &result["error"];
        let message = error["message"].as_str().or(answer["error"]["message"].as_str()).ok_or(Error::Garbled)?;
        let status = error["httpStatus"].as_u64().and_then(|status| status.try_into().ok());
        Err(Error::Refused { status, message: message.into() })
    }

    /// Asks as the owner and their bot. A login that Textile doesn't take any more is replaced once.
    async fn send(&self, ask: impl Fn(&Client) -> RequestBuilder) -> Result<Response, Error> {
        let mut token = self.token(None).await?;
        for is_last in [false, true] {
            let mut bot_token = HeaderValue::from_str(&self.bot_token).map_err(|_| Error::BotToken)?;
            bot_token.set_sensitive(true);
            let request = ask(&self.client).bearer_auth(&token).header("x-discord-bot-token", bot_token);
            let response = Access::add(self.access.as_ref(), request).send().await?;
            match response.status().as_u16() {
                401 if is_last => break,
                401 => token = self.token(Some(&token)).await?,
                403 => {
                    let error: Value = response.json().await.unwrap_or_default();
                    return Err(if error["error"] == "access_denied" { Error::NotAllowed } else { Error::BotToken });
                }
                _ => return Ok(response),
            }
        }
        Err(Error::SignIn)
    }

    /// A token that works, and not the one that was `refused`. Others wait meanwhile, because a login can be replaced only
    /// once.
    async fn token(&self, refused: Option<&str>) -> Result<String, Error> {
        let mut login = self.login.clone().lock_owned().await;
        let is_refused = refused == Some(&login.access_token);
        if !is_refused && !login.ends_soon() {
            return Ok(login.access_token.clone());
        }
        let (client, access, save) = (self.client.clone(), self.access.clone(), self.save.clone());
        // In a task of its own, so that it is saved also when whoever asked doesn't wait for it any more. The old login
        // doesn't work from the moment that Textile makes the new one.
        let renewal = tokio::spawn(async move {
            match login.refresh(&client, access.as_ref()).await {
                Ok(new) => {
                    *login = new;
                    save(&login);
                }
                // The old one still works for a while.
                Err(_) if !is_refused => {}
                Err(error) => return Err(error),
            }
            Ok(login.access_token.clone())
        });
        renewal.await.unwrap_or(Err(Error::Unreachable))
    }
}
