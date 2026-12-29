//! Made-up people who speak, and what Steno should hear of them.

use std::collections::HashMap;

use opus::{Application, Channels, Decoder, Encoder};
use steno_discord::{Event, Id, Recording};
use tokio::time::Duration;

use crate::textile::MadeUp;

/// How long one packet is.
pub const PACKET: Duration = Duration::from_millis(20);
/// The same at 16 kHz, and at Discord's 48 kHz.
pub const SAMPLES: u64 = 320;
const COUNT: u32 = 960;
/// What Discord sends when somebody stops speaking.
pub const SILENCE: [u8; 3] = [0xf8, 0xff, 0xfe];

/// Packets of 20 ms with a tone, in 48 kHz stereo as Discord has them.
pub fn tone(hertz: f32, packets: usize) -> Vec<Vec<u8>> {
    let mut encoder = Encoder::new(48_000, Channels::Stereo, Application::Voip).unwrap();
    let packet = |packet: usize| {
        let sample = |at: usize| (at as f32 * hertz * std::f32::consts::TAU / 48_000.0).sin() * 0.5;
        let sound: Vec<f32> = (0..960).flat_map(|at| [sample(packet * 960 + at); 2]).collect();
        encoder.encode_vec_float(&sound, 1500).unwrap()
    };
    (0..packets).map(packet).collect()
}

/// What these packets sound like, one after the other.
pub fn decoded(packets: &[Vec<u8>]) -> Vec<f32> {
    let mut decoder = Decoder::new(16_000, Channels::Mono).unwrap();
    let mut sound = Vec::new();
    for packet in packets {
        let mut samples = vec![0.0; 1920];
        let length = decoder.decode_float(packet, &mut samples, false).unwrap();
        sound.extend(&samples[..length]);
    }
    sound
}

/// Somebody at a computer that counts packets and sound from a number of its own.
pub struct Speaker {
    pub who: Id,
    pub number: u16,
    pub moment: u32,
    pub stream: u32,
}

impl Speaker {
    /// Both counts start again from 0 soon.
    pub fn new(who: Id) -> Self {
        Self { who, number: u16::MAX - 2, moment: u32::MAX - 2000, stream: who.0 as u32 }
    }

    /// Counts one packet, and gives its number and moment.
    pub fn count(&mut self) -> (u16, u32) {
        let packet = (self.number, self.moment);
        self.number = self.number.wrapping_add(1);
        self.moment = self.moment.wrapping_add(COUNT);
        packet
    }

    /// Says nothing for a while. The moments go on, and the numbers don't.
    pub fn wait(&mut self, time: Duration) {
        self.moment = self.moment.wrapping_add((time.as_millis() * 48) as u32);
    }

    /// Says something, one packet every 20 ms, and lets that time pass.
    pub async fn speak(&mut self, textile: &MadeUp, packets: &[Vec<u8>]) {
        for opus in packets {
            let (number, moment) = self.count();
            textile.pass_on(self.who, number, moment, self.stream, opus);
            textile.pass(PACKET).await;
        }
    }
}

/// Lets two people say something at the same time.
pub async fn speak_both(textile: &MadeUp, a: (&mut Speaker, &[Vec<u8>]), b: (&mut Speaker, &[Vec<u8>])) {
    for (one, other) in a.1.iter().zip(b.1) {
        for (speaker, opus) in [(&mut *a.0, one), (&mut *b.0, other)] {
            let (number, moment) = speaker.count();
            textile.pass_on(speaker.who, number, moment, speaker.stream, opus);
        }
        textile.pass(PACKET).await;
    }
}

/// Everything that Steno gave until some event.
#[derive(Default)]
pub struct Heard {
    pub sounds: HashMap<Id, Vec<(u64, Vec<f32>)>>,
    /// Everything but sound.
    pub events: Vec<Event>,
}

impl Heard {
    /// Listens until an event for which `is_last` holds.
    pub async fn until(&mut self, recording: &mut Recording, is_last: impl Fn(&Event) -> bool) {
        loop {
            let event = recording.next().await.expect("the recording goes on");
            let done = is_last(&event);
            match event {
                Event::Sound(sound) => {
                    let sounds = self.sounds.entry(sound.who).or_default();
                    let end = sounds.last().map_or(0, |(start, samples)| start + samples.len() as u64);
                    assert!(sound.start >= end, "sound never overlaps");
                    sounds.push((sound.start, sound.samples));
                }
                event => self.events.push(event),
            }
            if done {
                return;
            }
        }
    }

    /// Everything until the recording ends by itself or was stopped.
    pub async fn rest(&mut self, recording: &mut Recording) {
        self.until(recording, |event| matches!(event, Event::Ended { .. })).await;
        assert!(recording.next().await.is_none());
    }

    /// Everything that somebody said, without the gaps.
    pub fn sound(&self, who: Id) -> Vec<f32> {
        self.sounds.get(&who).into_iter().flatten().flat_map(|(_, samples)| samples).copied().collect()
    }

    pub fn starts(&self, who: Id) -> Vec<u64> {
        self.sounds.get(&who).into_iter().flatten().map(|(start, _)| *start).collect()
    }
}

/// Checks that every start is `step` after the one before.
pub fn is_even(starts: &[u64], step: u64) -> bool {
    starts.windows(2).all(|pair| pair[1] - pair[0] == step)
}
