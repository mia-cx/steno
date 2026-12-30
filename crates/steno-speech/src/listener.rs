use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use steno_core::{
    SAMPLE_RATE,
    pause::Pauses,
    transcript::{Activity, SourceId, Token, Update},
    turns::Turns,
};

use crate::{Delay, LiveSpeakers, LiveVoice, LiveWords, Result, Words, attention::Attention, words::WARM_UP};

/// How to listen to one Source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The file of the words model.
    pub words: PathBuf,
    pub delay: Delay,
    /// Without one the model finds out by itself, also when it changes.
    pub language: Option<String>,
    /// Names and words to recognise. Nemotron Labs Unified ignores them in live audio, for now.
    pub terms: Vec<String>,
    pub company: Company,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Company {
    /// One person near the microphone. The words start afresh after every pause, see [`Pauses`].
    Alone { voice: PathBuf },
    /// Several people, told apart.
    Several { speakers: PathBuf },
}

/// What became known about one Source. [`tell`](Self::tell) passes it on to the turns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Heard {
    pub source: SourceId,
    pub words: Vec<Words>,
    /// The moment before which no more words come.
    pub words_until: u64,
    /// When the Speakers model starts afresh and hears the audio from this moment on. Its numbers have changed then.
    pub voices_from: Option<u64>,
    pub activity: Vec<Activity>,
    /// The moment before which no more voices come.
    pub voices_until: u64,
    /// How far the models have listened, silence included.
    pub heard_until: u64,
}

impl Heard {
    /// Adds this to the turns of its Source, and gives what that changed.
    pub fn tell(&self, turns: &mut Turns) -> Vec<Update> {
        if let Some(from) = self.voices_from {
            turns.restart_voices(from);
        }
        let mut updates = Vec::new();
        for (index, words) in self.words.iter().enumerate() {
            updates.push(match words {
                Words::Heard(tokens) => {
                    let until = match self.words.get(index + 1) {
                        Some(Words::StartedAfresh { at, .. }) => *at,
                        _ => self.words_until,
                    };
                    turns.hear_words(tokens, until)
                }
                Words::StartedAfresh { at, .. } => turns.restart_words(*at),
            });
        }
        updates.push(turns.hear_voices(&self.activity, self.voices_until));
        updates
    }

    pub fn tokens(&self) -> impl Iterator<Item = &Token> {
        self.words.iter().flat_map(|words| match words {
            Words::Heard(tokens) => &tokens[..],
            Words::StartedAfresh { .. } => &[],
        })
    }
}

/// The models look at sound in steps of 0.1 seconds, counted from the start of the recording, however it arrives. So
/// hearing the same sound again gives the same words.
const STEP: u64 = SAMPLE_RATE as u64 / 10;

/// From this chance on, somebody talks.
const VOICE: f32 = 0.5;

/// Listens to one Source with all the models it needs.
pub struct Listener {
    source: SourceId,
    words: LiveWords,
    company: Models,
    /// Sound that doesn't fill a step yet.
    waiting: Vec<f32>,
    heard: u64,
    attention: Attention,
    /// Where the models began, until that is reported.
    began: Option<Beginning>,
}

/// Where to begin with a stream. Both models can hear audio again from before the first words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Beginning {
    /// The first audio, to recognise the Speakers.
    pub audio: u64,
    /// The first audio for the words model.
    pub words_heard: u64,
    /// The first words to give.
    pub words: u64,
}

enum Models {
    Alone(LiveVoice, Pauses),
    Several(LiveSpeakers),
}

impl Listener {
    pub fn start(source: SourceId, settings: &Settings, from: Beginning) -> Result<Self> {
        let company = match &settings.company {
            Company::Alone { voice } => Models::Alone(LiveVoice::load(voice, from.audio)?, Pauses::default()),
            Company::Several { speakers } => Models::Several(LiveSpeakers::load(speakers, from.audio)?),
        };
        let warm_up = match company {
            Models::Alone(..) => 0,
            Models::Several(_) => WARM_UP,
        };
        let language = settings.language.as_deref();
        let words = LiveWords::load(
            &settings.words,
            settings.delay,
            language,
            &settings.terms,
            warm_up,
            from.words_heard,
            from.words,
        )?;
        Ok(Self {
            source,
            words,
            company,
            waiting: Vec::new(),
            heard: from.audio,
            attention: Attention::from(from.words),
            began: Some(from),
        })
    }

    pub fn hear(&mut self, samples: &[f32]) -> Result<Heard> {
        let mut at = self.heard - self.waiting.len() as u64;
        self.waiting.extend_from_slice(samples);
        self.heard += samples.len() as u64;
        let mut heard = Found::default();
        let audio = std::mem::take(&mut self.waiting);
        let mut rest = &audio[..];
        while let Some((step, after)) = rest.split_at_checked((STEP - at % STEP) as usize) {
            self.step(step, at, &mut heard)?;
            at += step.len() as u64;
            rest = after;
        }
        self.waiting = rest.to_vec();
        Ok(self.report(heard))
    }

    /// Gives the words that were still waiting, and forgets the words before now. Do this in a silence.
    pub fn start_afresh(&mut self) -> Result<Heard> {
        let mut heard = Found::default();
        self.end_words(&mut heard)?;
        Ok(self.report(heard))
    }

    /// Gives everything up to the end of the audio.
    pub fn finish(mut self) -> Result<Heard> {
        let mut heard = Found::default();
        self.end_words(&mut heard)?;
        if let Models::Several(speakers) = &mut self.company {
            heard.activity.extend(speakers.finish()?);
        }
        Ok(self.report(heard))
    }

    fn step(&mut self, samples: &[f32], at: u64, heard: &mut Found) -> Result<()> {
        let early = (self.words.first_audio().saturating_sub(at) as usize).min(samples.len());
        let words = self.words.hear(&samples[early..])?;
        self.add(words, heard);
        let mut is_pause = false;
        match &mut self.company {
            Models::Several(speakers) => {
                let voices = speakers.hear(samples)?;
                voices.iter().for_each(|voice| self.attention.hear_voice(voice.start, voice.end));
                heard.activity.extend(voices);
            }
            Models::Alone(voice, pauses) => {
                for (start, chance) in voice.hear(samples)? {
                    if chance >= VOICE {
                        self.attention.hear_voice(start, start + LiveVoice::STEP);
                    }
                    is_pause |= pauses.hear(chance, LiveVoice::STEP);
                }
            }
        }
        if let Some(from) = self.attention.is_deaf(at + samples.len() as u64) {
            let words = self.words.wake(from)?;
            self.add(words, heard);
        }
        if is_pause { self.words_afresh(heard) } else { Ok(()) }
    }

    fn add(&mut self, words: Vec<Words>, heard: &mut Found) {
        for words in &words {
            if let Words::Heard(tokens) = words
                && let Some(last) = tokens.last()
            {
                self.attention.hear_word(last.end);
            }
        }
        heard.words.extend(words);
    }

    fn end_words(&mut self, heard: &mut Found) -> Result<()> {
        let rest = std::mem::take(&mut self.waiting);
        self.step(&rest, self.heard - rest.len() as u64, heard)?;
        self.words_afresh(heard)
    }

    fn words_afresh(&mut self, heard: &mut Found) -> Result<()> {
        let words = self.words.start_afresh()?;
        self.add(words, heard);
        if let Models::Alone(voice, pauses) = &mut self.company {
            voice.start_afresh(self.heard - self.waiting.len() as u64);
            *pauses = Pauses::default();
        }
        Ok(())
    }

    fn report(&mut self, Found { mut words, activity }: Found) -> Heard {
        let mut voices_from = None;
        if let Some(from) = self.began.take() {
            words.insert(0, Words::StartedAfresh { at: from.words, heard_from: from.words_heard });
            voices_from = matches!(self.company, Models::Several(_)).then_some(from.audio);
        }
        let voices_until = match &self.company {
            Models::Several(speakers) => speakers.known_until(),
            Models::Alone(..) => self.heard,
        };
        Heard {
            source: self.source,
            words,
            // While a voice waits for its words, waking the stream can still bring them.
            words_until: self.words.known_until().min(self.attention.waits_since().unwrap_or(u64::MAX)),
            voices_from,
            activity,
            voices_until,
            heard_until: self.heard,
        }
    }
}

#[derive(Default)]
struct Found {
    words: Vec<Words>,
    activity: Vec<Activity>,
}
