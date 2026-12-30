//! Raises a microphone that a call app made almost silent.
use super::Chunk;
use std::collections::VecDeque;

/// Makes a microphone loud enough for speech models. Keep one for a whole recording, and give it every chunk in order:
///
/// ```
/// use steno_mac::microphone::{Chunk, Loudness};
///
/// let mut loudness = Loudness::default();
/// let chunk = Chunk { at: 0, samples: vec![0.1; 160] };
/// let for_the_model = loudness.raise(&chunk);
/// // `chunk` is what gets recorded. A microphone that is loud enough comes out as it went in.
/// assert_eq!(for_the_model, chunk);
/// ```
///
/// Some call apps use Apple's voice processing, and then the built-in microphone gets 26 to 53 decibels quieter for
/// every other app. This finds it by the sound alone: speech that stands out from the noise, but far too soft. That
/// takes some tenths of a second of speech. A [`call`](crate::call) does this by itself.
#[derive(Default)]
pub struct Loudness {
    /// How loud the last pieces of 0.1 seconds were.
    pieces: VecDeque<f32>,
    /// The piece that isn't whole yet: its energy and its length.
    piece: (f32, usize),
    volume: Option<f32>,
}

/// 0.1 seconds.
const PIECE: usize = 1_600;
/// 30 seconds.
const REMEMBERED: usize = 300;
/// Speech below this is too soft: -42 dB. Normal speech is about -23 dB, and the least that was ever measured with
/// the fault is 26 dB less.
const QUIET: f32 = 0.008;
/// What it becomes: -25 dB.
const WANTED: f32 = 0.056;
/// Speech is at least four times as loud as the noise around it, which is 12 dB.
const STANDS_OUT: f32 = 4.;
/// The noise may not become louder than -46 dB.
const NOISE: f32 = 0.005;

impl Loudness {
    /// Whether the microphone is too quiet now.
    pub fn is_quiet(&self) -> bool {
        self.volume.is_some()
    }

    /// A copy for the model, at the same place.
    pub fn raise(&mut self, chunk: &Chunk) -> Chunk {
        for sample in &chunk.samples {
            self.piece.0 += sample * sample;
            self.piece.1 += 1;
            if self.piece.1 == PIECE {
                let level = (self.piece.0 / PIECE as f32).sqrt();
                self.piece = (0., 0);
                // Before a device starts there are zeros, which say nothing about the room.
                if level > 0. {
                    self.pieces.push_back(level);
                }
                if self.pieces.len() > REMEMBERED {
                    self.pieces.pop_front();
                }
                self.volume = self.decide();
            }
        }
        let peak = chunk.samples.iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
        // When the microphone gets its own level back in the middle, this keeps it from getting far too loud.
        let volume = self.volume.unwrap_or(1.).min((0.9 / peak).max(1.));
        Chunk { at: chunk.at, samples: chunk.samples.iter().map(|sample| sample * volume).collect() }
    }

    /// `None` when the level is right, or when nobody spoke yet.
    fn decide(&self) -> Option<f32> {
        let mut sorted: Vec<f32> = self.pieces.iter().copied().collect();
        sorted.sort_by(f32::total_cmp);
        let noise = *sorted.get(sorted.len() / 10)?;
        // The last two seconds of speech decide, so that it notices within some tenths when the level is back.
        let mut speech: Vec<f32> =
            self.pieces.iter().rev().copied().filter(|level| *level > noise * STANDS_OUT).take(20).collect();
        speech.sort_by(f32::total_cmp);
        if speech.len() < 3 {
            // Nobody spoke for a while, so what was decided stands.
            return self.volume;
        }
        let loud = speech[speech.len() * 9 / 10];
        (loud < QUIET).then(|| (WANTED / loud).min(NOISE / noise).max(1.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::echo::tests::{decibels, energy, speech};

    /// Speech with a little noise at 50 dB below it, softer by this many decibels.
    fn room(softer: f32, seconds: usize) -> Vec<f32> {
        let volume = 10f32.powf(-softer / 20.);
        let noise = speech(9, seconds).into_iter().rev();
        speech(1, seconds).iter().zip(noise).map(|(voice, noise)| (voice + noise * 0.003 + 1e-5) * volume).collect()
    }

    fn raise(loudness: &mut Loudness, samples: &[f32]) -> Vec<f32> {
        let chunk = |samples: &[f32]| Chunk { at: 0, samples: samples.into() };
        samples.chunks(170).flat_map(|samples| loudness.raise(&chunk(samples)).samples).collect()
    }

    #[test]
    fn a_quiet_microphone_is_noticed_and_raised() {
        let normal = energy(&room(0., 4));
        for softer in [26., 40., 53.] {
            let mut loudness = Loudness::default();
            let out = raise(&mut loudness, &room(softer, 4));
            assert!(loudness.is_quiet());
            // Within a second it is as loud as ordinary speech.
            let off = decibels(energy(&out[16_000..]) / normal);
            println!("{softer} dB too quiet ends {off:.1} dB from normal");
            assert!(off.abs() < 9., "{off}");
        }
    }

    #[test]
    fn a_normal_microphone_and_an_empty_room_stay_as_they_are() {
        for softer in [0., 10.] {
            let mut loudness = Loudness::default();
            let room = room(softer, 4);
            assert!(raise(&mut loudness, &room) == room && !loudness.is_quiet());
        }
        let mut loudness = Loudness::default();
        let steady: Vec<f32> = (0..64_000).map(|n| if n % 7 < 3 { 1e-4 } else { -1e-4 }).collect();
        assert!(raise(&mut loudness, &steady) == steady && !loudness.is_quiet());
    }

    #[test]
    fn it_ends_when_the_level_is_back_and_never_overshoots() {
        let mut loudness = Loudness::default();
        raise(&mut loudness, &room(45., 4));
        let out = raise(&mut loudness, &room(0., 3));
        assert!(!loudness.is_quiet());
        assert!(out.iter().all(|sample| sample.abs() <= 0.95));
        assert!(out[32_000..] == room(0., 3)[32_000..]);
    }
}
