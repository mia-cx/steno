use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use steno_core::{
    SAMPLE_RATE,
    pause::Pauses,
    transcript::{Activity, SourceId, Token, Update},
    turns::Turns,
};

use crate::{Delay, LiveSpeakers, LiveVoice, LiveWords, Result};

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
    /// New and final. Each is given once, in order.
    pub tokens: Vec<Token>,
    /// The moment before which no more words come.
    pub words_until: u64,
    /// The words model started afresh after the last token, so nothing more follows that belongs to the same word.
    pub last_word_ended: bool,
    pub activity: Vec<Activity>,
    /// The moment before which no more voices come.
    pub voices_until: u64,
    /// When the Speakers model started afresh and heard the audio from this moment again, so its numbers changed.
    pub voices_restarted: Option<u64>,
    /// How far the models have listened, silence included.
    pub heard_until: u64,
    /// The words before this moment are final. After a crash, listening goes on from here.
    pub resume_from: u64,
}

impl Heard {
    /// Adds this to the turns of its Source, and gives what that changed.
    pub fn tell(&self, turns: &mut Turns) -> Vec<Update> {
        if let Some(from) = self.voices_restarted {
            turns.restart_voices(from);
        }
        let mut updates = vec![
            turns.hear_words(&self.tokens, self.words_until),
            turns.hear_voices(&self.activity, self.voices_until),
        ];
        if self.last_word_ended {
            updates.push(turns.restart_words());
        }
        updates
    }
}

/// The models look at sound in steps of 0.1 seconds, counted from the start of the recording, however it arrives. So
/// hearing the same sound again gives the same words.
const STEP: u64 = SAMPLE_RATE as u64 / 10;

/// Listens to one Source with all the models it needs.
pub struct Listener {
    source: SourceId,
    words: LiveWords,
    company: Models,
    /// Sound that doesn't fill a step yet.
    waiting: Vec<f32>,
    heard: u64,
    /// The one that was reported last.
    resume_from: u64,
}

enum Models {
    Alone(LiveVoice, Pauses),
    Several(LiveSpeakers),
}

impl Listener {
    /// The first audio that it hears is at `from`. It writes down the words from `words_from` on, and uses what comes
    /// before only to recognise the Speakers.
    pub fn start(source: SourceId, settings: &Settings, from: u64, words_from: u64) -> Result<Self> {
        let company = match &settings.company {
            Company::Alone { voice } => Models::Alone(LiveVoice::load(voice)?, Pauses::default()),
            Company::Several { speakers } => Models::Several(LiveSpeakers::load(speakers, from)?),
        };
        let language = settings.language.as_deref();
        let words = LiveWords::load(&settings.words, settings.delay, language, &settings.terms, from, words_from)?;
        Ok(Self { source, words, company, waiting: Vec::new(), heard: from, resume_from: words_from })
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
        heard.tokens.extend(self.words.hear(&samples[early..])?);
        match &mut self.company {
            Models::Several(speakers) => heard.activity.extend(speakers.hear(samples)?),
            Models::Alone(voice, pauses) => {
                let voices = voice.hear(samples)?;
                if voices.into_iter().any(|chance| pauses.hear(chance, LiveVoice::STEP)) {
                    self.words_afresh(heard)?;
                }
            }
        }
        Ok(())
    }

    fn end_words(&mut self, heard: &mut Found) -> Result<()> {
        let rest = std::mem::take(&mut self.waiting);
        self.step(&rest, self.heard - rest.len() as u64, heard)?;
        self.words_afresh(heard)
    }

    fn words_afresh(&mut self, heard: &mut Found) -> Result<()> {
        heard.tokens.extend(self.words.start_afresh()?);
        if let Models::Alone(voice, pauses) = &mut self.company {
            voice.start_afresh();
            *pauses = Pauses::default();
        }
        Ok(())
    }

    fn report(&mut self, Found { tokens, activity }: Found) -> Heard {
        let resume_from = self.words.resume_from();
        let is_afresh = std::mem::replace(&mut self.resume_from, resume_from) != resume_from;
        let voices_until = match &self.company {
            Models::Several(speakers) => speakers.known_until(),
            Models::Alone(..) => self.heard,
        };
        Heard {
            source: self.source,
            words_until: self.words.known_until(),
            last_word_ended: is_afresh && tokens.last().is_none_or(|token| token.start < resume_from),
            tokens,
            activity,
            voices_until,
            voices_restarted: None,
            heard_until: self.heard,
            resume_from,
        }
    }
}

#[derive(Default)]
struct Found {
    tokens: Vec<Token>,
    activity: Vec<Activity>,
}
