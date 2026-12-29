use std::{
    collections::HashMap,
    io::{self, Read, Write},
    path::Path,
    process,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

use steno_core::transcript::{SourceId, Token};
use transcribe_cpp::Backend;

use crate::{
    Heard, Listener, RecordingModel, Result, load,
    message::{self, FromHelper, Stream, ToHelper, VERSION},
};

type Out<W> = Arc<Mutex<W>>;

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
    let mut streams: HashMap<SourceId, Sender<Work>> = HashMap::new();
    // Holding a model keeps its file in memory and its graphics code compiled, so that a stream starts at once.
    let models = Arc::new(Mutex::new(HashMap::new()));
    loop {
        let message = match message::read(&mut input) {
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            message => message?,
        };
        let out = out.clone();
        let pass = |stream: Stream, work| {
            // Its thread is gone when the stream couldn't start, and the client knows that by now.
            streams.get(&stream.source).map(|thread| thread.send(work));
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
            ToHelper::Start { stream, settings, from, words_from } => {
                let (work, waiting) = channel();
                streams.insert(stream.source, work);
                thread::spawn(move || {
                    match Listener::start(stream.source, &settings, from, words_from) {
                        Ok(listener) => listen(stream, listener, waiting, &out),
                        Err(error) => send(&out, &FromHelper::Failed { stream, reason: error.to_string() }),
                    };
                });
            }
            ToHelper::Audio { stream, samples, .. } => pass(stream, Work::Hear(samples)),
            ToHelper::StartAfresh(stream) => pass(stream, Work::StartAfresh),
            ToHelper::Finish(stream) => pass(stream, Work::Finish),
            ToHelper::Cancel(stream) => drop(streams.remove(&stream.source)),
            ToHelper::Transcribe { stream, model, language, terms, samples } => {
                thread::spawn(move || {
                    let answer = match transcribe(&model, language.as_deref(), &terms, &samples) {
                        Ok(tokens) => FromHelper::Transcribed { stream, tokens },
                        Err(error) => FromHelper::Failed { stream, reason: error.to_string() },
                    };
                    send(&out, &answer);
                });
            }
        }
    }
}

/// The client never sends more than a few seconds ahead, so the queue of a stream stays short.
enum Work {
    Hear(Vec<f32>),
    StartAfresh,
    Finish,
}

fn listen<W: Write>(stream: Stream, mut listener: Listener, waiting: Receiver<Work>, out: &Out<W>) {
    let tell = |heard: Result<Heard>| match heard {
        Ok(heard) => send(out, &FromHelper::Heard { run: stream.run, heard }),
        Err(error) => stop(&error.to_string()),
    };
    for work in waiting {
        match work {
            Work::Hear(samples) => tell(listener.hear(&samples)),
            Work::StartAfresh => tell(listener.start_afresh()),
            Work::Finish => {
                tell(listener.finish());
                return send(out, &FromHelper::Finished(stream));
            }
        }
    }
}

fn transcribe(model: &Path, language: Option<&str>, terms: &[String], samples: &[f32]) -> Result<Vec<Token>> {
    RecordingModel::load(model)?.transcribe(samples, language, terms)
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
