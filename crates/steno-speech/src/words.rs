use std::{
    ops::Range,
    path::{Path, PathBuf},
};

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
    /// It started afresh and gives the words from `at` on. A crashed one does that at an earlier moment, and gives the
    /// words since then again. It hears the audio from `heard_from` on, which can be before that, and only gives the same
    /// words again when it hears the same audio.
    StartedAfresh { at: u64, heard_from: u64 },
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
/// down to this, so that no word is cut in two,
const LEAST_GAP: u64 = SECOND * 4 / 10;
/// after this long.
const LONGEST: u64 = 180 * SECOND;
/// About one in seven fresh starts hears nothing for up to a minute when people are further away, and that shows at once.
/// So a new stream first hears this much from before its start again, and only takes over when it finds the same words.
/// The numbers are in `docs/research/speech-on-the-mac.md`.
pub(crate) const WARM_UP: u64 = 12 * SECOND;
/// With fewer words than this in the warm-up it proves nothing.
const PROOF: usize = 5;
/// Time until the next try after a new stream that proved nothing.
const RETRY: u64 = 10 * SECOND;
/// In a long silence there is nothing to prove, so then a new stream takes over anyway, before memory grows too much.
const UNPROVEN: u64 = 600 * SECOND;

/// A stream begins with an empty memory of what was said, and as long as that stays empty, it takes quiet and distant voices
/// for noise. A clear voice close by puts something in, but the quiet ones around it lose words. So a stream that is woken
/// first hears that voice, then this much of its own sound, and then its own sound from the start.
const LEAD: u64 = 8 * SECOND;
/// "Ask what you can do for your country", John F. Kennedy, 20 January 1961, in the public domain. 16 kHz mono with 16 bits.
const CLEAR_VOICE: &[u8] = include_bytes!("clear_voice.pcm");
/// The most sound to go back to when a stream is woken.
const RECENT: u64 = 60 * SECOND;

/// Turns live audio into words, with Nemotron Labs Unified.
pub struct LiveWords {
    path: PathBuf,
    options: RunOptions,
    delay: Delay,
    warm_up: u64,
    run: Run,
    resume_from: u64,
    refresh_at: u64,
    heard: u64,
    /// The newest audio, which a fresh start hears again, and what was said in it.
    recent: Vec<f32>,
    said: Vec<Token>,
    /// Where the last token started, or else the last fresh start.
    last: u64,
}

impl LiveWords {
    /// A second stream loads the same file again, which shares the memory of the weights. Without a `language` the model
    /// finds out by itself, also when it changes. `terms` are names and words to recognise, for models that take them
    /// live.
    ///
    /// The first audio is at `heard_from`, and the first words that it gives are at `words_from`. When it starts afresh by
    /// itself, it hears `warm_up` again: [`WARM_UP`] for people further away, and nothing for one person near the
    /// microphone.
    pub fn load(
        model: &Path,
        delay: Delay,
        language: Option<&str>,
        terms: &[String],
        warm_up: u64,
        heard_from: u64,
        words_from: u64,
    ) -> Result<Self> {
        let options =
            RunOptions { language: language.map(Into::into), vocabulary: terms.to_vec(), ..Default::default() };
        Ok(Self {
            path: model.into(),
            run: Run::start(load(model, Backend::Auto)?, &options, delay, heard_from)?,
            options,
            delay,
            warm_up,
            resume_from: words_from,
            refresh_at: words_from + REFRESH,
            heard: heard_from,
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
        let heard = self.heard - self.run.began + self.run.lead;
        self.run.began + (heard.saturating_sub(after) / chunk * chunk).saturating_sub(self.run.lead)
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
        let needed = LEAST_GAP + (GAP - LEAST_GAP) * patience / (LONGEST - REFRESH);
        if written > self.refresh_at && silence > needed {
            // The model has written down everything before this silence. What comes after its middle is for the new
            // stream, so that a word which just began isn't cut in two.
            words.extend(self.refresh(silent_from.midpoint(written))?);
        }
        self.keep_from(silent_from.saturating_sub(self.warm_up).min(self.heard.saturating_sub(RECENT)));
        Ok(words)
    }

    /// Gives the words that were still waiting, and forgets everything before now. Do this in a silence, and at the
    /// end.
    ///
    /// Without it the model drops the first words after a change of language.
    pub fn start_afresh(&mut self) -> Result<Vec<Words>> {
        let tokens = self.run.finish()?;
        let words = self.give(tokens);
        self.run.start_over(&self.options, self.delay, self.heard, 0)?;
        self.keep_from(self.heard);
        Ok(vec![words, self.started_afresh(self.heard)])
    }

    /// Listens again from this moment on, to voices that brought no words.
    pub fn wake(&mut self, moment: u64) -> Result<Vec<Words>> {
        let first = self.heard - self.recent.len() as u64;
        let moment = moment.max(first).max(self.resume_from);
        let sound = &self.recent[(moment - first) as usize..];
        let (voice, _) = CLEAR_VOICE.as_chunks();
        let voice = voice.iter().map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32768.0);
        let lead: Vec<f32> = voice.chain(sound.iter().copied().take(LEAD as usize)).collect();
        self.run.start_over(&self.options, self.delay, moment, lead.len() as u64)?;
        self.run.hear(&lead)?;
        let tokens = self.run.hear(sound)?;
        Ok(vec![self.started_afresh(moment), self.give(tokens)])
    }

    /// Lets a new stream take over at `moment`, if it hears what this one heard before that.
    fn refresh(&mut self, moment: u64) -> Result<Vec<Words>> {
        let first = self.heard - self.recent.len() as u64;
        let began = moment.saturating_sub(self.warm_up).max(first);
        let expected = spoken(&self.said, began..moment);
        let is_urgent = self.warm_up == 0 || moment >= self.resume_from + UNPROVEN;
        self.refresh_at = self.known_until() + RETRY;
        if expected.len() < PROOF && !is_urgent {
            return Ok(Vec::new());
        }
        // One loaded model hears one stream, and the old one goes on until the new one has proved itself.
        let mut run = Run::start(load(&self.path, Backend::Auto)?, &self.options, self.delay, began)?;
        let tokens = run.hear(&self.recent[(began - first) as usize..])?;
        let same = in_common(&expected, &spoken(&tokens, began..moment));
        if (same < PROOF || same * 10 < expected.len() * 7) && !is_urgent {
            return Ok(Vec::new());
        }
        self.run = run;
        Ok(vec![self.started_afresh(moment), self.give(tokens)])
    }

    fn started_afresh(&mut self, moment: u64) -> Words {
        (self.resume_from, self.refresh_at, self.last) = (moment, moment + REFRESH, moment);
        Words::StartedAfresh { at: moment, heard_from: self.run.began }
    }

    /// Leaves out what comes from the warm-up.
    fn give(&mut self, mut tokens: Vec<Token>) -> Words {
        tokens.retain(|token| token.start >= self.resume_from);
        self.last = tokens.last().map_or(self.last, |token| token.start);
        self.said.extend_from_slice(&tokens);
        Words::Heard(tokens)
    }

    /// Drops audio from before this moment.
    fn keep_from(&mut self, moment: u64) {
        let first = self.heard - self.recent.len() as u64;
        self.recent.drain(..(moment.saturating_sub(first) as usize).min(self.recent.len()));
        self.said.retain(|token| token.start >= moment);
    }
}

/// The words that start in this time, without what often differs between two streams: capitals and punctuation.
fn spoken(tokens: &[Token], time: Range<u64>) -> Vec<String> {
    let text: String =
        tokens.iter().filter(|token| time.contains(&token.start)).map(|token| token.text.as_str()).collect();
    let plain = |word: &str| word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    text.split_whitespace().map(plain).filter(|word: &String| !word.is_empty()).collect()
}

/// How many words both have, in the same order.
fn in_common(one: &[String], other: &[String]) -> usize {
    // The answer for every beginning of `other`, with one more word of `one` each time.
    let mut best = vec![0; other.len() + 1];
    for word in one {
        let mut before = 0;
        for (index, candidate) in other.iter().enumerate() {
            let here = if word == candidate { before + 1 } else { best[index].max(best[index + 1]) };
            before = std::mem::replace(&mut best[index + 1], here);
        }
    }
    best[other.len()]
}

/// One stream of the library, which counts time and tokens from its own start.
struct Run {
    model: Model,
    listening: Listening,
    began: u64,
    /// How much sound it hears before that, which gives no words.
    lead: u64,
    /// How many tokens were taken out.
    taken: usize,
}

impl Run {
    fn start(model: Model, options: &RunOptions, delay: Delay, began: u64) -> Result<Self> {
        Ok(Self { listening: listen(&model, options, delay)?, model, began, lead: 0, taken: 0 })
    }

    fn start_over(&mut self, options: &RunOptions, delay: Delay, began: u64, lead: u64) -> Result<()> {
        // One model hears one stream, so the old one has to end first.
        self.listening.with_dependent_mut(|_, stream| stream.reset());
        self.listening = listen(&self.model, options, delay)?;
        (self.began, self.lead, self.taken) = (began, lead, 0);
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
        let at = |ms| (self.began + samples(ms)).saturating_sub(self.lead);
        self.taken = all.len();
        new.iter()
            .filter(|new| samples(new.t0_ms) >= self.lead)
            .map(|new| Token { text: new.text.clone(), start: at(new.t0_ms), end: at(new.t1_ms) })
            .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str) -> Vec<Token> {
        let token = |(index, word): (usize, &str)| Token {
            text: format!(" {word}"),
            start: index as u64 * SECOND,
            end: (index as u64 + 1) * SECOND,
        };
        text.split(' ').enumerate().map(token).collect()
    }

    /// A new stream that hears other words, as many as the old one, must not take over.
    #[test]
    fn a_new_stream_is_compared_by_its_words() {
        let old = spoken(&tokens("We need to move the deadline by two weeks."), 0..100 * SECOND);
        for (new, same) in [
            ("we need to move the deadline, by two weeks", 9),
            ("Need to move that deadline by two more weeks", 7),
            ("I think he said it was fine already today", 0),
            ("weeks two by deadline the move to need we", 1),
        ] {
            assert_eq!(in_common(&old, &spoken(&tokens(new), 0..100 * SECOND)), same, "{new}");
        }
        assert_eq!(spoken(&tokens("one two three four"), 0..2 * SECOND), ["one", "two"]);
    }
}
