//! Decides which model hears which sound, and when a model has to start afresh.

use std::collections::VecDeque;

use steno_core::{
    SAMPLE_RATE,
    pause::Pauses,
    transcript::{self, Activity, Checkpoint, SourceId, Turn, Update},
    turns::{MOST_VOICES, Turns},
};
use steno_store::{Audio, Piece, Store};

use crate::{Heard, Result};

const SECOND: u64 = SAMPLE_RATE as u64;
/// The most sound in one step. Models that have to catch up hear long steps, and in between a new recording can go first.
const LONGEST_STEP: usize = 30 * SAMPLE_RATE as usize;
/// The model that hears whether anybody speaks takes this many samples at a time.
const VOICE_STEP: usize = 4096;
/// The model that tells Speakers apart gives a level for each of them every 10 ms.
const FRAME: u64 = SECOND / 100;

/// In a Call the words model starts afresh after this long, so that after a crash only the sound since then is heard again.
const REFRESH: u64 = 300 * SECOND;
/// It waits until nobody said anything for this long, and settles for less and less,
const GAP: u64 = SECOND;
/// down to nothing after this long.
const LONGEST: u64 = 600 * SECOND;
/// A fresh start hears this much from before it again. Without that the model misses whole sentences of people further
/// away, see `docs/research/speech-on-the-mac.md`.
const WARM_UP: u64 = 12 * SECOND;
/// After a crash the Speakers model hears this much again, to recognise everybody.
const RECOGNISE: u64 = 60 * SECOND;

/// The one microphone of a phone.
pub const MIC: SourceId = SourceId(0);

/// What Swift has to do next. A model that hears something for the first time (`is_first`) has to forget everything before
/// it. When nothing follows (`is_last`), it has to give what it still held back.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Step {
    /// Answer with [`Recording::hear_words`](crate::Recording::hear_words).
    Words { samples: Vec<f32>, is_first: bool, is_last: bool },
    /// Answer with [`Recording::hear_speakers`](crate::Recording::hear_speakers).
    Speakers { samples: Vec<f32>, is_first: bool, is_last: bool },
    /// Always whole pieces of 4,096 samples. Answer with [`Recording::hear_voice`](crate::Recording::hear_voice).
    Voice { samples: Vec<f32>, is_first: bool },
    /// Everything so far is heard. Ask again when there is more sound, or when the recording has stopped.
    Wait,
    /// Everything is heard and saved. The last words come with it, once.
    Done { heard: Heard },
}

/// A word or a part of one. The moments count samples since the words model started afresh.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Token {
    pub text: String,
    pub start: u64,
    pub end: u64,
}

/// The sound of one recording, as it is in the store.
pub struct Tape<'a> {
    pub store: &'a Store,
    pub audio: Audio,
    /// Whether no more sound comes.
    pub is_over: bool,
}

#[derive(Default)]
struct Sound {
    samples: Vec<f32>,
    /// Where the sound goes on, when there is a gap right after the samples.
    gap_until: Option<u64>,
    /// Whether nothing comes after the samples.
    is_end: bool,
}

/// Sound that was read before a model needs it. The store finds a place by reading a recording backwards from its end, so
/// a model that is an hour behind would otherwise read that hour again for every step.
#[derive(Default)]
struct Ahead {
    pieces: Vec<Piece>,
    /// Whether the recording ends with these.
    is_end: bool,
}

/// How many pieces to read ahead: five minutes, or 19 MB.
const MOST_AHEAD: usize = 300;

impl Ahead {
    /// Whether these are enough for a whole step. Otherwise there can be more in the store by now.
    fn has(&self, moment: u64) -> bool {
        let starts = self.pieces.first().is_some_and(|piece| piece.start <= moment);
        starts && (self.is_end || self.pieces.last().is_some_and(|last| end_of(last) >= moment + LONGEST_STEP as u64))
    }
}

fn end_of(piece: &Piece) -> u64 {
    piece.start + piece.samples.len() as u64
}

impl Tape<'_> {
    fn read(&self, ahead: &mut Ahead, from: u64) -> Result<Sound> {
        if !ahead.has(from) {
            *ahead = Ahead { pieces: Vec::new(), is_end: self.is_over };
            if let Some(mut listener) = self.store.listen(self.audio)? {
                // The sound around a damaged piece is still good, so that one counts as a gap.
                let good =
                    listener.pieces_from(from).filter(|piece| !matches!(piece, Err(steno_store::Error::Damaged)));
                ahead.pieces = good.take(MOST_AHEAD).collect::<steno_store::Result<_>>()?;
                ahead.is_end &= ahead.pieces.len() < MOST_AHEAD;
            }
        }
        let mut sound = Sound::default();
        for piece in ahead.pieces.iter().skip_while(|piece| end_of(piece) <= from) {
            let end = from + sound.samples.len() as u64;
            if piece.start > end {
                sound.gap_until = Some(piece.start);
                return Ok(sound);
            }
            if sound.samples.len() >= LONGEST_STEP {
                return Ok(sound);
            }
            sound.samples.extend_from_slice(&piece.samples[(end - piece.start) as usize..]);
        }
        sound.is_end = ahead.is_end;
        Ok(sound)
    }

    /// Where to begin so that a model has heard a while of sound before this moment, without a gap in it.
    fn warm_up_for(&self, moment: u64) -> Result<u64> {
        let first = moment.saturating_sub(WARM_UP);
        let (mut start, mut end) = (first, first);
        if let Some(mut listener) = self.store.listen(self.audio)? {
            for piece in listener.pieces_from(first).filter_map(|piece| piece.ok()) {
                if piece.start >= moment {
                    break;
                }
                if piece.start > end {
                    start = piece.start;
                }
                end = end_of(&piece);
            }
        }
        // A gap right before the moment itself.
        Ok(if end < moment { moment } else { start })
    }
}

/// How far a model is.
struct Reader {
    /// Where the sound for its next step begins.
    next: u64,
    is_first: bool,
    is_done: bool,
}

impl Reader {
    fn at(moment: u64) -> Self {
        Self { next: moment, is_first: true, is_done: false }
    }
}

struct Words {
    reader: Reader,
    /// The model counts from here.
    began: u64,
    /// What it says about sound before this moment is in a turn already.
    from: u64,
    /// When its last word began.
    last: u64,
    /// What to do when it has answered.
    then: Then,
}

enum Then {
    GoOn,
    StartAfresh(u64),
    End,
}

impl Words {
    fn starting_at(moment: u64, began: u64) -> Self {
        Self { reader: Reader::at(began), began, from: moment, last: moment, then: Then::GoOn }
    }
}

enum Company {
    /// One person near the phone. The words start afresh after every pause, see [`Pauses`].
    Alone {
        reader: Reader,
        pauses: Pauses,
        /// The moments where the words model still has to start afresh.
        found: VecDeque<u64>,
    },
    Several {
        reader: Reader,
        /// How many samples the model was given, and how many levels it gave for them.
        given: u64,
        frames: u64,
        /// The model doesn't notice gaps. So this says which moment belongs to which of the samples that it was given.
        parts: VecDeque<(u64, u64)>,
    },
}

pub struct Hearing {
    turns: Option<Turns>,
    words: Words,
    company: Company,
    ahead: Ahead,
}

impl Hearing {
    /// A Memo is short, so it always starts at the beginning.
    pub fn of_memo() -> Self {
        let company = Company::Alone { reader: Reader::at(0), pauses: Pauses::default(), found: VecDeque::new() };
        Self { turns: Some(Turns::one_person(MIC)), words: Words::starting_at(0, 0), company, ahead: Ahead::default() }
    }

    /// Goes on after the stored turns, when there are any.
    pub fn of_call(stored: &[Turn], resume_from: Checkpoint, tape: &Tape) -> Result<Self> {
        let mut turns = Turns::new(MIC);
        let mut voices_from = 0;
        if !stored.is_empty() || resume_from != Checkpoint::default() {
            turns = turns.resume(stored, resume_from);
            voices_from = resume_from.moment.saturating_sub(RECOGNISE);
            turns.restart_voices(voices_from);
        }
        let words = Words::starting_at(resume_from.moment, tape.warm_up_for(resume_from.moment)?);
        let parts = VecDeque::from([(0, voices_from)]);
        let company = Company::Several { reader: Reader::at(voices_from), given: 0, frames: 0, parts };
        Ok(Self { turns: Some(turns), words, company, ahead: Ahead::default() })
    }

    /// Gives what Swift has to do, and what changed when that is nothing more.
    pub fn next_step(&mut self, tape: &Tape) -> Result<(Step, Option<Update>)> {
        let words_go_first = match &self.company {
            Company::Alone { reader, found, .. } => {
                reader.is_done || self.words.reader.next < found.front().copied().unwrap_or(reader.next)
            }
            Company::Several { reader, .. } => reader.is_done || self.words.reader.next <= reader.next,
        };
        let step = if words_go_first {
            self.step_for_words(tape)?.map_or_else(|| self.step_for_company(tape), |step| Ok(Some(step)))?
        } else {
            self.step_for_company(tape)?.map_or_else(|| self.step_for_words(tape), |step| Ok(Some(step)))?
        };
        if let Some(step) = step {
            return Ok((step, None));
        }
        let (Company::Alone { reader, .. } | Company::Several { reader, .. }) = &self.company;
        if self.words.reader.is_done && reader.is_done {
            return Ok((Step::Done { heard: Heard::default() }, self.turns.take().map(Turns::finish)));
        }
        Ok((Step::Wait, None))
    }

    fn step_for_words(&mut self, tape: &Tape) -> Result<Option<Step>> {
        if self.words.reader.is_done {
            return Ok(None);
        }
        let next = self.words.reader.next;
        let (mut sound, mut pause) = (tape.read(&mut self.ahead, next)?, None);
        if let Company::Alone { reader, found, .. } = &self.company {
            pause = found.front().copied();
            let known = pause.unwrap_or(if reader.is_done { u64::MAX } else { reader.next });
            let most = known.saturating_sub(next);
            if sound.samples.len() as u64 > most {
                sound.samples.truncate(most as usize);
                (sound.gap_until, sound.is_end) = (None, false);
            }
        }
        let end = next + sound.samples.len() as u64;
        self.words.then = match (pause, sound.gap_until) {
            (Some(pause), _) if pause <= end => Then::StartAfresh(pause),
            (_, Some(gap)) => Then::StartAfresh(gap),
            _ if sound.is_end => Then::End,
            _ => Then::GoOn,
        };
        let is_last = !matches!(self.words.then, Then::GoOn);
        if sound.samples.is_empty() && !is_last {
            return Ok(None);
        }
        self.words.reader.next = end;
        let is_first = std::mem::take(&mut self.words.reader.is_first);
        Ok(Some(Step::Words { samples: sound.samples, is_first, is_last }))
    }

    fn step_for_company(&mut self, tape: &Tape) -> Result<Option<Step>> {
        loop {
            match &mut self.company {
                Company::Alone { reader, pauses, .. } => {
                    if reader.is_done {
                        return Ok(None);
                    }
                    let mut sound = tape.read(&mut self.ahead, reader.next)?;
                    sound.samples.truncate(sound.samples.len() / VOICE_STEP * VOICE_STEP);
                    if !sound.samples.is_empty() {
                        reader.next += sound.samples.len() as u64;
                        let is_first = std::mem::take(&mut reader.is_first);
                        return Ok(Some(Step::Voice { samples: sound.samples, is_first }));
                    }
                    // Less than a whole piece before a gap or the end can't hold a pause.
                    if let Some(gap) = sound.gap_until {
                        (reader.next, *pauses) = (gap, Pauses::default());
                        continue;
                    }
                    reader.is_done = sound.is_end;
                    return Ok(None);
                }
                Company::Several { reader, given, parts, .. } => {
                    if reader.is_done {
                        return Ok(None);
                    }
                    let sound = tape.read(&mut self.ahead, reader.next)?;
                    if let (true, Some(gap)) = (sound.samples.is_empty(), sound.gap_until) {
                        reader.next = gap;
                        parts.push_back((*given, gap));
                        continue;
                    }
                    reader.is_done = sound.is_end;
                    if sound.samples.is_empty() && (!sound.is_end || *given == 0) {
                        return Ok(None);
                    }
                    reader.next += sound.samples.len() as u64;
                    *given += sound.samples.len() as u64;
                    let is_first = std::mem::take(&mut reader.is_first);
                    return Ok(Some(Step::Speakers { samples: sound.samples, is_first, is_last: sound.is_end }));
                }
            }
        }
    }

    /// `until` is how far the words model has worked through the sound since it started afresh. It gives no more words
    /// from before that.
    pub fn hear_words(&mut self, tokens: Vec<Token>, until: u64, tape: &Tape) -> Result<Vec<Update>> {
        let Words { began, from, .. } = self.words;
        let tokens: Vec<_> = tokens
            .into_iter()
            .map(|Token { text, start, end }| transcript::Token { text, start: began + start, end: began + end })
            .filter(|token| token.start >= from)
            .collect();
        self.words.last = tokens.last().map_or(self.words.last, |token| token.start);
        let written = if matches!(self.words.then, Then::GoOn) { began + until } else { self.words.reader.next };
        let mut updates: Vec<_> = self.turns.iter_mut().map(|turns| turns.hear_words(&tokens, written)).collect();
        if matches!(self.words.then, Then::GoOn) && matches!(self.company, Company::Several { .. }) {
            updates.extend(self.refresh_words(written, tape)?);
        }
        updates.extend(self.words_answered());
        Ok(updates)
    }

    fn words_answered(&mut self) -> Option<Update> {
        match std::mem::replace(&mut self.words.then, Then::GoOn) {
            Then::GoOn => None,
            Then::End => {
                self.words.reader.is_done = true;
                None
            }
            Then::StartAfresh(at) => {
                if let Company::Alone { found, .. } = &mut self.company {
                    found.pop_front_if(|pause| *pause <= at);
                }
                self.words = Words::starting_at(at, at);
                self.turns.as_mut().map(|turns| turns.restart_words(at))
            }
        }
    }

    /// Starts the words model afresh in the middle of a silence, when it has listened for long enough.
    fn refresh_words(&mut self, written: u64, tape: &Tape) -> Result<Option<Update>> {
        let silent_from = self.words.last.max(written.saturating_sub(2 * GAP));
        let silence = written.saturating_sub(silent_from);
        let age = written.saturating_sub(self.words.from);
        if age <= REFRESH || silence <= GAP * LONGEST.saturating_sub(age) / (LONGEST - REFRESH) {
            return Ok(None);
        }
        let middle = silent_from.midpoint(written);
        self.words = Words::starting_at(middle, tape.warm_up_for(middle)?);
        Ok(self.turns.as_mut().map(|turns| turns.restart_words(middle)))
    }

    /// Eight levels from 0 to 1 for every 10 ms, right after those of the last time.
    pub fn hear_speakers(&mut self, levels: &[f32]) -> Option<Update> {
        let Company::Several { frames, parts, .. } = &mut self.company else { return None };
        let mut activity = Vec::with_capacity(levels.len());
        let mut until = 0;
        for levels in levels.as_chunks::<MOST_VOICES>().0 {
            let sample = *frames * FRAME;
            while parts.get(1).is_some_and(|(first, _)| *first <= sample) {
                parts.pop_front();
            }
            let (first, moment) = parts[0];
            let start = moment + sample - first;
            until = start + FRAME;
            let voices = levels.iter().enumerate();
            activity.extend(voices.map(|(voice, level)| Activity {
                voice: voice as u32,
                start,
                end: until,
                level: *level,
            }));
            *frames += 1;
        }
        self.turns.as_mut().map(|turns| turns.hear_voices(&activity, until))
    }

    /// How likely it is that somebody talks, for every 4,096 samples of the last step.
    pub fn hear_voice(&mut self, chances: &[f32]) {
        let Company::Alone { reader, pauses, found, .. } = &mut self.company else { return };
        let first = reader.next - (chances.len() * VOICE_STEP) as u64;
        let ends = (1..).map(|count| first + count * VOICE_STEP as u64);
        found.extend(
            ends.zip(chances).filter(|(_, chance)| pauses.hear(**chance, VOICE_STEP as u64)).map(|(end, _)| end),
        );
    }
}
