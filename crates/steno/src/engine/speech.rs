//! The speech helper, and which of its jobs belongs to what.
use super::{Input, mac::languages};
use crate::calls::{
    self,
    mac::{Older, read_older},
};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, mpsc::Sender},
};
use steno_core::{talk::Id, transcript::SourceId};
use steno_speech::{Client, Company, Delay, Event, Helper, JobId, ModelFile, Settings, Words};

/// Talk only has the microphone. A Call that runs at the same time numbers its Sources from 0.
const MICROPHONE: SourceId = SourceId(u32::MAX);

/// The small model that hears whether anybody talks comes with every speech model.
fn voice(model: &Path) -> PathBuf {
    model.with_file_name(ModelFile::VOICE.name())
}

pub struct Speech {
    /// Calls use it too, because one helper has the models for both.
    pub client: Arc<Client>,
    /// What is in memory for Talk.
    loaded: Option<PathBuf>,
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
        Self { client, loaded: None, live: HashMap::new(), pieces: HashMap::new() }
    }

    pub fn load(&mut self, model: &Path) {
        if self.loaded.as_deref() != Some(model) {
            self.unload();
        }
        self.loaded = Some(model.into());
        self.client.load(model.into());
    }

    pub fn unload(&mut self) {
        self.loaded.take().into_iter().for_each(|model| self.client.unload(model));
    }

    pub fn listen(&mut self, id: Id, model: &Path, from: u64) {
        let settings = Settings {
            words: model.into(),
            delay: Delay::Long,
            spoken: languages(),
            terms: Vec::new(),
            company: Company::Alone { voice: voice(model) },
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

    pub fn transcribe(&mut self, id: Id, piece: usize, model: &Path, terms: Vec<String>, samples: &[f32]) {
        let voice = Some(voice(model));
        let job = self.client.transcribe(MICROPHONE, model.into(), languages(), terms, voice, samples.to_vec());
        self.pieces.insert(job, (id, piece));
    }

    /// What an event means for the Engine. Jobs that nobody waits for any more give nothing.
    pub fn input(&mut self, event: Event) -> Vec<Input> {
        match event {
            // Calls load theirs, and the one of before can still come.
            Event::Loaded(model) | Event::LoadFailed { model, .. } if self.loaded.as_ref() != Some(&model) => {
                Vec::new()
            }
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
