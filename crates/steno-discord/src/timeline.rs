//! Puts everybody's sound on the one timeline of the Call.
//!
//! Three clocks run at slightly different speeds: the one in each person's computer, which counts their sound, Textile's,
//! which says when a packet came in, and this computer's, which the Call counts by. Between two of them, all that is known
//! is how late things arrive. The network only ever adds to that, so the least late packet says best how the clocks differ.

use std::collections::{BTreeMap, HashMap};

use opus::{Channels, Decoder};
use steno_core::SAMPLE_RATE;

use crate::Id;

const MILLISECOND: i64 = SAMPLE_RATE as i64 / 1000;
/// Discord counts at 48 kHz.
const DISCORD_RATE: i64 = 48_000 / SAMPLE_RATE as i64;
/// Opus never puts more than 120 ms in one packet.
const LONGEST_PACKET: usize = 120 * MILLISECOND as usize;
/// Two clocks differ by less than one part in this many. Clocks in computers stay within a quarter of it.
const DRIFT: i64 = 5_000;
/// A packet that is this much later than the others means that the sender's count started anew.
const NEW_COUNT: i64 = 2_000 * MILLISECOND;
/// The same, for the first packet after a silence. Some counts stand still while nobody speaks.
const NEW_COUNT_AFTER_SILENCE: i64 = 200 * MILLISECOND;
/// How far sound may be from its place before it moves. Smaller moves would only make small cracks.
const NEAR: u64 = 10 * MILLISECOND as u64;
/// Sound that has to catch up loses one part in this many, so that no word is cut off.
const CATCH_UP: usize = 10;
/// How many packets wait for one that is missing: 60 ms, in which a swapped one arrives.
const HOLD: usize = 3;
/// What Discord sends a few times when somebody stops speaking.
const SILENCE: [u8; 3] = [0xf8, 0xff, 0xfe];

/// What somebody said: mono, at 16 kHz.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub who: Id,
    /// In samples since the Call began. It never starts before the end of what they said earlier. Where nothing is, they
    /// were silent or the sound got lost.
    pub start: u64,
    pub samples: Vec<f32>,
}

#[derive(Default)]
pub struct Timeline {
    /// How this computer's clock differs from Textile's.
    textile: Clock,
    /// Who is there, with their voice once they spoke.
    people: HashMap<Id, Option<Voice>>,
    /// Where everybody's sound ends so far, also of people who left.
    ends: HashMap<Id, u64>,
}

impl Timeline {
    pub fn join(&mut self, who: Id) {
        self.people.entry(who).or_default();
    }

    /// Forgets what still waited too, because they may have opted out. Says whether anybody is left.
    pub fn leave(&mut self, who: Id) -> bool {
        self.people.remove(&who);
        !self.people.is_empty()
    }

    /// Hears one packet that arrived `now`, in samples since the Call began.
    pub fn hear(&mut self, message: &[u8], now: u64) -> Vec<Sound> {
        let Some(packet) = Packet::read(message) else { return Vec::new() };
        // Nothing comes from people who aren't there, so also not from who just opted out.
        let Some(voice) = self.people.get_mut(&packet.who) else { return Vec::new() };
        self.textile.follow(packet.arrived, now as i64, i64::MAX);
        if voice.as_ref().is_none_or(|voice| voice.stream != packet.stream) {
            *voice = Voice::new(&packet);
        }
        if let Some(voice) = voice {
            voice.add(&packet);
        }
        self.release(packet.who, HOLD)
    }

    /// Gives what still waits for a missing packet, now that somebody stopped speaking.
    pub fn pause(&mut self, who: Id) -> Vec<Sound> {
        self.release(who, 0)
    }

    /// Forgets the connection, and everybody with it. Gives what still waited.
    pub fn lose(&mut self) -> Vec<Sound> {
        let people: Vec<_> = self.people.keys().copied().collect();
        let rest = people.into_iter().flat_map(|who| self.release(who, 0)).collect();
        self.people.clear();
        self.textile = Clock::default();
        rest
    }

    fn release(&mut self, who: Id, hold: usize) -> Vec<Sound> {
        let Some(Some(voice)) = self.people.get_mut(&who) else { return Vec::new() };
        let end = self.ends.entry(who).or_default();
        let mut sounds = Vec::new();
        while let Some((moment, mut samples)) = voice.next(hold) {
            let mut start = voice.place(self.textile.offset + voice.clock.offset) + moment;
            let overlap = *end as i64 - start;
            if overlap > 0 {
                samples.drain(..(overlap as usize).min(samples.len() / CATCH_UP));
                start = *end as i64;
            }
            let start = start as u64;
            *end = start + samples.len() as u64;
            sounds.push(Sound { who, start, samples });
        }
        sounds
    }
}

/// How another clock differs from ours.
#[derive(Default)]
struct Clock {
    /// The least late thing so far, and when that was.
    least: Option<(i64, i64)>,
    /// What to add to a moment on the other clock.
    offset: i64,
}

impl Clock {
    /// Something happened at `theirs` on the other clock and arrived at `ours`. When it is later than `latest` after what
    /// was expected, the other clock was set anew.
    fn follow(&mut self, theirs: i64, ours: i64, latest: i64) {
        let late = ours - theirs;
        // The clocks may have drifted apart since, so what counts as late grows along.
        let expected = self.least.map(|(least, at)| least + (ours - at).max(0) / DRIFT);
        self.offset = expected.filter(|expected| (0..=latest).contains(&(late - expected))).unwrap_or_else(|| {
            self.least = Some((late, ours));
            late
        });
    }
}

/// One person's stream of packets.
struct Voice {
    stream: u32,
    decoder: Decoder,
    /// How Textile's clock differs from theirs.
    clock: Clock,
    /// The last packet's number and moment, which start again from 0 every now and then in the packets themselves.
    number: i64,
    moment: i64,
    is_silent: bool,
    /// The number of the packet that is due.
    due: i64,
    /// Packets that wait, by number, with their moment in samples.
    held: BTreeMap<i64, (i64, Vec<u8>)>,
    offset: Option<i64>,
}

impl Voice {
    /// `None` only when libopus has no memory left.
    fn new(first: &Packet) -> Option<Self> {
        Some(Self {
            stream: first.stream,
            decoder: Decoder::new(SAMPLE_RATE, Channels::Mono).ok()?,
            clock: Clock::default(),
            number: first.number.into(),
            moment: first.moment.into(),
            is_silent: false,
            due: first.number.into(),
            held: BTreeMap::new(),
            offset: None,
        })
    }

    fn add(&mut self, packet: &Packet) {
        self.number += i64::from(packet.number.wrapping_sub(self.number as u16) as i16);
        self.moment += i64::from(packet.moment.wrapping_sub(self.moment as u32) as i32);
        let moment = self.moment.div_euclid(DISCORD_RATE);
        let latest = if self.is_silent { NEW_COUNT_AFTER_SILENCE } else { NEW_COUNT };
        self.clock.follow(moment, packet.arrived, latest);
        self.is_silent = packet.opus == SILENCE;
        if self.number >= self.due {
            self.held.insert(self.number, (moment, packet.opus.into()));
        }
    }

    /// The next packet's moment and sound. While one is missing, up to `hold` others wait for it.
    fn next(&mut self, hold: usize) -> Option<(i64, Vec<f32>)> {
        loop {
            let (&number, _) = self.held.first_key_value()?;
            if number != self.due && self.held.len() <= hold {
                return None;
            }
            let (_, (moment, opus)) = self.held.pop_first()?;
            self.due = number + 1;
            let mut samples = vec![0.0; LONGEST_PACKET];
            // A damaged packet leaves the same gap as a lost one.
            if let Ok(length) = self.decoder.decode_float(&opus, &mut samples, false) {
                samples.truncate(length);
                return Some((moment, samples));
            }
        }
    }

    /// What to add to a moment of theirs, which only changes when it is off by enough.
    fn place(&mut self, exact: i64) -> i64 {
        let offset = self.offset.filter(|offset| offset.abs_diff(exact) <= NEAR).unwrap_or(exact);
        self.offset = Some(offset);
        offset
    }
}

/// A packet as Textile passes it on: 8 bytes with whose it is, the 12 bytes that Discord puts before every packet, 4 bytes
/// with the milliseconds between opening this socket and the packet's arrival at Textile, and Opus.
struct Packet<'a> {
    who: Id,
    number: u16,
    /// Counts their sound at 48 kHz, from a random number.
    moment: u32,
    stream: u32,
    /// On Textile's clock, in samples.
    arrived: i64,
    opus: &'a [u8],
}

impl<'a> Packet<'a> {
    fn read(message: &'a [u8]) -> Option<Self> {
        let (who, rest) = message.split_first_chunk()?;
        let (_, rest) = rest.split_first_chunk::<2>()?;
        let (number, rest) = rest.split_first_chunk()?;
        let (moment, rest) = rest.split_first_chunk()?;
        let (stream, rest) = rest.split_first_chunk()?;
        let (arrived, opus) = rest.split_first_chunk()?;
        Some(Self {
            who: Id(u64::from_be_bytes(*who)),
            number: u16::from_be_bytes(*number),
            moment: u32::from_be_bytes(*moment),
            stream: u32::from_be_bytes(*stream),
            arrived: i64::from(u32::from_be_bytes(*arrived)) * MILLISECOND,
            opus,
        })
    }
}
