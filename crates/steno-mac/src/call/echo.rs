//! Takes what the app plays out of what the microphone hears, for when somebody uses speakers.
use crate::sound::Chunk;
use sonora_aec3::{block::Block, block_processor::BlockProcessor, common::BLOCK_SIZE, config::EchoCanceller3Config};
use std::collections::VecDeque;

/// The canceller counts samples like 16-bit numbers.
const SCALE: f32 = 32_768.;
/// How far the app's sound is moved forward, in samples: 10 milliseconds. An echo may only come after its sound, also
/// when two devices disagree a little about the time.
const AHEAD: u64 = 160;
/// How long the microphone waits for the app's sound, in samples: 0.3 seconds. An app that is quiet delivers nothing,
/// and then there is nothing to wait for either.
const WAIT: u64 = 4_800;
/// How much of the app's sound is kept while there is no microphone: 10 seconds.
const KEPT: usize = 160_000;

/// Samples in a row from some place on.
#[derive(Default)]
struct Line {
    start: u64,
    samples: VecDeque<f32>,
}

impl Line {
    fn end(&self) -> u64 {
        self.start + self.samples.len() as u64
    }

    /// Fills a gap with silence.
    fn push(&mut self, chunk: &Chunk) {
        let gap = chunk.at.saturating_sub(self.end());
        if self.samples.is_empty() || gap > KEPT as u64 {
            self.samples.clear();
            self.start = chunk.at;
        } else {
            self.samples.extend(std::iter::repeat_n(0., gap as usize));
        }
        self.samples.extend(&chunk.samples);
    }

    fn forget_until(&mut self, place: u64) {
        let count = (place.saturating_sub(self.start) as usize).min(self.samples.len());
        self.samples.drain(..count);
        self.start += count as u64;
    }

    fn at(&self, place: u64) -> f32 {
        place.checked_sub(self.start).and_then(|n| self.samples.get(n as usize)).copied().unwrap_or(0.)
    }
}

pub struct Echo {
    canceller: BlockProcessor,
    app: Line,
    microphone: Line,
    /// The place of the next block that goes in.
    next: u64,
    /// The place of the next sample that comes out. The canceller is one block behind.
    out: u64,
    /// Whether the next block is the first after a gap. What comes out for it belongs to the time before.
    is_first: bool,
}

/// WebRTC's settings are for people who listen, and press hard on everything while two people talk. A speech model needs
/// the person whole. So with only the app speaking everything stays as strict, and it notices the person sooner, and
/// then takes away no more than it is sure of. In a made-up room that takes away as much echo, and leaves the
/// person at about 90% instead of 67%.
fn settings() -> EchoCanceller3Config {
    /// More echo than there ever is.
    const NEVER: f32 = 1e6;
    let mut config = EchoCanceller3Config::default();
    let detection = &mut config.suppressor.dominant_nearend_detection;
    (detection.enr_threshold, detection.trigger_threshold) = (0.5, 3);
    let tuning = &mut config.suppressor.nearend_tuning;
    for mask in [&mut tuning.mask_lf, &mut tuning.mask_hf] {
        (mask.enr_transparent, mask.enr_suppress) = (NEVER, 2. * NEVER);
    }
    config
}

impl Echo {
    pub fn new() -> Self {
        let canceller = BlockProcessor::new(&settings(), 16_000, 1, 1);
        Self { canceller, app: Line::default(), microphone: Line::default(), next: 0, out: 0, is_first: true }
    }

    /// What the app plays. This can let out microphone sound that waited for it.
    pub fn hear_app(&mut self, chunk: &Chunk) -> Option<Chunk> {
        self.app.push(chunk);
        self.app.forget_until(self.app.end().saturating_sub(KEPT as u64));
        self.run(false, false)
    }

    /// What the microphone hears. `is_louder` says that its volume changed. The places of what comes out are the same
    /// as those of what went in.
    pub fn hear_microphone(&mut self, chunk: &Chunk, is_louder: bool) -> [Option<Chunk>; 2] {
        // A gap has to stay a gap, so what is before it comes out first.
        let rest = if chunk.at == self.microphone.end() { None } else { self.finish() };
        self.microphone.push(chunk);
        if self.is_first {
            (self.next, self.out) = (self.microphone.start, self.microphone.start);
        }
        [rest, self.run(false, is_louder)]
    }

    /// Lets out what still waits.
    pub fn finish(&mut self) -> Option<Chunk> {
        let rest = self.run(true, false);
        self.is_first = true;
        self.microphone.samples.clear();
        rest
    }

    fn run(&mut self, is_last: bool, mut is_louder: bool) -> Option<Chunk> {
        const BLOCK: u64 = BLOCK_SIZE as u64;
        /// Louder than this, the microphone can't follow the echo any more.
        const FULL: f32 = 0.99 * SCALE;
        let (at, end) = (self.out, self.microphone.end());
        let mut samples = Vec::new();
        while self.out < end {
            let is_coming = self.app.end() < self.next + AHEAD + BLOCK && self.app.end() + WAIT > end;
            if !is_last && (self.next + BLOCK > end || is_coming) {
                break;
            }
            let (mut played, mut heard) = (Block::new(1, 1), Block::new(1, 1));
            for n in 0..BLOCK_SIZE {
                played.view_mut(0, 0)[n] = self.app.at(self.next + AHEAD + n as u64) * SCALE;
                heard.view_mut(0, 0)[n] = self.microphone.at(self.next + n as u64) * SCALE;
            }
            let is_full = heard.view(0, 0).iter().any(|sample| sample.abs() > FULL);
            self.canceller.buffer_render(&played);
            self.canceller.process_capture(is_louder, is_full, None, &mut heard);
            is_louder = false;
            self.next += BLOCK;
            if !std::mem::take(&mut self.is_first) {
                let count = (end - self.out).min(BLOCK);
                samples.extend(heard.view(0, 0)[..count as usize].iter().map(|sample| sample / SCALE));
                self.out += count;
            }
        }
        self.microphone.forget_until(self.next);
        self.app.forget_until(self.next);
        (!samples.is_empty()).then_some(Chunk { at, samples })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Something like speech: noise in syllables, with the high tones taken off. Another `voice` gives other noise and
    /// another rhythm.
    pub fn speech(voice: u32, seconds: usize) -> Vec<f32> {
        let mut state = 0x9E37_79B9u32.wrapping_mul(voice * 2 + 1);
        let mut low = [0f32; 2];
        let pace = 3.1 + voice as f32 * 0.9;
        (0..seconds * 16_000)
            .map(|n| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let noise = state as f32 / u32::MAX as f32 * 2. - 1.;
                low[0] += 0.35 * (noise - low[0]);
                low[1] += 0.35 * (low[0] - low[1]);
                let syllable = (n as f32 / 16_000. * pace * std::f32::consts::TAU).sin().max(0.);
                low[1] * syllable * 0.6
            })
            .collect()
    }

    /// What a microphone hears in a quiet room, at -59 dB. In perfect silence the canceller mistakes the first echo.
    fn noise(count: usize) -> impl Iterator<Item = f32> {
        let next = |state: &u32| Some(state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223));
        std::iter::successors(Some(7), next).map(|state| (state as f32 / u32::MAX as f32 - 0.5) * 0.004).take(count)
    }

    pub fn energy(samples: &[f32]) -> f32 {
        samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32
    }

    pub fn decibels(ratio: f32) -> f32 {
        10. * ratio.log10()
    }

    /// The part of `heard` that is `voice`, as a volume from 0 to 1.
    pub fn share(heard: &[f32], voice: &[f32]) -> f32 {
        heard.iter().zip(voice).map(|(heard, voice)| heard * voice).sum::<f32>()
            / voice.iter().map(|voice| voice * voice).sum::<f32>()
    }

    /// A room with a laptop: a small loudspeaker that distorts a little, then a delay, and reverb that dies out in 0.15
    /// seconds and together is 10 dB below the direct sound.
    pub fn room(played: &[f32], delay: usize) -> Vec<f32> {
        const DIRECT: f32 = 0.38;
        let walls = speech(7, 1);
        let mut reverb: Vec<f32> = (0..100).map(|n| walls[2_000 + n * 7] * (-(n as f32) / 35.).exp()).collect();
        let volume = DIRECT * 0.316 / reverb.iter().map(|wall| wall * wall).sum::<f32>().sqrt();
        reverb.iter_mut().for_each(|wall| *wall *= volume);
        let speaker: Vec<f32> = played.iter().map(|sample| (sample * 0.8).tanh() / 0.8).collect();
        let from = |n: usize, back: usize| n.checked_sub(back).map_or(0., |n| speaker[n]);
        let paths = || reverb.iter().enumerate().map(|(wall, volume)| (delay + 40 + wall * 23, *volume));
        let hear =
            |n| std::iter::once((delay, DIRECT)).chain(paths()).map(|(back, volume)| volume * from(n, back)).sum();
        (0..played.len()).map(hear).collect()
    }

    fn clean(app: &[f32], microphone: &[f32]) -> Vec<f32> {
        let mut echo = Echo::new();
        let mut out = vec![0.; microphone.len()];
        let mut keep = |chunk: Option<Chunk>| {
            let Some(chunk) = chunk else { return };
            out[chunk.at as usize..chunk.end() as usize].copy_from_slice(&chunk.samples);
        };
        // The microphone comes first, in other sizes than the app.
        for at in (0..microphone.len()).step_by(170) {
            let piece =
                |samples: &[f32]| Chunk { at: at as u64, samples: samples[at..(at + 170).min(samples.len())].into() };
            echo.hear_microphone(&piece(microphone), false).into_iter().for_each(&mut keep);
            keep(echo.hear_app(&piece(app)));
        }
        keep(echo.finish());
        out
    }

    #[test]
    fn an_echo_goes_and_the_person_stays() {
        const SECOND: usize = 16_000;
        let app = speech(1, 12);
        // Only the app speaks at first, and the person speaks over it from 7 seconds on.
        let mut person = speech(2, 12);
        person[..7 * SECOND].fill(0.);
        let check = |delay: usize| {
            let echo = room(&app, delay * 16);
            let sounds = echo.iter().zip(&person).zip(noise(app.len()));
            let microphone: Vec<f32> = sounds.map(|((echo, person), noise)| echo + person + noise).collect();
            let out = clean(&app, &microphone);
            let (alone, both) = (4 * SECOND..7 * SECOND, 8 * SECOND..12 * SECOND);
            let softer = decibels(energy(&echo[alone.clone()]) / energy(&out[alone]));
            let stays = share(&out[both.clone()], &person[both.clone()]);
            let rest: Vec<f32> = both.clone().map(|n| out[n] - person[n] * stays).collect();
            let clear = decibels(energy(&person[both]) * stays * stays / energy(&rest));
            println!("{delay} ms: echo {softer:.0} dB softer, person at {stays:.2} and {clear:.0} dB above the rest");
            assert!(softer > 20. && stays > 0.8 && clear > 8., "{softer} {stays} {clear}");
        };
        std::thread::scope(|scope| {
            [30, 100, 180, 280].map(|delay| scope.spawn(move || check(delay))).map(|run| run.join().unwrap())
        });
    }

    #[test]
    fn without_sound_from_the_app_nothing_changes_or_waits() {
        let person = speech(2, 2);
        let mut echo = Echo::new();
        let mut last = 0;
        for at in (0..person.len()).step_by(160) {
            let chunk = Chunk { at: at as u64, samples: person[at..at + 160].into() };
            for out in echo.hear_microphone(&chunk, false).into_iter().flatten() {
                assert_eq!(out.at, last);
                last = out.end();
            }
            // Once it knows that nothing comes, less than two blocks wait.
            assert!(at < WAIT as usize || last + 2 * BLOCK_SIZE as u64 > chunk.end());
        }
    }

    #[test]
    fn a_gap_in_the_microphone_stays_a_gap() {
        let mut echo = Echo::new();
        let chunk = |at, count| Chunk { at, samples: vec![0.1; count] };
        let mut out = Vec::new();
        out.extend(echo.hear_app(&chunk(0, 20_000)));
        out.extend(echo.hear_microphone(&chunk(0, 1_000), false).into_iter().flatten());
        out.extend(echo.hear_microphone(&chunk(9_000, 1_000), false).into_iter().flatten());
        out.extend(echo.finish());
        let mut places: Vec<_> = out.iter().map(|chunk| (chunk.at, chunk.end())).collect();
        places.dedup_by(|next, last| {
            last.1 == next.0 && {
                last.1 = next.1;
                true
            }
        });
        assert_eq!(places, [(0, 1_000), (9_000, 10_000)]);
    }
}
