use std::{
    collections::HashMap,
    io::{self, Read, Write},
    path::PathBuf,
    process,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

use transcribe_cpp::{Backend, Model};

use crate::{
    Heard, Listener, RecordingModel, Result, load,
    message::{self, FromHelper, ToHelper, VERSION},
};

type Out<W> = Arc<Mutex<W>>;
type Models = Arc<Mutex<HashMap<PathBuf, Model>>>;

/// Runs the models for a [`Client`](crate::Client) until the app closes `input`. This is all that the helper program
/// does.
///
/// A model that fails while it listens takes the whole program down on purpose. The client then starts a new one and
/// sends the audio again.
pub fn serve(mut input: impl Read, mut output: impl Write + Send + 'static) -> io::Result<()> {
    std::panic::set_hook(Box::new(|panic| stop(&format!("panic at {:?}", panic.location()))));
    output.write_all(&VERSION.to_le_bytes())?;
    output.flush()?;
    if message::read_number(&mut input)? != VERSION {
        return Err(io::Error::other("the app and its speech helper have different versions"));
    }
    let out = Arc::new(Mutex::new(output));
    let mut runs: HashMap<u64, Sender<Work>> = HashMap::new();
    // Holding a model keeps its file in memory and its graphics code compiled, so that a stream starts at once.
    let models: Models = Arc::default();
    loop {
        let message = match message::read(&mut input) {
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            message => message?,
        };
        let out = out.clone();
        let pass = |run, work| {
            // Its thread is gone when it couldn't start, and the client knows that by now.
            runs.get(&run).map(|thread| thread.send(work));
        };
        match message {
            ToHelper::Load(model) => {
                let models = models.clone();
                thread::spawn(move || {
                    send(&out, &FromHelper::Loading(model.clone()));
                    let answer = match load(&model, Backend::Auto) {
                        Ok(loaded) => {
                            models.lock().unwrap().insert(model.clone(), loaded);
                            FromHelper::Loaded(model)
                        }
                        Err(error) => FromHelper::LoadFailed { model, reason: error.to_string() },
                    };
                    send(&out, &answer);
                });
            }
            ToHelper::Unload(model) => drop(models.lock().unwrap().remove(&model)),
            ToHelper::Start { run, source, settings, from, words_from } => {
                let (work, waiting) = channel();
                runs.insert(run, work);
                thread::spawn(move || {
                    match Listener::start(source, &settings, from, words_from) {
                        Ok(listener) => listen(run, listener, waiting, &out),
                        Err(error) => send(&out, &FromHelper::Failed { run, reason: error.to_string() }),
                    };
                });
            }
            ToHelper::Transcribe { run, model, language, terms, length } => {
                let (work, waiting) = channel();
                runs.insert(run, work);
                let models = models.clone();
                thread::spawn(move || {
                    let Some(samples) = collect(run, length, &waiting, &out) else { return };
                    let ready = models.lock().unwrap().get(&model).cloned();
                    let recording = ready.map_or_else(|| RecordingModel::load(&model), RecordingModel::new);
                    let tokens =
                        recording.and_then(|mut model| model.transcribe(&samples, language.as_deref(), &terms));
                    let answer = match tokens {
                        Ok(tokens) => FromHelper::Transcribed { run, tokens },
                        Err(error) => FromHelper::Failed { run, reason: error.to_string() },
                    };
                    send(&out, &answer);
                });
            }
            ToHelper::Audio { run, samples, .. } => pass(run, Work::Hear(samples)),
            ToHelper::StartAfresh(run) => pass(run, Work::StartAfresh),
            ToHelper::Finish(run) => {
                pass(run, Work::Finish);
                runs.remove(&run);
            }
            ToHelper::Cancel(run) => drop(runs.remove(&run)),
        }
    }
}

/// The client never sends more than a few seconds ahead, so the queue of a stream stays short.
enum Work {
    Hear(Vec<f32>),
    StartAfresh,
    Finish,
}

fn listen<W: Write>(run: u64, mut listener: Listener, waiting: Receiver<Work>, out: &Out<W>) {
    let tell = |heard: Result<Heard>| match heard {
        Ok(heard) => send(out, &FromHelper::Heard { run, heard }),
        Err(error) => stop(&error.to_string()),
    };
    for work in waiting {
        match work {
            Work::Hear(samples) => tell(listener.hear(&samples)),
            Work::StartAfresh => tell(listener.start_afresh()),
            Work::Finish => {
                tell(listener.finish());
                return send(out, &FromHelper::Finished(run));
            }
        }
    }
}

/// The whole recording, unless it is cancelled before that.
fn collect<W: Write>(run: u64, length: u64, waiting: &Receiver<Work>, out: &Out<W>) -> Option<Vec<f32>> {
    let mut all = Vec::with_capacity(length as usize);
    for work in waiting {
        let Work::Hear(samples) = work else { return Some(all) };
        all.extend(samples);
        send(out, &FromHelper::Received { run, until: all.len() as u64 });
    }
    None
}

fn send<W: Write>(out: &Out<W>, message: &FromHelper) {
    if let Err(error) = message::write(&mut *out.lock().unwrap(), message) {
        stop(&format!("the app can't be reached: {error}"));
    }
}

fn stop(reason: &str) -> ! {
    eprintln!("The speech helper stops: {reason}");
    process::exit(1)
}
