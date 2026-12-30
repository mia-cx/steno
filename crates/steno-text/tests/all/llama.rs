use std::{
    env, fs,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use serde_json::{Value, json};
use steno_text::{Error, Llama, Prompt, Request, Tools};
use tokio::net::TcpListener;

use crate::fake::{Response, Seen, chat, events, gone, json, play, runs, script, serve, serve_at, soon};

fn wanted(folder: &Path, running: &str) -> Llama {
    Llama {
        model: folder.join("tiny.gguf"),
        adapter: None,
        context: 2048,
        running: vec![running.into()],
        start: false,
        folder: folder.into(),
    }
}

/// A llama server with one model.
fn plain(seen: &Seen, model: &str, adapter: &str) -> Response {
    match seen.path.split('?').next().unwrap() {
        "/health" => json(200, json!({ "status": "ok" })),
        "/props" => {
            let settings = json!({ "n_ctx": 4096 });
            json(200, json!({ "build_info": "b1", "model_path": model, "default_generation_settings": settings }))
        }
        "/lora-adapters" => json(200, json!([{ "id": 0, "path": adapter, "scale": 1.0 }])),
        _ => events(&[json!({ "choices": [{ "text": "ok", "delta": {}, "finish_reason": "stop" }] })]),
    }
}

fn no_tools() -> Tools {
    Tools::new("")
}

#[tokio::test]
async fn something_else_on_the_port_is_not_taken_for_llama() {
    let folder = tempfile::tempdir().unwrap();
    let page: fn(&Seen) -> Response =
        |_| Response { kind: "text/html", text: "<html>Hi</html>".into(), ..json(200, Value::Null) };
    let other_json: fn(&Seen) -> Response = |_| json(200, json!({ "status": "ok" }));
    let missing: fn(&Seen) -> Response = |_| json(404, json!({ "error": "no such page" }));
    let silent: fn(&Seen) -> Response = |_| Response { text: String::new(), stalls: true, ..json(200, Value::Null) };
    for other in [page, other_json, missing, silent] {
        let server = serve(other).await;
        let opened = soon(wanted(folder.path(), &server.url).open(&no_tools())).await;
        assert!(matches!(opened, Err(Error::NoModel)));
        assert_eq!(server.paths(), ["/props"], "it got more than the one question");
    }
}

#[tokio::test]
async fn a_running_server_with_the_model_is_used() {
    let folder = tempfile::tempdir().unwrap();
    let adapter = folder.path().join("mine.gguf");
    let path = adapter.to_str().unwrap().to_owned();
    let server = serve(move |seen| plain(seen, "/elsewhere/tiny.gguf", &path)).await;
    let model = Llama { adapter: Some(adapter), ..wanted(folder.path(), &server.url) };
    let model = soon(model.open(&no_tools())).await.unwrap_or_else(|error| panic!("{error}"));

    // Tab gets the Adapter, and everything else the unchanged model.
    let plain = Request { prompt: Prompt::Continue("Hel".into()), max_tokens: 5 };
    assert_eq!(soon(model.ask(plain).finish()).await.unwrap().text, "ok");
    assert_eq!(server.last().body["lora"], json!([{ "id": 0, "scale": 1 }]));
    soon(model.ask(chat("Hi")).finish()).await.unwrap();
    assert_eq!(server.last().body["lora"], json!([{ "id": 0, "scale": 0 }]));
}

#[tokio::test]
async fn a_running_server_that_does_not_fit_is_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let server = serve(|seen| plain(seen, "/elsewhere/other.gguf", "")).await;
    let other_model = wanted(folder.path(), &server.url);
    assert!(matches!(soon(other_model.open(&no_tools())).await, Err(Error::NoModel)));
    assert_eq!(server.paths(), ["/props"]);

    let server = serve(|seen| plain(seen, "/elsewhere/tiny.gguf", "")).await;
    let too_long = Llama { context: 8192, ..wanted(folder.path(), &server.url) };
    assert!(matches!(soon(too_long.open(&no_tools())).await, Err(Error::NoModel)));
    let no_adapter = Llama { adapter: Some("/mine.gguf".into()), ..wanted(folder.path(), &server.url) };
    assert!(matches!(soon(no_adapter.open(&no_tools())).await, Err(Error::NoModel)));
}

#[tokio::test]
async fn a_shared_service_is_asked_to_load_the_model() {
    let folder = tempfile::tempdir().unwrap();
    let loaded = AtomicBool::new(false);
    let server = serve(move |seen| match seen.path.as_str() {
        "/props" => json(200, json!({ "role": "router", "build_info": "b1" })),
        "/models" => {
            let status = if loaded.load(Ordering::Relaxed) { "loaded" } else { "unloaded" };
            let model = |id: &str, status: &str| json!({ "id": id, "status": { "value": status } });
            json(200, json!({ "data": [model("other", "loaded"), model("tiny", status)] }))
        }
        "/models/load" => {
            loaded.store(true, Ordering::Relaxed);
            json(200, json!({ "success": true }))
        }
        _ => plain(seen, "tiny.gguf", ""),
    })
    .await;
    let model =
        soon(wanted(folder.path(), &server.url).open(&no_tools())).await.unwrap_or_else(|error| panic!("{error}"));
    soon(model.ask(chat("Hi")).finish()).await.unwrap();
    assert_eq!(server.last().body["model"], "tiny");
    assert_eq!(server.paths().iter().filter(|path| *path == "/models/load").count(), 1);
}

/// Puts a `llama-server` in `folder` that is this test program.
fn fake_llama(folder: &Path) -> Tools {
    let program = env::current_exe().unwrap();
    let play = format!(
        "echo $$ > pid; env > env; echo \"$@\" > args\nfor arg; do [ \"$last\" = --port ] && export PORT=$arg; last=$arg; done\n\
         exec '{}' --ignored --exact llama::plays_llama",
        program.display()
    );
    script(folder, "llama-server", &play)
}

#[tokio::test]
#[ignore = "a part in the tests below"]
async fn plays_llama() {
    let listener = TcpListener::bind(format!("127.0.0.1:{}", env::var("PORT").unwrap())).await.unwrap();
    let key = format!("authorization: bearer {}", env::var("LLAMA_API_KEY").unwrap());
    serve_at(listener, move |seen| {
        if seen.path != "/health" && !seen.head.contains(&key) {
            return json(401, Value::Null);
        }
        plain(seen, "tiny.gguf", "")
    });
    std::future::pending().await
}

#[tokio::test]
async fn an_own_server_starts_beside_the_other_and_stops_with_the_model() {
    let folder = tempfile::tempdir().unwrap();
    let other = serve(|seen| plain(seen, "other.gguf", "")).await;
    let tools = fake_llama(folder.path());
    let model = Llama { start: true, ..wanted(folder.path(), &other.url) };
    let model = soon(model.open(&tools)).await.unwrap_or_else(|error| panic!("{error}"));
    let reply = model.clone().ask(chat("Hi"));
    assert_eq!(soon(reply.finish()).await.unwrap().text, "ok");
    assert_eq!(other.paths(), ["/props"]);
    let args = fs::read_to_string(folder.path().join("args")).unwrap();
    assert!(args.contains("--host 127.0.0.1") && args.contains("--ctx-size 2048"));

    let pid = folder.path().join("pid");
    assert!(runs(fs::read_to_string(&pid).unwrap().trim()));
    drop(model);
    gone(&pid).await;
}

#[tokio::test]
async fn a_server_that_does_not_start_is_reported() {
    let folder = tempfile::tempdir().unwrap();
    let tools = script(folder.path(), "llama-server", "exit 1");
    let model = Llama { running: Vec::new(), start: true, ..wanted(folder.path(), "") };
    assert!(matches!(soon(model.open(&tools)).await, Err(Error::NoStart)));
}

/// Proves that a model which can't hold the text is refused, and that its server doesn't stay.
#[tokio::test]
async fn an_own_server_with_too_little_context_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let tools = fake_llama(folder.path());
    let model = Llama { running: Vec::new(), start: true, context: 8192, ..wanted(folder.path(), "") };
    assert!(matches!(soon(model.open(&tools)).await, Err(Error::TooLong)));
    gone(&folder.path().join("pid")).await;
}

#[tokio::test]
async fn an_own_server_stops_when_steno_crashes() {
    let folder = tempfile::tempdir().unwrap();
    fake_llama(folder.path());
    let crash = play("llama::plays_steno_that_crashes").env("FOLDER", folder.path()).output().unwrap();
    assert!(!crash.status.success());
    gone(&folder.path().join("pid")).await;
}

/// Proves that the owner's settings for a llama server of their own don't change Steno's.
#[tokio::test]
async fn an_own_server_has_its_own_settings() {
    let folder = tempfile::tempdir().unwrap();
    fake_llama(folder.path());
    let mut steno = play("llama::plays_steno_that_crashes");
    steno
        .env("FOLDER", folder.path())
        .env("LLAMA_ARG_N_PARALLEL", "4")
        .env("LLAMA_ARG_HOST", "0.0.0.0")
        .output()
        .unwrap();
    gone(&folder.path().join("pid")).await;
    let env = fs::read_to_string(folder.path().join("env")).unwrap();
    assert!(env.contains("LLAMA_API_KEY=") && !env.contains("LLAMA_ARG_"));
    let args = fs::read_to_string(folder.path().join("args")).unwrap();
    assert!(args.contains("--parallel 2 --kv-unified") && args.contains("--cache-ram 0"));
}

#[tokio::test]
#[ignore = "a part in the tests above"]
async fn plays_steno_that_crashes() {
    let folder = env::var("FOLDER").unwrap();
    let tools = Tools::new(format!("{folder}:/usr/bin:/bin"));
    let model = Llama { running: Vec::new(), start: true, ..wanted(folder.as_ref(), "") };
    let _model = model.open(&tools).await.unwrap_or_else(|error| panic!("{error}"));
    std::process::abort();
}
