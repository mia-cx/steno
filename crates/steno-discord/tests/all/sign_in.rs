//! Signing in, staying signed in, and what the login is sent to.

use std::sync::{Arc, Mutex};

use reqwest::Url;
use steno_discord::{Access, Error, Login, SignIn, Textile};
use tokio::{io::AsyncWriteExt, net::TcpListener};

use crate::textile::{BOT_TOKEN, MadeUp, PLACE, SERVER};

/// What the browser does after the owner agreed.
async fn come_back(sign_in: &SignIn, change: impl Fn(&mut Vec<(&str, String)>)) -> u16 {
    let url = Url::parse(sign_in.url()).unwrap();
    let find = |name| url.query_pairs().find(|(key, _)| key == name).unwrap().1.into_owned();
    let mut query =
        vec![("code", "made-up-code".into()), ("state", find("state")), ("iss", url.origin().ascii_serialization())];
    change(&mut query);
    let back = Url::parse_with_params(&find("redirect_uri"), query).unwrap();
    reqwest::get(back).await.unwrap().status().as_u16()
}

fn challenge(sign_in: &SignIn) -> String {
    let url = Url::parse(sign_in.url()).unwrap();
    url.query_pairs().find(|(key, _)| key == "code_challenge").unwrap().1.into_owned()
}

#[tokio::test]
async fn the_owner_signs_in_with_their_browser() {
    let textile = MadeUp::start().await;
    let sign_in = Arc::new(SignIn::start(&textile.url, None).await.unwrap());
    textile.state().challenge = challenge(&sign_in);
    // The name that the owner reads on Textile's page.
    assert_eq!(textile.state().registered["client_name"], "Steno");
    let browser = tokio::spawn({
        let sign_in = Arc::clone(&sign_in);
        async move {
            // Another page can't finish it, and neither can another server.
            assert_eq!(come_back(&sign_in, |query| query[1].1 = "wrong".into()).await, 404);
            assert_eq!(come_back(&sign_in, |query| query[2].1 = "https://elsewhere.example".into()).await, 404);
            assert_eq!(come_back(&sign_in, |_| {}).await, 200);
        }
    });
    let login = finish(sign_in, browser).await.unwrap();
    let steno = Textile::new(login, BOT_TOKEN.into(), None, |_| ()).unwrap();
    assert_eq!(steno.servers().await.unwrap()[0].name, "Book club");
}

/// Waits for both at once, since the browser waits for Steno's answer.
async fn finish(sign_in: Arc<SignIn>, browser: tokio::task::JoinHandle<()>) -> Result<Login, Error> {
    let (login, browser) = tokio::join!(sign_in.finish(), browser);
    browser.unwrap();
    login
}

#[tokio::test]
async fn the_owner_can_say_no() {
    let textile = MadeUp::start().await;
    let sign_in = Arc::new(SignIn::start(&textile.url, None).await.unwrap());
    let browser = tokio::spawn({
        let sign_in = Arc::clone(&sign_in);
        async move {
            come_back(&sign_in, |query| query[0] = ("error", "access_denied".into())).await;
        }
    });
    assert!(matches!(finish(sign_in, browser).await, Err(Error::Cancelled)));
}

#[tokio::test]
async fn a_login_is_replaced_once_and_saved() {
    let textile = MadeUp::start().await;
    let saved = Arc::new(Mutex::new(Vec::new()));
    let keep = saved.clone();
    let save = move |login: &Login| {
        keep.lock().unwrap().push(serde_json::to_value(login).unwrap());
    };
    // It ended long ago, and three things need it at the same moment.
    let steno = Textile::new(textile.login_until(0), BOT_TOKEN.into(), None, save).unwrap();
    let (servers, channels, invitation) = tokio::join!(steno.servers(), steno.channels(SERVER), steno.invitation());
    assert_eq!(servers.unwrap()[0].id, SERVER);
    // Only voice channels, in Discord's own order.
    let channels = channels.unwrap();
    assert_eq!(channels.iter().map(|channel| channel.name.as_str()).collect::<Vec<_>>(), ["Reading room", "Kitchen"]);
    assert_eq!(channels[0].place, PLACE);
    assert!(invitation.unwrap().contains("client_id=345678901234567890"));
    assert_eq!(textile.state().refreshes, 1);
    let saved = saved.lock().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0]["refresh_token"], "refresh-1");
}

#[tokio::test]
async fn a_new_login_is_saved_also_when_nobody_waits_for_it() {
    let textile = MadeUp::start().await;
    let (saved, mut is_saved) = tokio::sync::mpsc::unbounded_channel();
    let save = move |login: &Login| saved.send(serde_json::to_value(login).unwrap()).unwrap();
    let steno = Textile::new(textile.login_until(0), BOT_TOKEN.into(), None, save).unwrap();
    textile.state().is_token_slow = true;
    tokio::select! {
        _ = steno.servers() => panic!("it has no login yet"),
        // Textile has replaced the old one by now, and this drops the request.
        () = textile.wait_until(|state| state.refreshes == 1) => {}
    }
    textile.state().is_token_slow = false;
    // The next request waits for the same login.
    steno.servers().await.unwrap();
    assert_eq!(is_saved.recv().await.unwrap()["refresh_token"], "refresh-1");
    assert_eq!(textile.state().refreshes, 1);
}

#[tokio::test]
async fn a_login_that_textile_forgot_needs_a_new_sign_in() {
    let textile = MadeUp::start().await;
    let steno = textile.steno();
    textile.state().access_token = "another".into();
    // It still can be replaced.
    steno.servers().await.unwrap();
    textile.state().access_token = "another".into();
    textile.state().refresh_token = "another".into();
    assert!(matches!(steno.servers().await, Err(Error::SignIn)));
}

#[tokio::test]
async fn a_wrong_bot_token_is_told_apart() {
    let textile = MadeUp::start().await;
    let steno = Textile::new(textile.login(), "wrong".into(), None, |_| ()).unwrap();
    assert!(matches!(steno.servers().await, Err(Error::BotToken)));
}

#[tokio::test]
async fn nothing_secret_goes_without_encryption_or_to_another_place() {
    assert!(matches!(SignIn::start("http://textile.example", None).await, Err(Error::Insecure)));
    // A Textile that sends everybody on to another server.
    let elsewhere = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let away = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let login = serde_json::json!({
        "server": format!("http://{}", away.local_addr().unwrap()),
        "client_id": "client",
        "access_token": "secret",
        "refresh_token": "secret",
        "expires_at": u32::MAX,
    });
    let to = elsewhere.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = away.accept().await.unwrap();
        let answer = format!("HTTP/1.1 307 Away\r\nlocation: http://{to}/\r\ncontent-length: 0\r\n\r\n");
        stream.write_all(answer.as_bytes()).await.unwrap();
        std::future::pending::<()>().await;
    });
    let steno = Textile::new(serde_json::from_value(login).unwrap(), BOT_TOKEN.into(), None, |_| ()).unwrap();
    tokio::select! {
        servers = steno.servers() => assert!(matches!(servers, Err(Error::Unavailable(307)))),
        _ = elsewhere.accept() => panic!("the login went along"),
    }
}

#[tokio::test]
async fn staging_gets_its_own_key_on_every_request() {
    let textile = MadeUp::start().await;
    let access = Access { client_id: "id".into(), client_secret: "secret".into() };
    let steno = Textile::new(textile.login_until(0), BOT_TOKEN.into(), Some(access), |_| ()).unwrap();
    steno.servers().await.unwrap();
    assert_eq!(textile.state().access_keys, 2);
}
