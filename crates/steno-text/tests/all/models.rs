use std::time::Duration;

use serde_json::{Value, json};
use steno_text::{Error, Event, Model, Prompt, Request};

use crate::fake::{Response, chat, delta, events, failure, finish, json, serve, skip_text, soon};

fn openai(url: &str) -> Model {
    Model::openai(&format!("{url}/v1/"), Some("key"), "small").unwrap()
}

#[tokio::test]
async fn an_openai_answer_arrives_in_pieces() {
    let server = serve(|_| events(&[delta("Hé"), delta("llo"), finish("stop")])).await;
    let mut request = chat("Hi");
    let Prompt::Chat { schema, .. } = &mut request.prompt else { unreachable!() };
    *schema = Some(json!({ "type": "object" }));

    let mut reply = openai(&server.url).ask(request);
    let Some(Event::Text(first)) = soon(reply.next()).await else { panic!("no text") };
    assert_eq!(first, "Hé");
    let answer = soon(reply.finish()).await.unwrap();
    assert_eq!((answer.text.as_str(), answer.cut_off), ("Héllo", false));

    let seen = server.last();
    assert_eq!(seen.path, "/v1/chat/completions");
    assert!(seen.head.contains("authorization: bearer key"));
    let messages = json!([{ "role": "system", "content": "Be brief." }, { "role": "user", "content": "Hi" }]);
    assert_eq!(seen.body["messages"], messages);
    assert_eq!(seen.body["model"], "small");
    assert_eq!(seen.body["response_format"]["json_schema"]["schema"], json!({ "type": "object" }));
}

#[tokio::test]
async fn plain_text_is_continued_and_can_be_cut_off() {
    let piece = json!({ "choices": [{ "text": " world", "finish_reason": "length" }] });
    let server = serve(move |_| events(std::slice::from_ref(&piece))).await;
    let request = Request { prompt: Prompt::Continue("Hello".into()), max_tokens: 1 };
    let answer = soon(openai(&server.url).ask(request).finish()).await.unwrap();
    assert_eq!((answer.text.as_str(), answer.cut_off), (" world", true));
    assert_eq!((server.last().path.as_str(), &server.last().body["prompt"]), ("/v1/completions", &json!("Hello")));
}

#[tokio::test]
async fn every_failure_of_a_server_has_its_own_error() {
    type Case = (fn() -> Response, fn(&Error) -> bool);
    let cases: [Case; 8] = [
        (|| json(401, Value::Null), |error| matches!(error, Error::SignIn)),
        (|| json(429, Value::Null), |error| matches!(error, Error::Limit)),
        (|| json(404, Value::Null), |error| matches!(error, Error::NoModel)),
        (|| json(500, Value::Null), |error| matches!(error, Error::Refused(500))),
        (
            || json(400, json!({ "error": { "type": "exceed_context_size_error" } })),
            |error| matches!(error, Error::TooLong),
        ),
        (|| events(&[delta("Hal")]), |error| matches!(error, Error::BrokenOff)),
        (|| events(&[delta("Hal"), json!({ "error": { "code": 503 } })]), |error| matches!(error, Error::Refused(503))),
        (|| events(&[finish("content_filter")]), |error| matches!(error, Error::Declined)),
    ];
    for (index, (answer, expected)) in cases.into_iter().enumerate() {
        let server = serve(move |_| answer()).await;
        let error = failure(openai(&server.url).ask(chat("Hi"))).await;
        assert!(expected(&error), "case {index}: {error:?}");
    }
    let nobody = openai("http://127.0.0.1:1").ask(chat("Hi"));
    assert!(matches!(failure(nobody).await, Error::Unreachable));
}

/// The text and the key only go to the address that the owner gave.
#[tokio::test]
async fn a_server_that_points_elsewhere_is_not_followed() {
    let elsewhere = serve(|_| events(&[delta("Hi"), finish("stop")])).await;
    let kind: &'static str = format!("text/plain\r\nlocation: {}/v1/chat/completions", elsewhere.url).leak();
    let server = serve(move |_| Response { kind, ..json(307, Value::Null) }).await;
    assert!(matches!(failure(openai(&server.url).ask(chat("Hi"))).await, Error::Refused(307)));
    assert!(elsewhere.paths().is_empty());
}

/// A proxy counts for the whole program, so this one starts itself again with one.
#[tokio::test]
async fn a_proxy_gets_nothing_that_stays_on_this_computer() {
    const PROXY: &str = "STENO_TEST_PROXY";
    if std::env::var_os(PROXY).is_some() {
        let server = serve(|_| events(&[delta("Hi"), finish("stop")])).await;
        let answer = soon(openai(&server.url).ask(chat("Hi")).finish()).await.unwrap();
        assert_eq!((answer.text.as_str(), server.paths().len()), ("Hi", 1));
        return;
    }
    let proxy = serve(|_| json(502, Value::Null)).await;
    let mut again = tokio::process::Command::new(std::env::current_exe().unwrap());
    again.args(["--exact", "models::a_proxy_gets_nothing_that_stays_on_this_computer"]).env(PROXY, "1");
    again.env_remove("NO_PROXY").env_remove("no_proxy");
    ["http_proxy", "HTTP_PROXY", "all_proxy"].into_iter().for_each(|name| drop(again.env(name, &proxy.url)));
    let output = again.output().await.unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
    assert!(proxy.paths().is_empty());
}

#[tokio::test]
async fn a_stop_closes_the_connection() {
    for stopped in [true, false] {
        let server = serve(|_| Response { stalls: true, ..events(&[delta("One")]) }).await;
        let mut reply = openai(&server.url).ask(chat("Hi"));
        assert!(matches!(soon(reply.next()).await, Some(Event::Text(_))));
        if stopped {
            soon(reply.stop()).await.unwrap()
        } else {
            drop(reply)
        }
        // This is what makes a llama server stop computing.
        soon(server.left.notified()).await;
    }
}

#[tokio::test]
async fn a_server_that_goes_silent_is_given_up() {
    let server = serve(|_| Response { stalls: true, ..events(&[delta("One")]) }).await;
    let mut reply = openai(&server.url).ask(chat("Hi"));
    assert!(matches!(soon(reply.next()).await, Some(Event::Text(_))));
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(3600)).await;
    assert!(matches!(reply.next().await, Some(Event::End(Err(Error::Silent)))));
    assert!(reply.next().await.is_none());
}

/// An answer in Anthropic's form.
fn claude(text: &str, reason: &str) -> Response {
    let usage = json!({ "input_tokens": 1, "output_tokens": 1 });
    let message = json!({ "id": "m", "type": "message", "role": "assistant", "model": "claude-opus-5-6", "content": [],
        "stop_reason": null, "stop_sequence": null, "usage": usage });
    events(&[
        json!({ "type": "message_start", "message": message }),
        json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
        json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } }),
        json!({ "type": "content_block_stop", "index": 0 }),
        json!({ "type": "message_delta", "delta": { "stop_reason": reason, "stop_sequence": null }, "usage": usage }),
        json!({ "type": "message_stop" }),
    ])
}

fn anthropic(url: &str) -> Model {
    Model::anthropic(url, "key", "claude-opus-5-6").unwrap()
}

#[tokio::test]
async fn anthropic_answers() {
    let server = serve(|_| claude("Hello", "max_tokens")).await;
    let mut request = chat("Hi");
    let Prompt::Chat { schema, .. } = &mut request.prompt else { unreachable!() };
    *schema = Some(json!({ "type": "object" }));
    let (text, end) = skip_text(&mut anthropic(&server.url).ask(request)).await;
    let Event::End(Ok(answer)) = end else { panic!("no answer") };
    assert_eq!((text.as_str(), answer.text.as_str(), answer.cut_off), ("Hello", "Hello", true));

    let seen = server.last();
    assert_eq!(seen.path, "/v1/messages");
    assert!(seen.head.contains("authorization: bearer key"), "{}", seen.head);
    assert_eq!(seen.body["system"], "Be brief.");
    assert_eq!(seen.body["output_config"]["format"]["schema"], json!({ "type": "object" }));
}

#[tokio::test]
async fn anthropic_fails_clearly() {
    let refusal = serve(|_| claude("I", "refusal")).await;
    assert!(matches!(failure(anthropic(&refusal.url).ask(chat("Hi"))).await, Error::Declined));

    let wrong_key = json!({ "type": "error", "error": { "type": "authentication_error", "message": "x" } });
    let no_key = serve(move |_| json(401, wrong_key.clone())).await;
    assert!(matches!(failure(anthropic(&no_key.url).ask(chat("Hi"))).await, Error::SignIn));

    let half = serve(|_| Response { text: claude("Hal", "end_turn").text[..700].into(), ..claude("", "") }).await;
    assert!(matches!(failure(anthropic(&half.url).ask(chat("Hi"))).await, Error::BrokenOff));

    let plain = Request { prompt: Prompt::Continue("Hello".into()), max_tokens: 1 };
    assert!(matches!(failure(anthropic(&refusal.url).ask(plain)).await, Error::OnlyChat));
}
