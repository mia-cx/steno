//! The speech helper, and which of its jobs belongs to what.
use super::Input;
use crate::calls::{
    self,
    mac::{Older, read_older},
};
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{Arc, mpsc::Sender},
};
use steno_core::{talk::Id, transcript::SourceId};
use steno_speech::{Client, Company, Delay, Event, Helper, JobId, ModelFile, Settings, Words};

/// Talk only has the microphone. A Call that runs at the same time numbers its Sources from 0.
const MICROPHONE: SourceId = SourceId(u32::MAX);

pub struct Speech {
    /// Calls use it too, because one helper has the models for both.
    pub client: Arc<Client>,
    live: HashMap<Id, JobId>,
    pieces: HashMap<JobId, (Id, usize)>,
}

impl Speech {
    pub fn new(helper: Helper, inbox: Sender<Input>, calls: Sender<calls::Input>, older: Older) -> Self {
        let for_older = calls.clone();
        let older = move |_, source, range| match source {
            // Live words are only for the bar, so sound that the client doesn't have any more isn't worth a look on the disk.
            MICROPHONE => Err(io::ErrorKind::NotFound.into()),
            _ => read_older(&older, source, &range, &for_older),
        };
        // Both are only gone when Steno quits, and each knows its own jobs.
        let tell = move |event: Event| {
            let _ = calls.send(calls::Input::Speech(event.clone()));
            let _ = inbox.send(Input::Speech(event));
        };
        let client = Arc::new(Client::start(helper, older, tell));
        Self { client, live: HashMap::new(), pieces: HashMap::new() }
    }

    pub fn load(&self, models: &Path) {
        self.client.load(models.join(ModelFile::WORDS.name()));
    }

    pub fn unload(&self, models: &Path) {
        self.client.unload(models.join(ModelFile::WORDS.name()));
    }

    pub fn listen(&mut self, id: Id, models: &Path, from: u64) {
        let settings = Settings {
            words: models.join(ModelFile::WORDS.name()),
            delay: Delay::Long,
            spoken: Vec::new(),
            terms: Vec::new(),
            company: Company::Alone { voice: models.join(ModelFile::VOICE.name()) },
        };
        self.live.insert(id, self.client.listen(MICROPHONE, settings, from, from));
    }

    pub fn hear(&self, id: Id, samples: &[f32]) {
        if let Some(job) = self.live.get(&id) {
            self.client.hear(*job, samples);
        }
    }

    pub fn finish_live(&self, id: Id) {
        if let Some(job) = self.live.get(&id) {
            self.client.finish(*job);
        }
    }

    pub fn stop_live(&mut self, id: Id) {
        if let Some(job) = self.live.remove(&id) {
            self.client.cancel(job);
        }
    }

    fn heard_live(&self, job: JobId) -> Option<Id> {
        self.live.iter().find(|(_, live)| **live == job).map(|(id, _)| *id)
    }

    pub fn transcribe(&mut self, id: Id, piece: usize, models: &Path, terms: Vec<String>, samples: &[f32]) {
        let model = models.join(ModelFile::WORDS.name());
        let job = self.client.transcribe(MICROPHONE, model, Vec::new(), terms, None, samples.to_vec());
        self.pieces.insert(job, (id, piece));
    }

    /// What an event means for the Engine. Jobs that nobody waits for any more give nothing.
    pub fn input(&mut self, event: Event) -> Vec<Input> {
        match event {
            Event::Loading(_) => Vec::new(),
            Event::Loaded(_) => vec![Input::SpeechReady],
            Event::LoadFailed { reason, .. } => vec![Input::SpeechBroken(reason)],
            Event::WrongHelper => vec![Input::SpeechBroken("the helper is from another version".into())],
            Event::Heard { job, heard } => {
                let Some(id) = self.heard_live(job) else { return Vec::new() };
                let input = heard.words.into_iter().map(|words| match words {
                    Words::Heard(tokens) => Input::Live { id, tokens },
                    Words::StartedAfresh { at, .. } => Input::LiveAfresh { id, at },
                });
                input.collect()
            }
            Event::Finished { job, .. } | Event::Failed { job, .. } if self.heard_live(job).is_some() => {
                let id = self.heard_live(job).expect("just seen");
                self.live.remove(&id);
                vec![Input::LiveEnded(id)]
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
