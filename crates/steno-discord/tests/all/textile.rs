//! A made-up Textile. It answers what Steno asks as Textile's own source does, with two things that Textile doesn't have
//! yet: `codec=opus-rtp`, and commands from the bot's `agents.deliver`.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex, MutexGuard},
};

use futures_util::{SinkExt, StreamExt};
use reqwest::Url;
use serde_json::{Value, json};
use steno_discord::{Id, Login, Notice, Place, Recording, Textile};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy},
    net::{TcpListener, TcpStream},
    sync::{mpsc, watch},
    time::{Duration, Instant, advance},
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message,
        handshake::derive_accept_key,
        protocol::{CloseFrame, Role},
    },
};

pub const SERVER: Id = Id(223456789012345678);
pub const PLACE: Place = Place { server: SERVER, channel: Id(323456789012345678) };
pub const ELSEWHERE: Id = Id(323456789012345679);
pub const ANNA: Id = Id(456789012345678901);
pub const BEN: Id = Id(456789012345678902);
pub const CAS: Id = Id(456789012345678903);
const BOT: Id = Id(345678901234567890);
pub const BOT_TOKEN: &str = "made-up-bot-token";

#[derive(Default)]
pub struct State {
    /// Every tool that was called, by its name or by the name of the operation, with what it got.
    pub calls: Vec<(String, Value)>,
    /// Every request that asked for the sound.
    pub listens: usize,
    pub access_token: String,
    pub refresh_token: String,
    pub refreshes: usize,
    /// What the sign-in was started with.
    pub registered: Value,
    pub challenge: String,
    /// How many requests brought the key for Cloudflare Access.
    pub access_keys: usize,
    /// Answers this instead of anything else.
    pub broken: Option<u16>,
    /// How many requests got that.
    pub refused: usize,
    /// Doesn't say yet where the bot is.
    pub is_slow: bool,
    /// Has replaced a login, and doesn't say so yet.
    pub is_token_slow: bool,
    /// Why Textile may not listen, as when it can't post its own notice.
    pub refusal: Option<&'static str>,
    /// Knows nothing about when sound was made, like Textile today.
    pub is_old: bool,
    /// Discord doesn't say who anybody is.
    pub is_nameless: bool,
    pub bot_channel: Option<Id>,
    /// In which channel somebody is, for `get_voice_state`.
    pub places: HashMap<Id, Id>,
    is_listening: bool,
    /// Who is in the bot's channel, and whether they opted out.
    people: BTreeMap<Id, bool>,
    shown: BTreeSet<Id>,
    sound: Option<(mpsc::UnboundedSender<Message>, Instant)>,
    /// The number of the last ping that Steno's socket with sound answered.
    reached: Option<watch::Receiver<u64>>,
    pings: u64,
    pub agent: Option<mpsc::UnboundedSender<Message>>,
    others: Vec<mpsc::UnboundedSender<Message>>,
    /// What Steno answered to commands.
    pub answers: Vec<Value>,
}

#[derive(Clone)]
pub struct MadeUp {
    pub url: String,
    pub state: Arc<Mutex<State>>,
    is_plugged_in: watch::Sender<bool>,
    /// Tokio's clock jumps ahead as soon as nothing happens, also while bytes are under way. It doesn't as long as this
    /// exists, so time only passes in [`pass`](Self::pass).
    _still: Arc<std::sync::mpsc::Sender<()>>,
}

impl MadeUp {
    pub async fn start() -> Self {
        let state = State { access_token: "access-0".into(), refresh_token: "refresh-0".into(), ..State::default() };
        let state = Arc::new(Mutex::new(state));
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        // Steno reaches it through a cable that tests can pull out.
        let outside = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", outside.local_addr().unwrap());
        let is_plugged_in = watch::Sender::new(true);
        let (still, end) = std::sync::mpsc::channel();
        tokio::task::spawn_blocking(move || end.recv());
        let made_up = Self { url, state, is_plugged_in, _still: Arc::new(still) };
        let cable = made_up.is_plugged_in.subscribe();
        tokio::spawn(async move {
            while let Ok((steno, _)) = outside.accept().await {
                let mut cable = cable.clone();
                tokio::spawn(async move {
                    let _ = cable.wait_for(|is_in| *is_in).await;
                    let textile = TcpStream::connect(address).await.unwrap();
                    // Small messages would wait for each other otherwise.
                    steno.set_nodelay(true).unwrap();
                    textile.set_nodelay(true).unwrap();
                    let ((from_steno, to_steno), (from_textile, to_textile)) =
                        (steno.into_split(), textile.into_split());
                    tokio::select! {
                        _ = carry(from_steno, to_textile, cable.clone()) => {}
                        _ = carry(from_textile, to_steno, cable) => {}
                    }
                });
            }
        });
        let serving = made_up.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = server.accept().await {
                stream.set_nodelay(true).unwrap();
                tokio::spawn(serving.clone().serve(stream));
            }
        });
        made_up
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn login(&self) -> Login {
        self.login_until(u32::MAX.into())
    }

    pub fn login_until(&self, expires_at: u64) -> Login {
        let State { access_token, refresh_token, .. } = &*self.state();
        serde_json::from_value(json!({
            "server": self.url,
            "client_id": "client",
            "access_token": access_token,
            "refresh_token": refresh_token,
            "expires_at": expires_at,
        }))
        .unwrap()
    }

    /// Steno, signed in here.
    pub fn steno(&self) -> Arc<Textile> {
        Textile::new(self.login(), BOT_TOKEN.into(), None, |_| ()).unwrap()
    }

    pub async fn record(&self, began: Instant) -> Recording {
        self.steno().record(PLACE, &notice(), began).await.unwrap()
    }

    /// Lets time pass, and lets Steno keep up with it.
    pub async fn pass(&self, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            advance(Duration::from_secs(1).min(end - Instant::now())).await;
            self.reach().await;
        }
    }

    /// Waits until Steno has heard everything that was said so far.
    pub async fn reach(&self) {
        let waiting = {
            let mut state = self.state();
            state.pings += 1;
            let ping = state.pings;
            let is_sent = *self.is_plugged_in.borrow()
                && state
                    .sound
                    .as_ref()
                    .is_some_and(|(sound, _)| sound.send(Message::Ping(ping.to_be_bytes().to_vec().into())).is_ok());
            state.reached.clone().filter(|_| is_sent).map(|reached| (reached, ping))
        };
        match waiting {
            // It fails when that socket closes, and then nothing more reaches Steno there.
            Some((mut reached, ping)) => drop(reached.wait_for(|reached| *reached >= ping).await),
            None => tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(2))).await.unwrap(),
        }
    }

    /// Waits for something that happens by itself, without time passing.
    pub async fn wait_until(&self, is_done: impl Fn(&State) -> bool) {
        for _ in 0..2000 {
            if is_done(&self.state()) {
                return;
            }
            tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(2))).await.unwrap();
        }
        panic!("it never happened");
    }

    pub fn pull_cable(&self) {
        self.is_plugged_in.send_replace(false);
    }

    pub fn plug_in(&self) {
        self.is_plugged_in.send_replace(true);
    }

    /// The names of the tools and operations that were called.
    pub fn called(&self) -> Vec<String> {
        self.state().calls.iter().map(|(name, _)| name.clone()).collect()
    }

    pub fn arrive(&self, who: Id) {
        self.state().people.insert(who, false);
        self.show();
    }

    pub fn go(&self, who: Id) {
        self.state().people.remove(&who);
        self.show();
    }

    pub fn opt_out(&self, who: Id, is_out: bool) {
        self.state().people.insert(who, is_out);
        self.show();
    }

    /// A moderator drags the bot to another channel. Textile then stops listening, and the socket stays open.
    pub fn move_bot(&self, to: Option<Id>) {
        let mut state = self.state();
        state.bot_channel = to;
        state.is_listening = false;
        drop(state);
        self.show();
    }

    /// Says who can be heard, as far as that changed.
    fn show(&self) {
        let mut state = self.state();
        let State { is_listening, people, shown, sound, .. } = &mut *state;
        let heard: BTreeSet<Id> = match sound {
            Some(_) if *is_listening => people.iter().filter(|(_, is_out)| !**is_out).map(|(who, _)| *who).collect(),
            _ => BTreeSet::new(),
        };
        if let Some((sound, _)) = sound {
            for (kind, who) in shown
                .difference(&heard)
                .map(|who| ("leave", who))
                .chain(heard.difference(shown).map(|who| ("join", who)))
            {
                let _ = sound.send(Message::text(json!({ "type": kind, "user_id": who }).to_string()));
            }
        }
        *shown = heard;
    }

    pub fn close_sound(&self, code: u16) {
        let mut state = self.state();
        let (sound, _) = state.sound.take().expect("the sound is open");
        sound.send(Message::Close(Some(CloseFrame { code: code.into(), reason: "".into() }))).unwrap();
        state.shown.clear();
        // The bot is still there when only the socket was taken over or refused.
        if [1000, 1001].contains(&code) {
            state.bot_channel = None;
            state.is_listening = false;
        }
    }

    /// Passes on a packet: who, the packet's number, its moment at 48 kHz, its stream, and Opus. It arrived just now.
    pub fn pass_on(&self, who: Id, number: u16, moment: u32, stream: u32, opus: &[u8]) {
        self.pass_on_at(1.0, who, number, moment, stream, opus);
    }

    /// The same, at a Textile whose clock runs at `speed`.
    pub fn pass_on_at(&self, speed: f64, who: Id, number: u16, moment: u32, stream: u32, opus: &[u8]) {
        let state = self.state();
        // Nobody else's sound is even decrypted.
        let (Some((sound, opened)), true) = (&state.sound, state.shown.contains(&who)) else { return };
        let arrived = (opened.elapsed().as_secs_f64() * 1000.0 * speed) as u32;
        let mut message = who.0.to_be_bytes().to_vec();
        message.extend([0x80, 0x78]);
        message.extend(number.to_be_bytes());
        message.extend(moment.to_be_bytes());
        message.extend(stream.to_be_bytes());
        message.extend(arrived.to_be_bytes());
        message.extend(opus);
        let _ = sound.send(Message::binary(message));
    }

    pub fn say_speaking(&self, who: Id, speaking: bool) {
        self.say(json!({ "type": "speaking", "user_id": who, "speaking": speaking }).to_string());
    }

    /// Says anything on the socket with sound.
    pub fn say(&self, text: String) {
        if let Some((sound, _)) = &self.state().sound {
            let _ = sound.send(Message::text(text));
        }
    }

    /// Somebody else with the owner's login and token asks for the sound.
    pub async fn listen_along(&self) -> reqwest::Upgraded {
        let request = reqwest::Client::new()
            .get(format!("{}/voice?guild_id={}&codec=opus-rtp", self.url, SERVER.0))
            .bearer_auth(self.login_token())
            .header("x-discord-bot-token", BOT_TOKEN)
            .header("connection", "upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-key", "bWFkZS11cC1rZXktMTIzNA==");
        request.send().await.unwrap().upgrade().await.unwrap()
    }

    fn login_token(&self) -> String {
        self.state().access_token.clone()
    }

    /// Says something to the Steno that waits for commands. False when none does.
    pub fn tell_agent(&self, message: Value) -> bool {
        self.state().agent.as_ref().is_some_and(|agent| agent.send(Message::text(message.to_string())).is_ok())
    }

    async fn serve(self, mut stream: TcpStream) {
        while let Some((path, headers, body)) = request(&mut stream).await {
            let url = Url::parse("http://textile").unwrap().join(&path).unwrap();
            if body.contains("get_self_voice_state") {
                self.wait_until(|state| !state.is_slow).await;
            }
            let is_socket = headers.contains_key("upgrade");
            let answer = self.answer(&url, &headers, &body);
            if url.path() == "/token" {
                self.wait_until(|state| !state.is_token_slow).await;
            }
            match answer {
                Ok(_) if is_socket => return self.open(stream, &url, &headers["sec-websocket-key"]).await,
                Ok(answer) => respond(&mut stream, 200, &answer).await,
                Err(status) => respond(&mut stream, status, &json!({ "error": "made_up" })).await,
            }
        }
    }

    fn answer(&self, url: &Url, headers: &HashMap<String, String>, body: &str) -> Result<Value, u16> {
        let mut state = self.state();
        state.access_keys += usize::from(headers.get("cf-access-client-secret").is_some_and(|key| key == "secret"));
        if let Some(status) = state.broken {
            state.refused += 1;
            return Err(status);
        }
        match url.path() {
            "/register" => {
                state.registered = serde_json::from_str(body).unwrap();
                return Ok(json!({ "client_id": "client" }));
            }
            "/token" => return state.token(body),
            _ => {}
        }
        if headers.get("authorization") != Some(&format!("Bearer {}", state.access_token)) {
            return Err(401);
        }
        if headers.get("x-discord-bot-token").map(String::as_str) != Some(BOT_TOKEN) {
            return Err(403);
        }
        match url.path() {
            "/mcp" => {
                let answer = state.tool(&serde_json::from_str(body).unwrap());
                drop(state);
                self.show();
                Ok(answer)
            }
            "/voice" => {
                state.listens += 1;
                let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
                assert_eq!(query["guild_id"], SERVER.0.to_string());
                if state.is_old || query["codec"] != "opus-rtp" {
                    return Err(400);
                }
                if state.bot_channel.is_some() { Ok(Value::Null) } else { Err(409) }
            }
            path if path.starts_with("/agents/") => Ok(Value::Null),
            path => panic!("Textile has no {path}"),
        }
    }

    async fn open(self, mut stream: TcpStream, url: &Url, key: &str) {
        let accept = derive_accept_key(key.as_bytes());
        let head = format!(
            "HTTP/1.1 101 Switching Protocols\r\nconnection: upgrade\r\nupgrade: websocket\r\nsec-websocket-accept: {accept}\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let (mut sink, mut source) = WebSocketStream::from_raw_socket(stream, Role::Server, None).await.split();
        let (messages, mut waiting) = mpsc::unbounded_channel();
        let is_sound = url.path() == "/voice";
        let (reached, is_reached) = watch::channel(0);
        if is_sound {
            let mut state = self.state();
            state.reached = Some(is_reached);
            state.shown.clear();
            if let Some((earlier, _)) = state.sound.replace((messages, Instant::now())) {
                let _ = earlier.send(Message::Close(Some(CloseFrame { code: 4000.into(), reason: "".into() })));
            }
            drop(state);
            self.show();
        } else {
            messages.send(Message::text(json!({ "ready": { "userId": ANNA } }).to_string())).unwrap();
            let mut state = self.state();
            // Under any other name, commands don't reach it.
            if url.path() == "/agents/steno" { state.agent = Some(messages) } else { state.others.push(messages) }
        }
        loop {
            tokio::select! {
                message = waiting.recv() => {
                    let Some(message) = message else { return };
                    let is_last = message.is_close();
                    if sink.send(message).await.is_err() || is_last {
                        return;
                    }
                }
                message = source.next() => match message {
                    Some(Ok(Message::Text(text))) => {
                        assert!(!is_sound, "text closes the socket with sound");
                        self.state().answers.push(serde_json::from_str(&text).unwrap());
                    }
                    Some(Ok(Message::Binary(_))) => panic!("this would play in the channel"),
                    Some(Ok(Message::Pong(ping))) => {
                        reached.send_replace(u64::from_be_bytes(ping.as_ref().try_into().unwrap()));
                    }
                    Some(Ok(_)) => {}
                    _ => return,
                }
            }
        }
    }
}

impl State {
    fn token(&mut self, body: &str) -> Result<Value, u16> {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        use sha2::{Digest, Sha256};
        let form = Url::parse(&format!("http://form/?{body}")).unwrap();
        let form: HashMap<_, _> = form.query_pairs().into_owned().collect();
        let is_right = match form["grant_type"].as_str() {
            "refresh_token" => form["refresh_token"] == self.refresh_token,
            _ => {
                form["code"] == "made-up-code"
                    && URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"])) == self.challenge
            }
        };
        if !is_right {
            return Err(400);
        }
        // The old ones stop working at once.
        self.refreshes += 1;
        self.access_token = format!("access-{}", self.refreshes);
        self.refresh_token = format!("refresh-{}", self.refreshes);
        Ok(json!({
            "access_token": self.access_token,
            "refresh_token": self.refresh_token,
            "token_type": "Bearer",
            "expires_in": 7 * 24 * 3600,
            "scope": "mcp",
        }))
    }

    fn tool(&mut self, message: &Value) -> Value {
        assert_eq!(message["method"], "tools/call");
        let input = &message["params"]["arguments"];
        let name = input["operationId"].as_str().or(message["params"]["name"].as_str()).unwrap();
        self.calls.push((name.into(), input.clone()));
        let id = |value: &Value| Id(value.as_str().unwrap().parse().unwrap());
        let path = &input["path"];
        let not_there = || Err((404, "Unknown Voice State"));
        let data = match name {
            "get_my_user" => Ok(json!({ "id": BOT, "username": "steno" })),
            "list_my_guilds" => Ok(json!([{ "id": SERVER, "name": "Book club" }])),
            "list_guild_channels" => Ok(json!([
                { "id": ELSEWHERE, "name": "Kitchen", "type": 2, "position": 4 },
                { "id": "1", "name": "chat", "type": 0, "position": 0 },
                { "id": "2", "name": "Stage", "type": 13, "position": 1 },
                { "id": PLACE.channel, "name": "Reading room", "type": 2, "position": 3 },
            ])),
            "get_guild_member" if self.is_nameless => Err((500, "Discord is having trouble")),
            "get_guild_member" => Ok(match id(&path["user_id"]) {
                ANNA => json!({ "nick": "Anna B.", "user": { "username": "anna", "global_name": "Anna" } }),
                BEN => json!({ "nick": null, "user": { "username": "ben", "global_name": "Ben" } }),
                _ => json!({ "nick": null, "user": { "username": "cas", "global_name": null, "bot": true } }),
            }),
            "get_self_voice_state" => match self.bot_channel {
                Some(channel) => Ok(json!({ "channel_id": channel })),
                None => not_there(),
            },
            "get_voice_state" => match self.places.get(&id(&path["user_id"])) {
                Some(channel) => Ok(json!({ "channel_id": channel })),
                None => not_there(),
            },
            "create_message" => Ok(json!({ "id": "9" })),
            "discord_voice_join" => {
                let receive = input["receive"] == true;
                self.bot_channel = Some(id(&input["channelId"]));
                self.is_listening = receive && self.refusal.is_none();
                Ok(json!({ "receiving": self.is_listening, "reason": self.refusal.filter(|_| receive) }))
            }
            "discord_voice_leave" => {
                self.is_listening = false;
                Ok(json!({ "left": self.bot_channel.take().is_some() }))
            }
            _ => panic!("Textile has no {name}"),
        };
        let content = match data {
            Ok(data) => json!({ "ok": true, "data": data }),
            Err((status, message)) => {
                json!({ "ok": false, "error": { "code": "DiscordApiError", "message": message, "httpStatus": status } })
            }
        };
        json!({ "jsonrpc": "2.0", "id": 1, "result": { "structuredContent": content } })
    }
}

pub fn notice() -> Notice {
    Notice { owner: "Anna".into(), sound_days: Some(30), text_days: None, cloud: None }
}

/// Carries bytes one way. While the cable is out they wait, as they do in a real network.
async fn carry(
    mut from: impl AsyncReadExt + Unpin,
    mut to: impl AsyncWriteExt + Unpin,
    mut cable: watch::Receiver<bool>,
) {
    let mut bytes = vec![0; 64 * 1024];
    loop {
        let Ok(length @ 1..) = from.read(&mut bytes).await else { return };
        let _ = cable.wait_for(|is_in| *is_in).await;
        if copy(&mut &bytes[..length], &mut to).await.is_err() {
            return;
        }
    }
}

/// The path, the headers and the body of a request.
async fn request(stream: &mut TcpStream) -> Option<(String, HashMap<String, String>, String)> {
    let mut bytes = Vec::new();
    let head = loop {
        if let Some(end) = bytes.windows(4).position(|end| end == b"\r\n\r\n") {
            break end;
        }
        if stream.read_buf(&mut bytes).await.ok()? == 0 {
            return None;
        }
    };
    let mut body = bytes.split_off(head + 4);
    let text = String::from_utf8(bytes).unwrap();
    let mut lines = text.lines();
    let path = lines.next()?.split(' ').nth(1)?.to_owned();
    let headers: HashMap<_, _> = lines
        .filter_map(|line| line.split_once(": "))
        .map(|(name, value)| (name.to_lowercase(), value.to_owned()))
        .collect();
    let length = headers.get("content-length").map_or(0, |length| length.parse().unwrap());
    while body.len() < length {
        stream.read_buf(&mut body).await.ok()?;
    }
    Some((path, headers, String::from_utf8(body).unwrap()))
}

async fn respond(stream: &mut TcpStream, status: u16, answer: &Value) {
    let body = answer.to_string();
    let head = format!(
        "HTTP/1.1 {status} Made up\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all((head + &body).as_bytes()).await;
}
