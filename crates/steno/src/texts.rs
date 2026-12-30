//! Text models on this Mac. Notes and Tab share the threads, the `llama-server` program and the way models come and go.
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use steno_text::{Error, Llama, Model, Tools};
use tokio::{
    runtime::{Builder, Runtime},
    sync::{Mutex, OnceCell, oneshot},
};

pub struct Texts {
    pub runtime: Runtime,
    /// The owner's command line tools. Asking the shell for them takes a moment, so it happens once.
    tools: OnceCell<Tools>,
    /// Where a downloaded `llama-server` goes.
    folder: PathBuf,
}

impl Texts {
    pub fn new(folder: PathBuf) -> io::Result<Self> {
        let runtime = Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        Ok(Self { runtime, tools: OnceCell::new(), folder })
    }

    pub async fn tools(&self) -> &Tools {
        self.tools.get_or_init(Tools::read).await
    }
}

/// The place in memory for one local model. Clones share it.
#[derive(Clone)]
pub struct Local {
    texts: Arc<Texts>,
    open: Arc<Mutex<Option<(PathBuf, Model)>>>,
    /// Goes up with every question, so that the last one knows it was the last.
    count: Arc<AtomicU64>,
    /// How much text has to fit, in tokens.
    context: u32,
    /// Llama servers to look at before Steno starts its own.
    servers: Vec<String>,
    /// Nobody asked anything for this long, so the model goes.
    idle: Duration,
}

impl Local {
    pub fn new(texts: Arc<Texts>, context: u32, servers: Vec<String>, idle: Duration) -> Self {
        Self { texts, open: Arc::default(), count: Arc::default(), context, servers, idle }
    }

    /// The model in this file, from memory when it is there. Say [`leave_later`](Self::leave_later) after the answer.
    ///
    /// Somebody who doesn't wait for it any more leaves its start alone, because the next question wants the same model.
    pub async fn model(&self, file: &Path) -> Result<Model, Error> {
        // A question that is stopped says nothing at its end.
        self.leave_later();
        let (tell, told) = oneshot::channel();
        let (this, file) = (self.clone(), file.to_owned());
        self.texts.runtime.spawn(async move { this.open(file, tell).await });
        told.await.expect("it answers whoever waits")
    }

    async fn open(&self, file: PathBuf, tell: oneshot::Sender<Result<Model, Error>>) {
        let mut open = self.open.lock().await;
        if let Some((_, model)) = open.as_ref().filter(|(there, _)| *there == file) {
            let _ = tell.send(Ok(model.clone()));
            return;
        }
        if tell.is_closed() {
            return;
        }
        // The old one leaves memory before the new one comes.
        *open = None;
        let llama = Llama {
            model: file.clone(),
            adapter: None,
            context: self.context,
            running: self.servers.clone(),
            start: true,
            folder: self.texts.folder.clone(),
        };
        let model = llama.open(self.texts.tools().await).await;
        *open = model.as_ref().ok().map(|model| (file, model.clone()));
        // The one who asked can be gone, and then nobody else says when this may go again.
        self.leave_later();
        let _ = tell.send(model);
    }

    /// Gives the memory back when nobody asks anything more for a while.
    pub fn leave_later(&self) {
        let count = self.count.fetch_add(1, Ordering::Relaxed) + 1;
        let this = self.clone();
        self.texts.runtime.spawn(async move {
            tokio::time::sleep(this.idle).await;
            if this.count.load(Ordering::Relaxed) == count {
                *this.open.lock().await = None;
            }
        });
    }

    /// Gives the memory back now. A question that is out has to be stopped before.
    pub fn leave(&self) {
        let open = self.open.clone();
        self.texts.runtime.spawn(async move { *open.lock().await = None });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::{fs, os::unix::fs::PermissionsExt, thread::sleep};

    /// Tab stops its question at every letter, and a model takes longer to load than somebody takes for a letter.
    #[test]
    fn a_question_that_is_stopped_doesnt_stop_the_start_of_the_model() {
        let folder = tempfile::tempdir().unwrap();
        let (server, starts) = (folder.path().join("llama-server"), folder.path().join("starts"));
        fs::write(&server, format!("#!/bin/sh\necho start >> '{}'\nexec sleep 60\n", starts.display())).unwrap();
        fs::set_permissions(&server, fs::Permissions::from_mode(0o755)).unwrap();
        let mut texts = Texts::new(folder.path().into()).unwrap();
        texts.tools = OnceCell::new_with(Some(Tools::new(folder.path())));
        let texts = Arc::new(texts);
        let local = Local::new(texts.clone(), 512, Vec::new(), Duration::from_secs(60));
        let ask = || {
            let local = local.clone();
            texts.runtime.spawn(async move { local.model(Path::new("model.gguf")).await.map(drop) })
        };
        for _ in 0..5 {
            let asked = ask();
            sleep(Duration::from_millis(200));
            asked.abort();
        }
        assert_eq!(fs::read_to_string(&starts).unwrap(), "start\n");
    }
}
