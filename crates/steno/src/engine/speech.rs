//! The speech helper, and which of its jobs belongs to what.
use super::Input;
use std::{collections::HashMap, io, path::Path, sync::mpsc::Sender};
use steno_core::{talk::Id, transcript::SourceId};
use steno_speech::{Client, Company, Delay, Event, Helper, JobId, ModelFile, Settings, Words};

/// Talk only has the microphone.
const MICROPHONE: SourceId = SourceId(0);

pub struct Speech {
    client: Client,
    live: Option<JobId>,
    pieces: HashMap<JobId, (Id, usize)>,
}

impl Speech {
    pub fn new(helper: Helper, inbox: Sender<Input>) -> Self {
        // Live words are only for the bar, so sound that the client doesn't have any more isn't worth a look on the disk.
        let older = |_, _, _| Err(io::ErrorKind::NotFound.into());
        // The Engine is only gone when Steno quits.
        let client = Client::start(helper, older, move |event| drop(inbox.send(Input::Speech(event))));
        Self { client, live: None, pieces: HashMap::new() }
    }

    pub fn load(&self, models: &Path) {
        self.client.load(models.join(ModelFile::WORDS.name));
    }

    pub fn unload(&self, models: &Path) {
        self.client.unload(models.join(ModelFile::WORDS.name));
    }

    pub fn listen(&mut self, models: &Path, from: u64) {
        self.stop_live();
        let settings = Settings {
            words: models.join(ModelFile::WORDS.name),
            delay: Delay::Long,
            language: None,
            terms: Vec::new(),
            company: Company::Alone { voice: models.join(ModelFile::VOICE.name) },
        };
        self.live = Some(self.client.listen(MICROPHONE, settings, from, from));
    }

    pub fn hear(&self, samples: &[f32]) {
        if let Some(live) = self.live {
            self.client.hear(live, samples);
        }
    }

    pub fn finish_live(&self) {
        if let Some(live) = self.live {
            self.client.finish(live);
        }
    }

    pub fn stop_live(&mut self) {
        if let Some(live) = self.live.take() {
            self.client.cancel(live);
        }
    }

    pub fn transcribe(&mut self, id: Id, piece: usize, models: &Path, terms: Vec<String>, samples: &[f32]) {
        let model = models.join(ModelFile::WORDS.name);
        let job = self.client.transcribe(MICROPHONE, model, None, terms, samples.to_vec());
        self.pieces.insert(job, (id, piece));
    }

    /// What an event means for the Engine. Jobs that nobody waits for any more give nothing.
    pub fn input(&mut self, event: Event) -> Vec<Input> {
        match event {
            Event::Loading(_) => Vec::new(),
            Event::Loaded(_) => vec![Input::SpeechReady],
            Event::LoadFailed { reason, .. } => vec![Input::SpeechBroken(reason)],
            Event::WrongHelper => vec![Input::SpeechBroken("the helper is from another version".into())],
            Event::Heard { job, heard } if self.live == Some(job) => {
                let input = heard.words.into_iter().map(|words| match words {
                    Words::Heard(tokens) => Input::Live(tokens),
                    Words::StartedAfresh { at, .. } => Input::LiveAfresh(at),
                });
                input.collect()
            }
            Event::Heard { .. } => Vec::new(),
            Event::Finished { job, .. } | Event::Failed { job, .. } if self.live == Some(job) => {
                self.live = None;
                vec![Input::LiveEnded]
            }
            Event::Transcribed { job, tokens, .. } => {
                let text = tokens.iter().map(|token| token.text.as_str()).collect::<String>();
                self.heard(job, Some(text.trim().to_owned()))
            }
            Event::Failed { job, .. } => self.heard(job, None),
            Event::Finished { .. } => Vec::new(),
        }
    }

    fn heard(&mut self, job: JobId, text: Option<String>) -> Vec<Input> {
        self.pieces.remove(&job).map(|(id, piece)| Input::Heard { id, piece, text }).into_iter().collect()
    }
}
