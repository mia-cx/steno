//! Remembers who talked when, across restarts of the voices model.

use std::collections::VecDeque;

use crate::{SAMPLE_RATE, transcript::Activity};

/// How many people the voices model can tell apart.
pub const MOST_VOICES: usize = 8;
const FRAME: u64 = SAMPLE_RATE as u64 / 100;
/// How sure the voices model has to be that somebody talks.
const VOICE: f32 = 0.3;
/// How much audio to remember for recognising people after a restart.
const REMEMBERED: u64 = 60 * SAMPLE_RATE as u64;
/// Two runs mean the same person when the time in which both heard them is more than this part of the time in which
/// either did.
const SAME_PERSON: f64 = 0.5;

/// Somebody the voices model told apart, counted over all its runs.
pub type Person = u32;

/// How sure the model is that each of its voices talks during 10 ms, and who they are.
#[derive(Debug, Clone)]
struct Frame {
    people: [Person; MOST_VOICES],
    levels: [f32; MOST_VOICES],
}

#[derive(Debug)]
pub struct Voices {
    frames: VecDeque<Frame>,
    /// How many frames came before the first in `frames`.
    forgotten: usize,
    /// How many frames, from the start of the recording, the model has heard completely.
    known: usize,
    /// Who each voice of the current run is.
    people: [Person; MOST_VOICES],
    person_count: u32,
    /// Whether the frames come from stored turns. That is good enough to recognise people, and not to give them words.
    is_guessed: bool,
    /// A new run of the model, until it has heard as much as the run before.
    rerun: Option<Box<Voices>>,
}

impl Default for Voices {
    fn default() -> Self {
        Self::starting_at(0)
    }
}

impl Voices {
    fn starting_at(frame: usize) -> Self {
        Self {
            frames: VecDeque::new(),
            forgotten: frame,
            known: frame,
            people: std::array::from_fn(|voice| voice as Person),
            person_count: MOST_VOICES as u32,
            is_guessed: false,
            rerun: None,
        }
    }

    pub fn hear(&mut self, activity: &[Activity], until: u64) {
        if let Some(mut rerun) = self.rerun.take() {
            rerun.hear(activity, until);
            if rerun.known < self.known {
                self.rerun = Some(rerun);
            } else {
                self.go_on_with(*rerun);
            }
            return;
        }
        self.known = self.known.max((until / FRAME) as usize);
        let end = activity.iter().map(|a| nearest_frame(a.end)).fold(self.known, usize::max);
        let count = end.saturating_sub(self.forgotten).max(self.frames.len());
        self.frames.resize(count, Frame { people: self.people, levels: [0.0; MOST_VOICES] });
        for Activity { voice, start, end, level } in activity {
            for frame in self.frames_between(*start, *end) {
                if let Some(known) = frame.levels.get_mut(*voice as usize) {
                    *known = known.max(*level);
                }
            }
        }
    }

    fn frames_between(&mut self, start: u64, end: u64) -> impl Iterator<Item = &mut Frame> {
        let [start, end] = [start, end].map(|at| nearest_frame(at).saturating_sub(self.forgotten));
        self.frames.iter_mut().take(end).skip(start)
    }

    /// Goes on after an earlier recording that lasted until this moment, from who talked when in it. Everybody in it is
    /// below `person_count`. Call [`restart`](Self::restart) next, because the model numbers people afresh.
    pub fn resume(talked: impl Iterator<Item = (Person, u64, u64)>, person_count: u32, until: u64) -> Self {
        let known = (until / FRAME) as usize;
        let mut voices = Self::starting_at(known.saturating_sub((REMEMBERED / FRAME) as usize));
        let silence = Frame { people: voices.people, levels: [0.0; MOST_VOICES] };
        voices.frames.resize(known - voices.forgotten, silence);
        voices.known = known;
        voices.is_guessed = true;
        voices.person_count = person_count.max(MOST_VOICES as u32);
        for (person, start, end) in talked {
            for frame in voices.frames_between(start, end) {
                (frame.people[0], frame.levels[0]) = (person, 1.0);
            }
        }
        voices
    }

    /// From now on the model numbers people afresh, and hears the audio from this moment on, also what it heard before.
    pub fn restart(&mut self, from: u64) {
        let from = ((from / FRAME) as usize).max(self.forgotten);
        self.rerun = Some(Box::new(Self::starting_at(from)));
    }

    /// Takes over what a new run heard after this one, with its voices matched to the people known here.
    fn go_on_with(&mut self, rerun: Voices) {
        self.people = self.recognise(&rerun);
        self.person_count += MOST_VOICES as u32;
        let next = if self.is_guessed { rerun.forgotten } else { self.known.max(rerun.forgotten) };
        self.is_guessed = false;
        self.frames.truncate(next - self.forgotten);
        self.frames.resize(next - self.forgotten, Frame { people: self.people, levels: [0.0; MOST_VOICES] });
        let new = rerun.frames.into_iter().skip(next - rerun.forgotten);
        self.frames.extend(new.map(|frame| Frame { people: self.people, ..frame }));
        self.known = rerun.known;
    }

    /// Who the voices of a new run are: whoever talked at the same moments, or else somebody new.
    fn recognise(&self, rerun: &Voices) -> [Person; MOST_VOICES] {
        // In frames: how long each person and each voice talked, and how long they did so together.
        let mut talked = vec![0; self.person_count as usize];
        let mut heard = [0; MOST_VOICES];
        let mut together = vec![[0; MOST_VOICES]; self.person_count as usize];
        let both_heard = self.frames.iter().skip(rerun.forgotten - self.forgotten);
        for (old, new) in both_heard.zip(&rerun.frames) {
            let talking =
                |frame: &Frame| (0..MOST_VOICES).filter(|voice| frame.levels[*voice] > VOICE).collect::<Vec<_>>();
            let new = talking(new);
            for voice in &new {
                heard[*voice] += 1;
            }
            for person in talking(old).into_iter().map(|voice| old.people[voice] as usize) {
                talked[person] += 1;
                for voice in &new {
                    together[person][*voice] += 1;
                }
            }
        }

        let mut matches = Vec::new();
        for (person, together) in together.iter().enumerate() {
            for (voice, both) in together.iter().enumerate().filter(|(_, both)| **both > 0) {
                let likeness = f64::from(*both) / f64::from(talked[person] + heard[voice] - both);
                if likeness > SAME_PERSON {
                    matches.push((likeness, person as Person, voice));
                }
            }
        }
        matches.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut people = [None; MOST_VOICES];
        for (_, person, voice) in matches {
            if people[voice].is_none() && !people.contains(&Some(person)) {
                people[voice] = Some(person);
            }
        }
        std::array::from_fn(|voice| people[voice].unwrap_or(self.person_count + voice as Person))
    }

    /// Forgets what came before this moment, except what a restart can still need. A new run that is still catching up
    /// needs everything from where it began.
    pub fn forget_before(&mut self, moment: u64) {
        if self.rerun.is_some() {
            return;
        }
        let oldest = ((moment / FRAME) as usize).min(self.known.saturating_sub((REMEMBERED / FRAME) as usize));
        let count = oldest.saturating_sub(self.forgotten).min(self.frames.len());
        self.frames.drain(..count);
        self.forgotten += count;
    }

    /// Who talks most between two moments. `Err` when the model has not heard all of that yet, unless this `is_final`.
    pub fn loudest(&self, start: u64, end: u64, is_final: bool) -> Result<Option<Person>, NotHeardYet> {
        let first = (start / FRAME) as usize;
        let last = ((end / FRAME) as usize).max(first + 1);
        if !is_final && last > self.known {
            return Err(NotHeardYet);
        }
        let last = last.saturating_sub(self.forgotten).min(self.frames.len());
        let first = first.saturating_sub(self.forgotten).min(last);
        let (mut totals, mut peak) = (vec![0.0; self.person_count as usize], 0.0_f32);
        for frame in self.frames.range(first..last) {
            for (person, level) in frame.people.iter().zip(frame.levels) {
                totals[*person as usize] += level;
                peak = peak.max(level);
            }
        }
        // Reversed, because `max_by` takes the last of equals and the first person should win.
        let loudest = (0..self.person_count).rev().max_by(|a, b| totals[*a as usize].total_cmp(&totals[*b as usize]));
        Ok(loudest.filter(|_| peak > VOICE))
    }
}

/// The voices model still has to hear this part of the recording.
#[derive(Debug)]
pub struct NotHeardYet;

/// The frame that starts nearest to this moment.
fn nearest_frame(moment: u64) -> usize {
    ((moment + FRAME / 2) / FRAME) as usize
}
