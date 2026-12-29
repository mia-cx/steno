//! Joins what two speech models hear, words from one and voices from the other, into turns.

use std::collections::VecDeque;

use crate::transcript::{SpeakerId, Transcript, Turn, Word};

/// How many Speakers the voices model can tell apart.
pub const MOST_SPEAKERS: usize = 8;
const FRAMES_PER_SECOND: f64 = 100.0;
/// A word ends where the next one starts, also after a silence, so a longer one says nothing about who spoke.
const LONGEST_WORD: f64 = 0.6;
/// How far around a word to look for a voice when nobody seems to speak during it, and in which steps.
const SEARCH: f64 = 1.5;
const SEARCH_STEP: f64 = 0.25;
/// How sure the voices model has to be that somebody talks.
const VOICE: f32 = 0.3;
/// Seconds between saying a word and the moment that the words model gives for it.
const LATENESS: f64 = 0.15;
/// The words model gives a word at most this many seconds after it heard it. Older voices can be forgotten.
const LONGEST_DELAY: f64 = 5.0;

/// How sure the voices model is that each Speaker talks, from 0 to 1, during one frame.
type VoiceFrame = [f32; MOST_SPEAKERS];

/// A Speaker's voice during some time. A model that gives a score for every 10 ms makes one of these per score, and a
/// model that only says who talked from when to when makes one per stretch, with level 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Voice {
    /// Has to be below [`MOST_SPEAKERS`]. Others are ignored.
    pub speaker: SpeakerId,
    /// Seconds from the start of the recording, precise to 10 ms.
    pub start: f64,
    pub end: f64,
    /// How sure the model is, from 0 to 1.
    pub level: f32,
}

/// A word or a part of one, as the words model gives it. A space or "▁" at the start begins a new word.
#[derive(Debug, Clone, PartialEq)]
pub struct WordPiece {
    pub text: String,
    /// Seconds since the words model last started afresh.
    pub start: f64,
    pub end: f64,
}

/// Makes the Raw Transcript of one recording while it goes on. Both models hear the same audio, each at its own pace. A
/// word waits until the voices around it are known, so the pieces in which everything arrives don't change the turns.
#[derive(Debug, Default)]
pub struct Turns {
    is_one_person: bool,
    transcript: Transcript,
    /// Words that aren't in a turn yet.
    waiting: VecDeque<WaitingWord>,
    /// Whether the last waiting word can still get more pieces.
    is_open: bool,
    /// Seconds of audio that the words model has heard, and when it last started afresh.
    words_heard: f64,
    restarted_at: f64,
    /// The voices that a word can still need, and how many frames came before them.
    voices: VecDeque<VoiceFrame>,
    forgotten: usize,
    /// The number of frames, from the start of the recording, in which no voice can still be added.
    voices_known: usize,
}

#[derive(Debug)]
struct WaitingWord {
    word: Word,
    /// Known early for the last word before a long silence, so that the voices during the silence can be forgotten.
    speaker: Option<SpeakerId>,
}

impl Turns {
    /// For a Call with several people. It needs [`hear_voices`](Self::hear_voices) too.
    pub fn new() -> Self {
        Self::default()
    }

    /// Gives every word to the first Speaker, without a voices model.
    pub fn one_person() -> Self {
        Self { is_one_person: true, ..Self::default() }
    }

    /// Adds what the words model heard, also when that is nothing. `until` is how much of the recording it has heard now,
    /// in seconds.
    pub fn hear_words(&mut self, pieces: &[WordPiece], until: f64) {
        for piece in pieces {
            let text = piece.text.replace('▁', " ");
            let (start, end) = (self.restarted_at + piece.start, self.restarted_at + piece.end);
            match self.waiting.back_mut() {
                Some(WaitingWord { word, .. }) if self.is_open && !text.starts_with(' ') => {
                    word.text += &text;
                    // A full stop can come long after its word, and says nothing about when the word ended.
                    if start < word.end + LONGEST_WORD {
                        word.end = end;
                    }
                }
                _ => {
                    let word = Word { text: text.trim().to_owned(), start, end };
                    self.waiting.push_back(WaitingWord { word, speaker: None });
                    self.is_open = true;
                }
            }
        }
        self.words_heard = until;
        self.settle(false);
    }

    /// Adds what the voices model heard, also when that is nobody. `until` is the moment, in seconds, before which it will
    /// not add any more voices. While somebody talks and the model gives that only afterwards, it is the moment they began.
    pub fn hear_voices(&mut self, voices: &[Voice], until: f64) {
        self.voices_known = nearest_frame(until);
        let end = voices.iter().map(|voice| nearest_frame(voice.end)).fold(self.voices_known, usize::max);
        let count = end.saturating_sub(self.forgotten).max(self.voices.len());
        self.voices.resize(count, [0.0; MOST_SPEAKERS]);
        for voice in voices {
            let [start, end] = [voice.start, voice.end].map(|at| nearest_frame(at).saturating_sub(self.forgotten));
            for frame in self.voices.iter_mut().take(end).skip(start) {
                if let Some(level) = frame.get_mut(voice.speaker.0 as usize) {
                    *level = level.max(voice.level);
                }
            }
        }
        self.settle(false);
    }

    /// Call this after the words model gave its last words and started afresh. Its times then count from here.
    pub fn restart_words(&mut self) {
        self.is_open = false;
        self.restarted_at = self.words_heard;
        self.settle(false);
    }

    /// Everything heard so far.
    pub fn transcript(&self) -> &Transcript {
        &self.transcript
    }

    /// Gives the words that still wait to a Speaker, when both models have heard everything.
    pub fn finish(mut self) -> Transcript {
        self.is_open = false;
        self.settle(true);
        self.transcript
    }

    /// Moves the words whose Speaker is known into turns, and forgets the voices that no word needs any more.
    fn settle(&mut self, is_final: bool) {
        while let Some(WaitingWord { word, speaker }) = self.waiting.front() {
            let is_open = self.is_open && self.waiting.len() == 1;
            if is_open && self.words_heard < word.end + LONGEST_WORD + LONGEST_DELAY {
                break;
            }
            let Some(speaker) = speaker.or_else(|| self.speaker_of(word, is_final)) else { break };
            if is_open {
                self.waiting[0].speaker = Some(speaker);
                break;
            }
            if let Some(WaitingWord { word, .. }) = self.waiting.pop_front() {
                self.add(word, speaker);
            }
        }
        let pending: Vec<&str> =
            self.waiting.iter().map(|w| w.word.text.as_str()).filter(|text| !text.is_empty()).collect();
        self.transcript.pending = pending.join(" ");
        self.forget_voices();
    }

    fn add(&mut self, word: Word, speaker: SpeakerId) {
        if word.text.is_empty() {
            return;
        }
        let id = self.transcript.turns.len() as u32;
        match self.transcript.turns.last_mut() {
            Some(turn) if turn.speaker == speaker => {
                turn.text.push(' ');
                turn.text += &word.text;
                turn.end = word.end;
            }
            _ => self.transcript.turns.push(Turn { id, speaker, start: word.start, end: word.end, text: word.text }),
        }
    }

    fn forget_voices(&mut self) {
        let next_word = self.words_heard - LONGEST_DELAY;
        let oldest = match self.waiting.front() {
            Some(WaitingWord { word, speaker: None }) => next_word.min(word.start),
            _ => next_word,
        };
        let count = frame(oldest - LATENESS - SEARCH).saturating_sub(self.forgotten).min(self.voices.len());
        self.voices.drain(..count);
        self.forgotten += count;
    }

    /// Who talks most during a word, or else the nearest voice around it, or else whoever spoke last. Nothing when the
    /// voices to decide that are still to come.
    fn speaker_of(&self, word: &Word, is_final: bool) -> Option<SpeakerId> {
        if self.is_one_person {
            return Some(SpeakerId(0));
        }
        let start = word.start - LATENESS;
        let end = word.end.min(word.start + LONGEST_WORD) - LATENESS;
        let mut margin = 0.0;
        while margin <= SEARCH {
            let first = frame(start - margin);
            let last = frame(end + margin).max(first + 1);
            if !is_final && last > self.voices_known {
                return None;
            }
            if let Some(speaker) = self.loudest(first, last) {
                return Some(speaker);
            }
            margin += SEARCH_STEP;
        }
        Some(self.transcript.turns.last().map_or(SpeakerId(0), |turn| turn.speaker))
    }

    fn loudest(&self, first: usize, last: usize) -> Option<SpeakerId> {
        let last = last.saturating_sub(self.forgotten).min(self.voices.len());
        let first = first.saturating_sub(self.forgotten).min(last);
        let (mut totals, mut peak) = ([0.0; MOST_SPEAKERS], 0.0_f32);
        for voices in self.voices.range(first..last) {
            for (total, voice) in totals.iter_mut().zip(voices) {
                *total += voice;
                peak = peak.max(*voice);
            }
        }
        // Reversed, because `max_by` takes the last of equals and the first Speaker should win.
        let loudest = (0..MOST_SPEAKERS).rev().max_by(|a, b| totals[*a].total_cmp(&totals[*b]))?;
        (peak > VOICE).then_some(SpeakerId(loudest as u32))
    }
}

/// The frame that starts nearest to this moment. Rounding down would put 0.29 in frame 28.
fn nearest_frame(seconds: f64) -> usize {
    (seconds * FRAMES_PER_SECOND).round() as usize
}

/// The frame at this moment. Moments before the recording are the first frame.
fn frame(seconds: f64) -> usize {
    (seconds * FRAMES_PER_SECOND) as usize
}
