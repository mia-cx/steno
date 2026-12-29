use std::path::Path;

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
/// down to nothing after this long. That is also the most audio to hear again after a crash.
const LONGEST: u64 = 180 * SECOND;
/// A fresh start hears this much from before it again. With 5.6 seconds the model stayed silent for whole sentences of
/// people further away, and with 12 it lost nothing, see `docs/research/speech-on-the-mac.md`.
const WARM_UP: u64 = 12 * SECOND;
/// How much the model looks back while it listens.
const LOOKS_BACK_MS: i32 = 5600;

/// Turns live audio into words, with Nemotron Labs Unified.
pub struct LiveWords {
    model: Model,
    run: RunOptions,
    delay: Delay,
    listening: Listening,
    /// Where the audio of `listening` begins. The library counts from there, and we count from the start of the
    /// recording.
    began: u64,
    /// How many of its tokens were taken out.
    taken: usize,
    resume_from: u64,
    /// Where the last token started, or else the last fresh start.
    last: u64,
    heard: u64,
    /// The newest audio, which a fresh start may need to hear again.
    recent: Vec<f32>,
}

impl LiveWords {
    /// One loaded model hears one stream. A second stream loads the same file again, which shares the memory of the
    /// weights. Without a `language` the model finds out by itself, also when it changes. `terms` are names and words to
    /// recognise, for models that take them live.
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
        let model = load(model, Backend::Auto)?;
        let run = RunOptions { language: language.map(Into::into), vocabulary: terms.to_vec(), ..Default::default() };
        let listening = listen(&model, &run, delay)?;
        let began = words_from.saturating_sub(WARM_UP).max(audio_from);
        let (resume_from, last, heard) = (words_from, words_from, began);
        Ok(Self { model, run, delay, listening, began, taken: 0, resume_from, last, heard, recent: Vec::new() })
    }

    /// Where the audio since the last fresh start begins.
    pub fn first_audio(&self) -> u64 {
        self.began
    }

    /// The moment before which no more words come. The model has worked through the audio up to here, in whole chunks.
    pub fn known_until(&self) -> u64 {
        let (chunk, after) = self.delay.steps();
        let (chunk, after) = (samples(chunk.into()), samples(after.into()));
        self.began + (self.heard - self.began).saturating_sub(after) / chunk * chunk
    }

    /// Hears more audio, in pieces of any size, and gives what became certain.
    pub fn hear(&mut self, samples: &[f32]) -> Result<Vec<Words>> {
        self.heard += samples.len() as u64;
        self.recent.extend_from_slice(samples);
        let mut words = vec![Words::Heard(self.feed(samples)?)];
        let written = self.known_until();
        let silent_from = self.last.max(written.saturating_sub(2 * GAP));
        let silence = written.saturating_sub(silent_from);
        let age = written.saturating_sub(self.resume_from);
        if age > REFRESH && silence > GAP * LONGEST.saturating_sub(age) / (LONGEST - REFRESH) {
            // The model has written down everything before this silence. What comes after its middle is for the fresh
            // start, so that a word which just began isn't cut in two.
            let middle = silent_from.midpoint(written);
            self.keep_from(middle.saturating_sub(WARM_UP));
            self.listen_from(self.heard - self.recent.len() as u64, middle)?;
            let again = std::mem::take(&mut self.recent);
            words.extend([Words::StartedAfresh(middle), Words::Heard(self.feed(&again)?)]);
            self.recent = again;
        } else {
            self.keep_from(silent_from.saturating_sub(WARM_UP));
        }
        Ok(words)
    }

    /// Gives the words that were still waiting, and forgets everything before now. Do this in a silence, and at the
    /// end.
    ///
    /// Without it the model drops the first words after a change of language.
    pub fn start_afresh(&mut self) -> Result<Vec<Words>> {
        self.listening.with_dependent_mut(|_, stream| stream.finalize())?;
        let tokens = self.take();
        self.recent.clear();
        self.listen_from(self.heard, self.heard)?;
        Ok(vec![Words::Heard(tokens), Words::StartedAfresh(self.heard)])
    }

    fn feed(&mut self, samples: &[f32]) -> Result<Vec<Token>> {
        // The library refuses an empty piece.
        if samples.is_empty() {
            return Ok(Vec::new());
        }
        let changed = self.listening.with_dependent_mut(|_, stream| stream.feed(samples))?.result_changed;
        Ok(if changed { self.take() } else { Vec::new() })
    }

    fn listen_from(&mut self, audio: u64, words: u64) -> Result<()> {
        // One model hears one stream, so the old one has to end first.
        self.listening.with_dependent_mut(|_, stream| stream.reset());
        self.listening = listen(&self.model, &self.run, self.delay)?;
        (self.began, self.taken, self.resume_from, self.last) = (audio, 0, words, words);
        Ok(())
    }

    /// The library gives all tokens since it started listening every time, so this leaves out what was given already.
    fn take(&mut self) -> Vec<Token> {
        let all = self.listening.with_dependent(|_, stream| stream.snapshot()).tokens;
        let new = all.get(self.taken..).unwrap_or_default();
        let at = |ms| self.began + samples(ms);
        let tokens: Vec<_> = new
            .iter()
            .map(|new| Token { text: new.text.clone(), start: at(new.t0_ms), end: at(new.t1_ms) })
            .filter(|token| token.start >= self.resume_from)
            .collect();
        self.taken = all.len();
        self.last = tokens.last().map_or(self.last, |token| token.start);
        tokens
    }

    /// Drops audio from before this moment.
    fn keep_from(&mut self, moment: u64) {
        let first = self.heard - self.recent.len() as u64;
        self.recent.drain(..(moment.saturating_sub(first) as usize).min(self.recent.len()));
    }
}

pub(crate) fn samples(ms: i64) -> u64 {
    ms.max(0) as u64 * SECOND / 1000
}

fn listen(model: &Model, run: &RunOptions, delay: Delay) -> Result<Listening> {
    let (chunk, after) = delay.steps();
    let family = StreamExtension::ParakeetBuffered(ParakeetBufferedStreamOptions {
        left_ms: Some(LOOKS_BACK_MS),
        chunk_ms: Some(chunk),
        right_ms: Some(after),
    });
    let options = StreamOptions { family: Some(family), ..Default::default() };
    Ok(Listening::try_new(MutBorrow::new(model.session()?), |session| session.borrow_mut().stream(run, &options))?)
}
