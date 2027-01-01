//! What differs between speech models, in one place.
//!
//! The library tells most of it about a file that it opened. What it doesn't tell was found by trying one model of each
//! family, see `docs/research/speech-on-the-mac.md`.

use transcribe_cpp::{
    ExtSlot, Feature, Model, ParakeetBufferedStreamOptions, ParakeetStreamOptions, StreamExtension, TimestampKind,
};

use crate::{Delay, Result, words::samples};

/// What Steno can ask of a speech model.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Abilities {
    /// Codes such as `nl`. Empty when the model doesn't say.
    languages: Vec<String>,
    /// Takes sound for one of its languages, and not for the one that it is in.
    needs_language: bool,
    pub takes_terms: bool,
    /// Writes words where nobody talks, such as "Thank you.".
    pub imagines_words: bool,
    /// How much earlier it times words than the models that listen live. Those are late, and `Turns` counts on that.
    pub early: u64,
    /// The longest sound that it can take at once.
    pub longest: Option<u64>,
    listens: Option<Listens>,
}

/// How a model hears live sound. Only those that also say when each word was said are here, because a Call needs that.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Listens {
    /// Hears what is around each new piece again.
    Again,
    /// Remembers what it heard.
    Once,
}

/// How a model takes live sound, in milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pace {
    /// How much it writes down at a time, and how much it wants to hear after that.
    pub chunk: i32,
    pub after: i32,
    pub options: StreamExtension,
}

/// The library's numbers for these two ways, in its `parakeet.h`.
const ONCE: u32 = u32::from_le_bytes(*b"PKST");
const AGAIN: u32 = u32::from_le_bytes(*b"PKBS");

/// They take sound for one language, whatever it is. Without a name that is English.
const NEED_LANGUAGE: [&str; 2] = ["canary", "cohere_asr"];
/// The only one that gives nothing for silence and for noise of any length. Others can be quiet for three seconds of it, and
/// write "Okay." for half a second.
const HONEST: &str = "nemotron-labs-unified-asr-0.6b";
/// It gives a word 0.02 seconds after it began, and Nemotron 0.30.
const EXACT: (&str, i64) = ("cohere_v2", 280);
/// Families that lose words in longer sound and don't say so, and how many seconds they do take.
const SHORT: [(&str, i64); 5] =
    [("canary", 40), ("canary_qwen", 40), ("granite_speech", 30), ("moonshine", 30), ("moonshine_streaming", 30)];

impl Abilities {
    pub fn of(model: &Model) -> Result<Self> {
        let told = model.capabilities()?;
        let family = model.arch();
        let short = SHORT.iter().find(|(name, _)| *name == family).map(|(_, seconds)| seconds * 1000);
        let longest = [short, Some(told.max_audio_ms)].into_iter().flatten().filter(|ms| *ms > 0).min();
        Ok(Self {
            needs_language: NEED_LANGUAGE.contains(&&*family) && told.languages.len() > 1,
            languages: told.languages,
            takes_terms: model.supports(Feature::Vocabulary),
            imagines_words: model.variant() != HONEST,
            early: if family == EXACT.0 { samples(EXACT.1) } else { 0 },
            longest: longest.map(samples),
            listens: [(AGAIN, Listens::Again), (ONCE, Listens::Once)]
                .into_iter()
                .find(|(kind, _)| model.accepts_ext(ExtSlot::Stream, *kind))
                .map(|(_, listens)| listens)
                .filter(|_| matches!(told.max_timestamp_kind, TimestampKind::Word | TimestampKind::Token)),
        })
    }

    /// `None` when it can't listen live.
    pub fn pace(&self, delay: Delay) -> Option<Pace> {
        Some(match self.listens? {
            Listens::Again => {
                let (chunk, after) = match delay {
                    Delay::Short => (160, 400),
                    Delay::Long => (560, 560),
                };
                let (left_ms, chunk_ms, right_ms) = (Some(5600), Some(chunk), Some(after));
                let options = ParakeetBufferedStreamOptions { left_ms, chunk_ms, right_ms };
                Pace { chunk, after, options: StreamExtension::ParakeetBuffered(options) }
            }
            Listens::Once => {
                // It was trained for a few numbers of steps ahead, 80 milliseconds each.
                let right = match delay {
                    Delay::Short => 6,
                    Delay::Long => 13,
                };
                let options = ParakeetStreamOptions { att_context_right: Some(right) };
                Pace { chunk: 80 * (right + 1), after: 0, options: StreamExtension::ParakeetStream(options) }
            }
        })
    }

    /// The language to name, if any. `spoken` are those that the owner speaks, the likeliest first.
    pub fn language(&self, spoken: &[String]) -> Option<String> {
        if !self.needs_language {
            return None;
        }
        // A Mac says `nl-NL`, and a model `nl`.
        let plain = |code: &str| code.split(['-', '_']).next().unwrap_or(code).to_lowercase();
        let known = |code: &String| self.languages.iter().find(|language| plain(language) == plain(code));
        spoken.iter().find_map(known).or(self.languages.first()).cloned()
    }
}
