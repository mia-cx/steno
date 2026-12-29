use std::{
    fmt::Write as _,
    io,
    sync::{Arc, Mutex},
};

use serde_json::json;
use steno_text::{Harness, Model, Task};
use tracing_subscriber::fmt::MakeWriter;

use crate::fake::{chat, delta, events, finish, json, script, serve, soon};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

/// Proves that nothing private shows up in an error, or in the log of any library at its most talkative.
#[tokio::test]
async fn keys_prompts_and_answers_stay_out_of_logs_and_errors() {
    let log = Log::default();
    tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
        .with_writer(log.clone())
        .init();

    let echo = json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "SECRETPROMPT SECRETKEY SECRETANSWER" } });
    let refusing = serve(move |_| json(400, echo.clone())).await;
    let half = serve(|_| events(&[delta("SECRETANSWER"), json!({ "error": { "message": "SECRETPROMPT" } })])).await;
    let good = serve(|_| events(&[delta("SECRETANSWER"), finish("stop")])).await;
    let mut errors = String::new();
    for url in [&refusing.url, &half.url, &good.url, "http://127.0.0.1:1"] {
        for model in [Model::openai(url, Some("SECRETKEY"), "m"), Model::anthropic(url, "SECRETKEY", "m")] {
            if let Err(error) = soon(model.unwrap().ask(chat("SECRETPROMPT")).finish()).await {
                write!(errors, "{error} {error:?} ").unwrap();
            }
        }
    }

    let folder = tempfile::tempdir().unwrap();
    let tools = script(folder.path(), "claude", "read -r line; echo \"$line\" >&2; echo \"$line\"; exit 1");
    let task = Task {
        prompt: "SECRETPROMPT".into(),
        project: folder.path().into(),
        drafts: folder.path().into(),
        model: None,
        conversation: None,
    };
    let error = soon(Harness::claude(&tools).unwrap().ask(task).finish()).await.err().unwrap();
    write!(errors, "{error} {error:?}").unwrap();

    tracing::trace!("the log works");
    let log = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(log.contains("the log works"));
    assert!(!log.contains("SECRET"), "{}", log.lines().find(|line| line.contains("SECRET")).unwrap());
    assert!(!errors.contains("SECRET"), "{errors}");
}
