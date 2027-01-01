//! The real microphone, call app and models for a Call.
use super::{Answer, Failure, Input, Now, Parts, Pressure, Question, TextModel, Update, live::TOKENS, sound::read};
use crate::{
    engine::{self, Log},
    state::{Cloud, Secret},
    texts::{Local, Texts},
};
use futures::channel::mpsc::UnboundedSender;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::NSString;
use std::{
    collections::HashMap,
    fs, io,
    ops::Range,
    path::PathBuf,
    sync::{Arc, Mutex, mpsc::Sender},
    thread,
    time::{Duration, SystemTime},
};
use steno_core::{SAMPLE_RATE, clean::INSTRUCTIONS, transcript::SourceId};
use steno_mac::{
    apple_model::{self, Answering},
    call::{Recording, clear_again},
};
use steno_speech::{Client, Company, Delay, Event, JobId, ModelFile, Ready, Settings};
use steno_store::{Audio, CallId, Gap, Store};
use steno_text::{ANTHROPIC, Harness, Message, Model, Prompt, RUNNING, Request, Role, Task};
use tokio::task::AbortHandle;

/// A model that nobody asked anything for this long leaves memory. The Notes ask about once a minute.
const IDLE: Duration = Duration::from_secs(180);

/// The Call whose sound the speech models can hear again from the disk.
pub type Older = Arc<Mutex<Option<(Store, CallId, Again)>>>;

/// The last sound that was read for them. They ask for it in small pieces, and taking the echo out needs what is around it.
pub type Again = Option<(CallId, SourceId, u64, Vec<f32>)>;

pub struct Mac {
    inbox: Sender<Input>,
    engine: Sender<engine::Input>,
    window: UnboundedSender<engine::Update>,
    models: PathBuf,
    speech: Arc<Client>,
    /// The model for words.
    words: PathBuf,
    older: Older,
    /// With its model for words, which is for the streams that begin meanwhile.
    recording: Option<(Recording, Ready)>,
    streams: HashMap<u64, JobId>,
    /// What Apple's model answers now.
    cleaning: HashMap<u64, Answering>,
    thinker: Thinker,
    now: Option<Now>,
    needs_memory: bool,
}

/// What a real Call needs from the rest of the app.
pub struct Links {
    pub inbox: Sender<Input>,
    pub engine: Sender<engine::Input>,
    pub window: UnboundedSender<engine::Update>,
    pub models: PathBuf,
    pub speech: Arc<Client>,
    pub texts: Arc<Texts>,
    pub older: Older,
    pub log: Log,
}

impl Mac {
    pub fn new(links: Links, words: PathBuf, servers: Vec<String>) -> Self {
        let Links { inbox, engine, window, models, speech, texts, older, log } = links;
        let thinker = Thinker::new(texts, servers, log, inbox.clone());
        let (streams, cleaning) = Default::default();
        Self {
            inbox,
            engine,
            window,
            models,
            speech,
            words,
            older,
            recording: None,
            streams,
            cleaning,
            thinker,
            now: None,
            needs_memory: false,
        }
    }

    fn file(&self, file: &ModelFile) -> PathBuf {
        self.models.join(file.name())
    }
}

/// Reads what the speech client doesn't have any more. Only a Call keeps its sound for that, and hears what is damaged.
pub fn read_older(older: &Older, source: SourceId, range: &Range<u64>, calls: &Sender<Input>) -> io::Result<Vec<f32>> {
    /// Ten seconds.
    const PIECE: u64 = 10 * SAMPLE_RATE as u64;
    let mut older = older.lock().expect("no panic inside");
    let (store, call, again) = older.as_mut().ok_or(io::ErrorKind::NotFound)?;
    let find = |again: &Again| {
        let (of, there, start, samples) = again.as_ref()?;
        let place = |at: u64| at.checked_sub(*start).map(|at| at as usize);
        let is_same = (*of, *there) == (*call, source);
        samples.get(place(range.start)?..place(range.end)?).filter(|_| is_same).map(<[f32]>::to_vec)
    };
    if let Some(samples) = find(again) {
        return Ok(samples);
    }
    let recorded = store.listen(Audio::Call(*call, source)).map_err(io::Error::other)?.map_or(0, |sound| sound.end());
    let end = (range.start + PIECE).min(recorded).max(range.end);
    let (samples, damaged) = read(store, *call, source, &(range.start..end), clear_again).map_err(io::Error::other)?;
    for gap in damaged {
        let _ = calls.send(Input::Damaged(*call, Gap { source: Some(source), gap }));
    }
    let wanted = samples[..(range.end - range.start) as usize].to_vec();
    *again = Some((*call, source, range.start, samples));
    Ok(wanted)
}

/// Says that a recording is over, once the last sound came out and its callback goes away.
struct Ended(Sender<Input>, u64);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.send(Input::Stopped(self.1));
    }
}

impl Parts for Mac {
    fn time(&self) -> SystemTime {
        SystemTime::now()
    }

    fn record(&mut self, call: u64, app: Option<&str>) -> Result<u64, steno_mac::Error> {
        // Ready before the first word.
        let ready = self.speech.load(self.words.clone());
        let ended = Ended(self.inbox.clone(), call);
        let hear = move |event| drop(ended.0.send(Input::Sound { call: ended.1, event }));
        let recording = Recording::start(None, app.map(str::to_owned), hear)?;
        let began = recording.began();
        self.recording = Some((recording, ready));
        Ok(began)
    }

    fn stop_recording(&mut self, at: u64) {
        // It waits for the last sound.
        if let Some((recording, _)) = self.recording.take() {
            thread::spawn(move || recording.stop(at));
        }
    }

    fn is_open(&self, app: &str) -> bool {
        !NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(app)).is_empty()
    }

    fn clear_again(&self, microphone: &[f32], app: &[f32]) -> Vec<f32> {
        clear_again(microphone, app)
    }

    fn tells_people_apart(&self) -> bool {
        self.file(&ModelFile::SPEAKERS).exists()
    }

    fn listen(&mut self, stream: u64, (call, source): (CallId, SourceId), is_several: bool, from: u64) {
        if let Some((_, current, _)) = &mut *self.older.lock().expect("no panic inside") {
            *current = call;
        }
        let company = if is_several {
            Company::Several { speakers: self.file(&ModelFile::SPEAKERS) }
        } else {
            Company::Alone { voice: self.file(&ModelFile::VOICE) }
        };
        let words = self.words.clone();
        let settings =
            Settings { words, delay: Delay::Long, spoken: engine::mac::languages(), terms: Vec::new(), company };
        self.streams.insert(stream, self.speech.listen(source, settings, from, 0));
    }

    fn hear(&mut self, stream: u64, samples: &[f32]) {
        if let Some(job) = self.streams.get(&stream) {
            self.speech.hear(*job, samples);
        }
    }

    fn finish(&mut self, stream: u64) {
        if let Some(job) = self.streams.get(&stream) {
            self.speech.finish(*job);
        }
    }

    fn forget(&mut self, stream: u64) {
        if let Some(job) = self.streams.remove(&stream) {
            self.speech.cancel(job);
        }
    }

    fn speech(&mut self, event: Event) -> Option<Input> {
        let stream = |job: JobId| self.streams.iter().find(|(_, there)| **there == job).map(|(stream, _)| *stream);
        match event {
            Event::Heard { job, heard } => Some(Input::Heard { stream: stream(job)?, heard }),
            Event::Finished { job, .. } | Event::Failed { job, .. } => {
                let stream = stream(job)?;
                self.streams.remove(&stream);
                Some(Input::Ended { stream, is_whole: matches!(event, Event::Finished { .. }) })
            }
            _ => None,
        }
    }

    fn language(&mut self, text: &str) -> Option<String> {
        engine::mac::language(text)
    }

    fn clean(&mut self, ask: u64, prompt: String) {
        let inbox = self.inbox.clone();
        let answer = apple_model::ask(INSTRUCTIONS, &prompt, move |answer| {
            let _ = inbox.send(Input::Cleaned { ask, answer: answer.ok() });
        });
        // The one before it is done.
        self.cleaning = HashMap::from([(ask, answer)]);
    }

    fn ask(&mut self, ask: u64, model: &TextModel, question: Question) {
        self.thinker.ask(ask, model.clone(), question);
    }

    fn stop(&mut self, ask: u64) {
        if self.cleaning.remove(&ask).is_none() {
            self.thinker.stop(ask);
        }
    }

    fn use_servers(&mut self, servers: Vec<String>) {
        self.thinker.local.leave();
        self.thinker.local = local(&self.thinker.texts, servers);
    }

    fn use_speech(&mut self, model: PathBuf) {
        self.words = model;
    }

    fn pressure(&self) -> Pressure {
        pressure()
    }

    fn show(&mut self, update: Update) {
        match update {
            Update::Page(call, change) => drop(self.window.unbounded_send(engine::Update::Call(call, change))),
            // This comes after everything that happens, and mostly says the same.
            Update::Now(now) => {
                if now != self.now {
                    self.now.clone_from(&now);
                    let _ = self.engine.send(engine::Input::Call(now));
                }
            }
            Update::NeedsMemory(needs) => {
                if std::mem::replace(&mut self.needs_memory, needs) != needs {
                    let _ = self.engine.send(engine::Input::CallNeedsMemory(needs));
                }
            }
            Update::Saved(call) => drop(self.engine.send(engine::Input::CallSaved(call))),
            Update::NotStarted(error) => drop(self.engine.send(engine::Input::CallNotStarted(error))),
            Update::Unsaved(call) => drop(self.engine.send(engine::Input::CallUnsaved(call))),
            Update::Left => drop(self.engine.send(engine::Input::CallsLeft)),
        }
    }
}

/// How short macOS is of memory now.
pub fn pressure() -> Pressure {
    let (mut level, mut size) = (0_i32, size_of::<i32>());
    // SAFETY: the name is a text, and `level` has room for the number that this one gives.
    let result = unsafe {
        let level = (&raw mut level).cast();
        libc::sysctlbyname(c"kern.memorystatus_vm_pressure_level".as_ptr(), level, &mut size, std::ptr::null_mut(), 0)
    };
    match level {
        2 if result == 0 => Pressure::Some,
        4 if result == 0 => Pressure::Much,
        _ => Pressure::None,
    }
}

fn local(texts: &Arc<Texts>, servers: Vec<String>) -> Local {
    Local::new(texts.clone(), TOKENS as u32, servers, IDLE)
}

/// Asks text models, on threads of its own.
struct Thinker {
    texts: Arc<Texts>,
    local: Local,
    asked: HashMap<u64, AbortHandle>,
    log: Arc<Log>,
    inbox: Sender<Input>,
}

impl Thinker {
    fn new(texts: Arc<Texts>, servers: Vec<String>, log: Log, inbox: Sender<Input>) -> Self {
        let local = local(&texts, servers);
        Self { texts, local, asked: HashMap::new(), log: Arc::new(log), inbox }
    }

    fn ask(&mut self, ask: u64, model: TextModel, question: Question) {
        self.asked.retain(|_, asked| !asked.is_finished());
        let (texts, local) = (self.texts.clone(), self.local.clone());
        let (inbox, log) = (self.inbox.clone(), self.log.clone());
        let work = self.texts.runtime.spawn(async move {
            let answer = match model {
                TextModel::Local(file) => {
                    let answer = match local.model(&file).await {
                        Ok(model) => model.ask(request(question)).finish().await,
                        Err(error) => Err(error),
                    };
                    local.leave_later();
                    answer.map(|answer| Answer { text: answer.text, is_cut_off: answer.cut_off, misses_project: false })
                }
                TextModel::Cloud(cloud, key) => ask_cloud(&cloud, &key, question).await,
                TextModel::ClaudeCode => ask_harness(Harness::claude(texts.tools().await), question).await,
                TextModel::Codex => ask_harness(Harness::codex(texts.tools().await), question).await,
            };
            let answer = answer.map_err(|error| {
                log.write(&format!("a text model gives no answer: {error}"));
                failure(&error)
            });
            let _ = inbox.send(Input::Answered { ask, answer });
        });
        self.asked.insert(ask, work.abort_handle());
    }

    /// Also gives the memory of the local model back, because that is why an answer is mostly not wanted any more.
    fn stop(&mut self, ask: u64) {
        let Some(asked) = self.asked.remove(&ask).filter(|asked| !asked.is_finished()) else { return };
        asked.abort();
        self.local.leave();
    }
}

fn request(Question { system, text, schema, max_tokens, .. }: Question) -> Request {
    let messages = vec![Message { role: Role::User, text }];
    Request { prompt: Prompt::Chat { system, messages, schema }, max_tokens }
}

/// Asks the owner's own coding agent. Without a folder that the owner picked it gets two empty ones, because everything that it
/// needs is in the question.
async fn ask_harness(
    harness: Result<Harness, steno_text::Error>,
    Question { system, text, schema, project: picked, .. }: Question,
) -> Result<Answer, steno_text::Error> {
    let harness = harness?;
    let folder = tempfile::tempdir()?;
    let [empty, drafts] = ["project", "drafts"].map(|name| folder.path().join(name));
    fs::create_dir(&empty)?;
    fs::create_dir(&drafts)?;
    let is_picked = picked.is_some();
    let project = match picked {
        Some(picked) => readable(picked, folder.path().canonicalize()?).await,
        None => None,
    };
    let misses_project = is_picked && project.is_none();
    let how = match &schema {
        Some(schema) => {
            // Asked to follow a schema, some models put their answer inside a copy of it.
            format!(
                "Answer with nothing but the JSON data itself, not the schema. This schema says which fields it has:\n{schema}"
            )
        }
        None => "Answer with nothing but the document itself.".into(),
    };
    let tools = match &project {
        Some(project) => format!(
            "The folder {} has the files of the project that this is about. You can use them as well. Read only what the document \
             needs, and write no files.",
            project.display()
        ),
        None => "Use no tools and write no files.".into(),
    };
    let prompt = format!("{system}\n\n{tools} {how}\n\n{text}");
    let task = Task { prompt, project: project.unwrap_or(empty), drafts, model: None, conversation: None };
    let answer = harness.ask(task).finish().await?;
    let text = without_fence(&answer.text, schema.is_some()).to_owned();
    Ok(Answer { text, is_cut_off: answer.cut_off, misses_project })
}

/// Asks the owner's own model at a service. Everything private is hidden in the question already.
async fn ask_cloud(cloud: &Cloud, key: &Secret, question: Question) -> Result<Answer, steno_text::Error> {
    /// Some models think first, and that counts too. What they don't use costs nothing.
    const LEAST: u32 = 8_000;
    if key.0.is_empty() {
        return Err(steno_text::Error::SignIn);
    }
    let model = match &cloud.address {
        None => Model::anthropic(ANTHROPIC, &key.0, &cloud.model),
        Some(address) => Model::openai(address, Some(&key.0), &cloud.model),
    }?;
    let is_json = question.schema.is_some();
    let question = Question { max_tokens: question.max_tokens.max(LEAST), ..question };
    let answer = model.ask(request(question)).finish().await?;
    let text = without_fence(&answer.text, is_json).to_owned();
    Ok(Answer { text, is_cut_off: answer.cut_off, misses_project: false })
}

fn failure(error: &steno_text::Error) -> Failure {
    use steno_text::Error::*;
    match error {
        TooLong => Failure::TooLong,
        SignIn => Failure::SignIn,
        Limit => Failure::Limit,
        NoModel => Failure::NoModel,
        Unreachable | Silent | BrokenOff => Failure::NoConnection,
        _ => Failure::Other,
    }
}

/// The real place of a folder, when it can be read. A disk elsewhere can take for ever to say that. One with `ours` in it, such
/// as the whole disk, would also let the agent write there, so it doesn't count.
async fn readable(folder: PathBuf, ours: PathBuf) -> Option<PathBuf> {
    const PATIENCE: Duration = Duration::from_secs(5);
    let look = tokio::task::spawn_blocking(move || {
        let folder = folder.canonicalize().ok()?;
        fs::read_dir(&folder).ok()?;
        (!ours.starts_with(&folder)).then_some(folder)
    });
    tokio::time::timeout(PATIENCE, look).await.ok()?.ok()?
}

/// The answer without the code fence or the words that an agent likes to put around it.
fn without_fence(text: &str, is_json: bool) -> &str {
    if is_json {
        let (start, end) = (text.find('{').unwrap_or(0), text.rfind('}').map_or(text.len(), |end| end + 1));
        return text.get(start..end).unwrap_or(text);
    }
    let text = text.trim();
    let inside = text.strip_prefix("```").and_then(|text| text.split_once('\n')?.1.strip_suffix("```"));
    inside.map_or(text, str::trim)
}

/// The llama servers that Calls may use. Only an address on this Mac counts, because nothing is hidden from a model there.
pub fn servers(server: &crate::state::Server) -> Vec<String> {
    use crate::state::Server::*;
    match server {
        Automatic => RUNNING.map(str::to_owned).into(),
        Own => Vec::new(),
        Other(address) => steno_text::on_this_computer(address.trim_end_matches('/').trim_end_matches("/v1")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn an_answer_loses_what_an_agent_puts_around_it() {
        assert_eq!(without_fence("Here it is:\n```json\n{\"a\": {}}\n```", true), "{\"a\": {}}");
        assert_eq!(without_fence("```markdown\n# Mail\n\nHi\n```\n", false), "# Mail\n\nHi");
        assert_eq!(without_fence("Use `x`.\n\n```\ncode\n```", false), "Use `x`.\n\n```\ncode\n```");
    }

    /// Asks a made-up service on this Mac, which answers this. Gives what it got, too.
    fn asked_cloud(status: u16, answer: &str, key: &str) -> (Result<Answer, steno_text::Error>, String) {
        use std::io::{Read, Write};
        let service = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", service.local_addr().unwrap());
        let head =
            format!("HTTP/1.1 {status} x\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{answer}");
        let got = thread::spawn(move || {
            service.set_nonblocking(true).unwrap();
            let began = std::time::Instant::now();
            let mut client = loop {
                match service.accept() {
                    Ok((client, _)) => break client,
                    Err(_) if began.elapsed() > Duration::from_secs(1) => return String::new(),
                    Err(_) => thread::sleep(Duration::from_millis(5)),
                }
            };
            client.set_nonblocking(false).unwrap();
            let (mut got, mut part) = (Vec::new(), [0; 4096]);
            while !got.ends_with(b"}") {
                let count = client.read(&mut part).unwrap();
                got.extend_from_slice(&part[..count]);
            }
            client.write_all(head.as_bytes()).unwrap();
            String::from_utf8(got).unwrap()
        });
        let cloud = Cloud { address: Some(address), model: "big".into() };
        let question = Question {
            system: "Write".into(),
            text: "Hi [person 1]".into(),
            schema: None,
            max_tokens: 9,
            project: None,
        };
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let answer = runtime.block_on(ask_cloud(&cloud, &Secret(key.into()), question));
        (answer, got.join().unwrap())
    }

    #[test]
    fn a_cloud_model_answers_or_says_why_not() {
        let hello = r#"data: {"choices":[{"delta":{"content":"Hello"},"finish_reason":"stop"}]}"#;
        let (answer, got) = asked_cloud(200, &format!("{hello}\n\ndata: [DONE]\n\n"), "sk-made-up");
        assert_eq!(answer.unwrap_or_else(|error| panic!("{error}")).text, "Hello");
        assert!(
            got.to_lowercase().contains("authorization: bearer sk-made-up") && got.contains("Hi [person 1]"),
            "{got}"
        );
        assert!(got.contains(r#""model":"big""#) && got.contains("8000"), "{got}");
        for (status, why) in [
            (401, Failure::SignIn),
            (402, Failure::Limit),
            (429, Failure::Limit),
            (404, Failure::NoModel),
            (500, Failure::Other),
        ] {
            let error =
                asked_cloud(status, r#"{"error":{"message":"sk-made-up and Hi"}}"#, "sk-made-up").0.err().unwrap();
            assert_eq!(failure(&error), why, "{status}");
            assert!(!format!("{error} {error:?}").contains("sk-made-up"), "{error:?}");
        }
        // Without a key, nothing goes out at all.
        let (answer, got) = asked_cloud(200, hello, "");
        assert_eq!((failure(&answer.err().unwrap()), got.as_str()), (Failure::SignIn, ""));
        assert_eq!(failure(&steno_text::Error::Unreachable), Failure::NoConnection);
    }

    /// A made-up agent that says in which folder it is, what is there and what it was told.
    fn asked(project: Option<PathBuf>) -> (Answer, String) {
        let folder = tempfile::tempdir().unwrap();
        let (text, program) = (folder.path().join("text"), folder.path().join("claude"));
        let play = r#"#!/bin/sh
read -r line; printf "%s" "$line" > "$(dirname "$0")/told"
printf '{"type":"stream_event","event":{"delta":{"text":"%s: %s"}}}\n' "$(pwd -P)" "$(ls | tr '\n' ' ')"
echo '{"type":"result","is_error":false}'; read -r line"#;
        fs::write(&text, play).unwrap();
        // Another program makes it, so that no other test has it open for writing when it starts.
        let made = std::process::Command::new("install").args(["-m", "755"]).args([&text, &program]).status();
        assert!(made.unwrap().success());
        let tools = steno_text::Tools::new(format!("{}:/usr/bin:/bin", folder.path().display()));
        let question = Question { system: "Write".into(), text: "Hi".into(), schema: None, max_tokens: 9, project };
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let answer = runtime.block_on(ask_harness(Harness::claude(&tools), question)).unwrap_or_else(|e| panic!("{e}"));
        (answer, fs::read_to_string(folder.path().join("told")).unwrap())
    }

    #[test]
    fn an_agent_is_in_the_folder_that_the_owner_picked_or_in_an_empty_one() {
        let project = tempfile::tempdir().unwrap();
        fs::write(project.path().join("plan.txt"), "Tuesday").unwrap();
        let (answer, told) = asked(Some(project.path().into()));
        let place = project.path().canonicalize().unwrap();
        assert_eq!((answer.text, answer.misses_project), (format!("{}: plan.txt", place.display()), false));
        assert!(told.contains("Read only what") && !told.contains("Use no tools"), "{told}");
        assert_eq!(fs::read_dir(project.path()).unwrap().count(), 1, "nothing new is in it");

        let gone = project.path().join("gone");
        let locked = project.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
        // The whole disk has the folder for drafts in it, so the agent could write there.
        for (picked, misses) in [(None, false), (Some(gone), true), (Some(locked), true), (Some("/".into()), true)] {
            let (answer, told) = asked(picked.clone());
            assert!(answer.text.ends_with("/project:"), "{picked:?}: {}", answer.text);
            assert_eq!(answer.misses_project, misses, "{picked:?}");
            assert!(told.contains("Use no tools"), "{told}");
        }
    }

    #[test]
    fn a_server_gets_its_bare_address_and_another_computer_gets_nothing() {
        let other = |address: &str| servers(&crate::state::Server::Other(address.into()));
        assert_eq!(other("http://localhost:8080/v1/"), ["http://127.0.0.1:8080", "http://[::1]:8080"]);
        assert_eq!(other("http://192.168.1.20:8080/v1/"), [""; 0]);
    }
}
