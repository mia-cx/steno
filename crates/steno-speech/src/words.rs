use std::path::{Path, PathBuf};

use self_cell::{MutBorrow, self_cell};
use serde::{Deserialize, Serialize};
use steno_core::{SAMPLE_RATE, transcript::Token};
use transcribe_cpp::{
    Backend, Model, ParakeetBufferedStreamOptions, RunOptions, Session, Stream, StreamExtension, StreamOptions,
};

use crate::{Result, load};

/// How much audio the model waits for before it writes a word. Longer is more accurate and less work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Delay {
    /// 0.56 seconds.
    Short,
    /// 1.12 seconds.
    Long,
}

impl Delay {
    /// Milliseconds that the model writes down at a time, and that it wants to hear after those.
    fn steps(self) -> (i32, i32) {
        match self {
            Self::Short => (160, 400),
            Self::Long => (560, 560),
        }
    }
}

/// What the words model did, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Words {
    /// New and final.
    Heard(Vec<Token>),
    /// It started afresh and hears the audio from this moment on. A crashed one does that at an earlier moment, and gives
    /// the words since then again.
    StartedAfresh(u64),
}

self_cell!(
    struct Listening {
        owner: MutBorrow<Session>,
        #[not_covariant]
        dependent: Stream,
    }
);

const SECOND: u64 = SAMPLE_RATE as u64;
/// The library keeps all audio and tokens since it started listening, 230 MB per hour. So after this long
/// [`LiveWords`] starts it afresh between two words.
const REFRESH: u64 = 120 * SECOND;
/// It waits until nobody said anything for this long, and settles for less and less,
const GAP: u64 = SECOND;
/// down to nothing after this long.
const LONGEST: u64 = 180 * SECOND;
/// About one in seven fresh starts hears nothing for up to a minute when people are further away, and that shows at once.
/// So a new stream first hears this much from before its start again, and only takes over when it finds the same words.
/// The numbers are in `docs/research/speech-on-the-mac.md`.
const WARM_UP: u64 = 12 * SECOND;
/// With fewer words than this in the warm-up it proves nothing.
const PROOF: usize = 5;
/// Time until the next try after a new stream that heard nothing.
const RETRY: u64 = 10 * SECOND;

/// Turns live audio into words, with Nemotron Labs Unified.
pub struct LiveWords {
    path: PathBuf,
    options: RunOptions,
    delay: Delay,
    run: Run,
    resume_from: u64,
    refresh_at: u64,
    heard: u64,
    /// The newest audio, which a fresh start hears again, and where the words in it start.
    recent: Vec<f32>,
    said: Vec<u64>,
    /// Where the last token started, or else the last fresh start.
    last: u64,
}

impl LiveWords {
    /// A second stream loads the same file again, which shares the memory of the weights. Without a `language` the model
    /// finds out by itself, also when it changes. `terms` are names and words to recognise, for models that take them
    /// live.
    ///
    /// The first words are at `words_from`. The first audio is at [`first_audio`](Self::first_audio), before that when
    /// there is any from `audio_from` on.
    pub fn load(
        model: &Path,
        delay: Delay,
        language: Option<&str>,
        terms: &[String],
        audio_from: u64,
        words_from: u64,
    ) -> Result<Self> {
        let options =
            RunOptions { language: language.map(Into::into), vocabulary: terms.to_vec(), ..Default::default() };
        let began = words_from.saturating_sub(WARM_UP).max(audio_from);
        Ok(Self {
            path: model.into(),
            run: Run::start(load(model, Backend::Auto)?, &options, delay, began)?,
            options,
            delay,
            resume_from: words_from,
            refresh_at: words_from + REFRESH,
            heard: began,
            recent: Vec::new(),
            said: Vec::new(),
            last: words_from,
        })
    }

    /// Where the audio since the last fresh start begins.
    pub fn first_audio(&self) -> u64 {
        self.run.began
    }

    /// The moment before which no more words come. The model has worked through the audio up to here, in whole chunks.
    pub fn known_until(&self) -> u64 {
        let (chunk, after) = self.delay.steps();
        let (chunk, after) = (samples(chunk.into()), samples(after.into()));
        self.run.began + (self.heard - self.run.began).saturating_sub(after) / chunk * chunk
    }

    /// Hears more audio, in pieces of any size, and gives what became certain.
    pub fn hear(&mut self, samples: &[f32]) -> Result<Vec<Words>> {
        self.heard += samples.len() as u64;
        self.recent.extend_from_slice(samples);
        let tokens = self.run.hear(samples)?;
        let mut words = vec![self.give(tokens)];
        let written = self.known_until();
        let silent_from = self.last.max(written.saturating_sub(2 * GAP));
        let silence = written.saturating_sub(silent_from);
        let patience = (self.resume_from + LONGEST).saturating_sub(written).min(LONGEST - REFRESH);
        if written > self.refresh_at && silence > GAP * patience / (LONGEST - REFRESH) {
            // The model has written down everything before this silence. What comes after its middle is for the new
            // stream, so that a word which just began isn't cut in two.
            words.extend(self.refresh(silent_from.midpoint(written))?);
        }
        self.keep_from(silent_from.saturating_sub(WARM_UP));
        Ok(words)
    }

    /// Gives the words that were still waiting, and forgets everything before now. Do this in a silence, and at the
    /// end.
    ///
    /// Without it the model drops the first words after a change of language.
    pub fn start_afresh(&mut self) -> Result<Vec<Words>> {
        let tokens = self.run.finish()?;
        let words = self.give(tokens);
        self.run.start_over(&self.options, self.delay, self.heard)?;
        self.keep_from(self.heard);
        Ok(vec![words, self.started_afresh(self.heard)])
    }

    /// Lets a new stream take over at `moment`, if it hears what this one heard before that.
    fn refresh(&mut self, moment: u64) -> Result<Vec<Words>> {
        self.keep_from(moment.saturating_sub(WARM_UP));
        let began = self.heard - self.recent.len() as u64;
        // One loaded model hears one stream, and the old one goes on until the new one has proved itself.
        let mut run = Run::start(load(&self.path, Backend::Auto)?, &self.options, self.delay, began)?;
        let tokens = run.hear(&self.recent)?;
        let expected = self.said.iter().filter(|start| **start < moment).count();
        let found = tokens.iter().filter(|token| starts_word(token) && token.start < moment).count();
        if found < PROOF || found * 10 < expected * 7 {
            self.refresh_at = self.known_until() + RETRY;
            return Ok(Vec::new());
        }
        self.run = run;
        Ok(vec![self.started_afresh(moment), self.give(tokens)])
    }

    fn started_afresh(&mut self, moment: u64) -> Words {
        (self.resume_from, self.refresh_at, self.last) = (moment, moment + REFRESH, moment);
        Words::StartedAfresh(moment)
    }

    /// Leaves out what comes from the warm-up.
    fn give(&mut self, mut tokens: Vec<Token>) -> Words {
        tokens.retain(|token| token.start >= self.resume_from);
        self.last = tokens.last().map_or(self.last, |token| token.start);
        self.said.extend(tokens.iter().filter(|token| starts_word(token)).map(|token| token.start));
        Words::Heard(tokens)
    }

    /// Drops audio from before this moment.
    fn keep_from(&mut self, moment: u64) {
        let first = self.heard - self.recent.len() as u64;
        self.recent.drain(..(moment.saturating_sub(first) as usize).min(self.recent.len()));
        self.said.retain(|start| *start >= moment);
    }
}

fn starts_word(token: &Token) -> bool {
    token.text.starts_with(' ')
}

/// One stream of the library, which counts time and tokens from its own start.
struct Run {
    model: Model,
    listening: Listening,
    began: u64,
    /// How many tokens were taken out.
    taken: usize,
}

impl Run {
    fn start(model: Model, options: &RunOptions, delay: Delay, began: u64) -> Result<Self> {
        Ok(Self { listening: listen(&model, options, delay)?, model, began, taken: 0 })
    }

    fn start_over(&mut self, options: &RunOptions, delay: Delay, began: u64) -> Result<()> {
        // One model hears one stream, so the old one has to end first.
        self.listening.with_dependent_mut(|_, stream| stream.reset());
        self.listening = listen(&self.model, options, delay)?;
        (self.began, self.taken) = (began, 0);
        Ok(())
    }

    fn hear(&mut self, samples: &[f32]) -> Result<Vec<Token>> {
        // The library refuses an empty piece.
        let changed =
            !samples.is_empty() && self.listening.with_dependent_mut(|_, stream| stream.feed(samples))?.result_changed;
        Ok(if changed { self.take() } else { Vec::new() })
    }

    fn finish(&mut self) -> Result<Vec<Token>> {
        self.listening.with_dependent_mut(|_, stream| stream.finalize())?;
        Ok(self.take())
    }

    /// The library gives all tokens since it started every time, so this leaves out what was given already.
    fn take(&mut self) -> Vec<Token> {
        let all = self.listening.with_dependent(|_, stream| stream.snapshot()).tokens;
        let new = all.get(self.taken..).unwrap_or_default();
        let at = |ms| self.began + samples(ms);
        self.taken = all.len();
        new.iter().map(|new| Token { text: new.text.clone(), start: at(new.t0_ms), end: at(new.t1_ms) }).collect()
    }
}

pub(crate) fn samples(ms: i64) -> u64 {
    ms.max(0) as u64 * SECOND / 1000
}

fn listen(model: &Model, run: &RunOptions, delay: Delay) -> Result<Listening> {
    let (chunk, after) = delay.steps();
    let family = StreamExtension::ParakeetBuffered(ParakeetBufferedStreamOptions {
        left_ms: Some(5600),
        chunk_ms: Some(chunk),
        right_ms: Some(after),
    });
    let options = StreamOptions { family: Some(family), ..Default::default() };
    Ok(Listening::try_new(MutBorrow::new(model.session()?), |session| session.borrow_mut().stream(run, &options))?)
}
