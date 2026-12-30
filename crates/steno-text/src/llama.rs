use std::{
    env, fs, io,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use reqwest::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    process::{Child, Command},
    time::sleep,
};

use crate::{
    Error, Model, Prompt, Request, Tools, http, openai,
    reply::{Link, text},
};

/// Where a llama server usually runs: its own default port, and the one from before.
pub const RUNNING: [&str; 2] = ["http://127.0.0.1:9931", "http://127.0.0.1:8080"];

/// The official release that Steno downloads when the computer has no `llama-server`, and the SHA-256 of each file.
const RELEASE: &str = "b13805";
const RELEASES: [(&str, &str, &str, &str); 3] = [
    ("macos", "aarch64", "macos-arm64", "5b5650479549b1f7d0d0a72d3155908a367d853402b3793b78609d8e15c6841b"),
    ("linux", "x86_64", "ubuntu-x64", "6c2631f792b1e86b9da1f8b9863b8013029a0a435f6091ce5f2c0c598261fad4"),
    ("linux", "aarch64", "ubuntu-arm64", "85e09dc2a07146a566c801566b8dc3a3f5461b163ee95e4d1c32ab0abfd6af36"),
];

/// How long a server gets to say what it is. It is on this computer or nearby.
const HELLO: Duration = Duration::from_secs(2);
/// How long a llama server gets to answer a question about itself. It can be busy with somebody's long text.
const ANSWER: Duration = Duration::from_secs(30);
/// How long a model gets to load.
const LOADING: Duration = Duration::from_secs(180);
const LOOK_EVERY: Duration = Duration::from_millis(100);

/// Runs `llama-server` and ends it when its own stdin closes. That happens when Steno lets go of it, and also when
/// Steno crashes, because then the system closes it.
const GUARD: &str = r#"
exec 3<&0
"$@" 3<&- </dev/null & server=$!
(read -r _ <&3; kill -9 $server) & guard=$!
wait $server
kill $guard"#;

/// The local model to open, and where to look for it.
pub struct Llama {
    /// The GGUF file. A server that already runs has the same model when its file has the same name.
    pub model: PathBuf,
    /// The Adapter that [`Prompt::Continue`](crate::Prompt::Continue) uses.
    pub adapter: Option<PathBuf>,
    /// How much text has to fit, in tokens. More than the model was made for is [`Error::TooLong`].
    pub context: u32,
    /// Servers to look at before Steno starts its own, normally [`RUNNING`]. Empty to always start one.
    pub running: Vec<String>,
    /// Whether Steno may start its own server.
    pub start: bool,
    /// Where a downloaded `llama-server` is kept.
    pub folder: PathBuf,
}

/// A server that has the model loaded.
pub(crate) struct Server {
    api: openai::Server,
    /// The scale of every Adapter on the server, for each kind of prompt.
    with_adapter: Value,
    without_adapter: Value,
    /// Only for a server that Steno started. Dropping it closes its stdin, and that ends the server.
    _own: Option<Child>,
}

impl Llama {
    /// Finds a server that has this model or can load it, and otherwise starts one. Can take minutes: a model has to
    /// load, and `llama-server` may have to be downloaded.
    ///
    /// Steno never stops a server that it didn't start.
    pub async fn open(self, tools: &Tools) -> Result<Model, Error> {
        let client = http::local()?;
        for address in &self.running {
            if let Some(server) = self.use_running(&client, address).await {
                return Ok(Model::from_llama(server));
            }
        }
        if !self.start {
            return Err(Error::NoModel);
        }
        let program = match tools.find("llama-server") {
            Some(program) => program,
            None => download(&self.folder).await?,
        };
        Ok(Model::from_llama(self.start_own(&client, &program).await?))
    }

    /// `None` when something else answers there, or when the server doesn't have the model and can't load it.
    async fn use_running(&self, client: &Client, address: &str) -> Option<Server> {
        let props = props(client, address).await?;
        let name = if props["role"] == "router" {
            self.load(client, address).await?
        } else if self.is_model(&props["model_path"]) {
            text(&props["model_path"]).into()
        } else {
            return None;
        };
        let server = Connection { client, address, key: None, model: &name };
        if !server.fits(self.context).await? {
            return None;
        }
        server.open(self.adapter.as_deref(), None).await
    }

    /// Asks a shared service for the model, and waits until it is there.
    async fn load(&self, client: &Client, address: &str) -> Option<String> {
        let models = format!("{address}/models");
        let mut asked = false;
        let start = Instant::now();
        while start.elapsed() < LOADING {
            let list: Value = client.get(&models).timeout(ANSWER).send().await.ok()?.json().await.ok()?;
            let model = list["data"].as_array()?.iter().find(|model| {
                let args = model["status"]["args"].as_array().into_iter().flatten();
                [&model["id"], &model["path"]].into_iter().chain(args).any(|name| self.is_model(name))
            })?;
            let name = text(&model["id"]);
            match text(&model["status"]["value"]) {
                "loaded" | "sleeping" => return Some(name.into()),
                "unloaded" if asked && model["status"]["failed"] == true => return None,
                "unloaded" if !asked => {
                    asked = true;
                    let call = client.post(format!("{models}/load")).json(&json!({ "model": name }));
                    call.timeout(LOADING).send().await.ok()?.error_for_status().ok()?;
                }
                _ => {}
            }
            sleep(LOOK_EVERY).await;
        }
        None
    }

    fn is_model(&self, name: &Value) -> bool {
        let name = text(name);
        !name.is_empty()
            && (Path::new(name).file_name() == self.model.file_name() || self.model.file_stem() == Some(name.as_ref()))
    }

    async fn start_own(&self, client: &Client, program: &Path) -> Result<Server, Error> {
        // Free now, and nobody else takes it in the moment until the server does.
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port().to_string();
        // Keeps other programs and web pages out, which can reach a local port too.
        let mut key = [0; 16];
        getrandom::fill(&mut key).map_err(io::Error::from)?;
        let key = hex(&key);

        let mut command = Command::new("/bin/sh");
        command.args(["-c", GUARD, "sh"]).arg(program).arg("--model").arg(&self.model);
        command.args(["--host", "127.0.0.1", "--port", &port, "--ctx-size", &self.context.to_string()]);
        // Two requests at a time, so that Tab doesn't wait for Notes. They share one memory, and each can use all of it.
        command.args(["--parallel", "2", "--kv-unified", "--offline", "--no-webui"]);
        // It keeps up to 8 GB of earlier prompts otherwise, and that is all the memory some computers have.
        command.args(["--cache-ram", "0"]);
        if let Some(adapter) = &self.adapter {
            command.arg("--lora").arg(adapter).arg("--lora-init-without-apply");
        }
        // Settings that the owner made for a server of their own.
        for (name, _) in env::vars_os().filter(|(name, _)| name.as_encoded_bytes().starts_with(b"LLAMA_ARG_")) {
            command.env_remove(name);
        }
        // In the environment, because everybody can see arguments. Output can hold prompts, so it goes nowhere.
        command.env("LLAMA_API_KEY", &key).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = command.spawn()?;

        let address = format!("http://127.0.0.1:{port}");
        let start = Instant::now();
        while start.elapsed() < LOADING {
            if child.try_wait()?.is_some() {
                return Err(Error::NoStart);
            }
            let health = client.get(format!("{address}/health")).timeout(HELLO).send().await;
            if health.is_ok_and(|health| health.status().is_success()) {
                let server = Connection { client, address: &address, key: Some(&key), model: "" };
                // The server quietly takes less than it was asked for when the model can't have that much.
                if !server.fits(self.context).await.ok_or(Error::NoStart)? {
                    return Err(Error::TooLong);
                }
                return server.open(self.adapter.as_deref(), Some(child)).await.ok_or(Error::NoStart);
            }
            sleep(LOOK_EVERY).await;
        }
        Err(Error::Silent)
    }
}

impl Server {
    pub async fn ask(&self, request: Request, link: &mut Link) -> Result<bool, Error> {
        let adapters = match request.prompt {
            Prompt::Continue(_) => &self.with_adapter,
            Prompt::Chat { .. } => &self.without_adapter,
        };
        // The likeliest words, so that the same text gives the same answer, and no thinking first: a small model gains
        // little by it, and the owner waits.
        let extra = json!({ "temperature": 0, "chat_template_kwargs": { "enable_thinking": false }, "lora": adapters });
        self.api.ask(request, Some(extra), link).await
    }
}

/// A llama server, and the model to ask it for.
struct Connection<'a> {
    client: &'a Client,
    address: &'a str,
    key: Option<&'a str>,
    model: &'a str,
}

impl Connection<'_> {
    async fn get(&self, path: &str) -> Option<Value> {
        let mut call = self.client.get(format!("{}/{path}", self.address)).query(&[("model", self.model)]);
        if let Some(key) = self.key {
            call = call.bearer_auth(key);
        }
        call.timeout(ANSWER).send().await.ok()?.error_for_status().ok()?.json().await.ok()
    }

    /// Whether one request can hold `context` tokens. A shared service only knows this once the model is loaded.
    async fn fits(&self, context: u32) -> Option<bool> {
        Some(self.get("props").await?["default_generation_settings"]["n_ctx"].as_u64()? >= context.into())
    }

    /// `None` when the server lacks the Adapter.
    async fn open(self, adapter: Option<&Path>, own: Option<Child>) -> Option<Server> {
        let loaded = self.get("lora-adapters").await?;
        let loaded = loaded.as_array()?;
        let wanted = |one: &Value| adapter.is_some_and(|adapter| Path::new(text(&one["path"])) == adapter);
        if adapter.is_some() && !loaded.iter().any(wanted) {
            return None;
        }
        // Names every Adapter, because the server applies its own settings to the ones that a request leaves out.
        let scales = |on: bool| {
            loaded.iter().map(|one| json!({ "id": one["id"], "scale": u8::from(on && wanted(one)) })).collect()
        };
        Some(Server {
            api: openai::Server::with(self.client.clone(), &format!("{}/v1", self.address), self.key, self.model),
            with_adapter: scales(true),
            without_adapter: scales(false),
            _own: own,
        })
    }
}

/// What a llama server says about itself, or `None` when something else answers. Waits for one that is still loading.
async fn props(client: &Client, address: &str) -> Option<Value> {
    let start = Instant::now();
    loop {
        let response = client.get(format!("{address}/props")).timeout(HELLO).send().await.ok()?;
        let loading = response.status() == 503;
        let props: Value = response.json().await.ok()?;
        if !loading {
            return props["build_info"].is_string().then_some(props);
        }
        if props["error"]["type"] != "unavailable_error" || start.elapsed() > LOADING {
            return None;
        }
        sleep(LOOK_EVERY).await;
    }
}

/// Gets the official `llama-server` for this computer, once.
async fn download(folder: &Path) -> Result<PathBuf, Error> {
    let program = folder.join(format!("llama-{RELEASE}/llama-server"));
    if program.exists() {
        return Ok(program);
    }
    let here = (env::consts::OS, env::consts::ARCH);
    let release = RELEASES.iter().find(|(system, chip, ..)| (*system, *chip) == here);
    let (_, _, name, hash) = release.ok_or(Error::NotInstalled("llama-server"))?;
    let url =
        format!("https://github.com/ggml-org/llama.cpp/releases/download/{RELEASE}/llama-{RELEASE}-bin-{name}.tar.gz");
    let archive = http::check(http::remote()?.get(url).send().await?).await?.bytes().await?;
    let folder = folder.to_owned();
    let unpacked = tokio::task::spawn_blocking(move || unpack(&archive, hash, &folder)).await;
    unpacked.map_err(io::Error::from)??;
    Ok(program)
}

/// Checks the archive and unpacks it into `folder`, whole or not at all.
fn unpack(archive: &[u8], hash: &str, folder: &Path) -> Result<(), Error> {
    if hex(&Sha256::digest(archive)) != hash {
        return Err(Error::WrongDownload);
    }
    let name = format!("llama-{RELEASE}");
    let half = folder.join(format!("{name}.part"));
    let _ = fs::remove_dir_all(&half);
    tar::Archive::new(flate2::read::GzDecoder::new(archive)).unpack(&half)?;
    fs::rename(half.join(&name), folder.join(&name))?;
    fs::remove_dir_all(half)?;
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Proves that a tampered or broken download never ends up on the disk.
    #[test]
    fn a_wrong_download_is_refused() {
        let folder = env::temp_dir().join(format!("steno-text-{}", std::process::id()));
        assert!(matches!(unpack(b"not it", RELEASES[0].3, &folder), Err(Error::WrongDownload)));
        assert!(!folder.exists());
    }
}
