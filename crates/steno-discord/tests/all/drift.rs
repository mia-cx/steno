//! Two hours of a call, in which every clock runs at its own speed and the network is never quite regular.

use std::collections::BTreeMap;

use steno_discord::Id;
use tokio::time::{Instant, advance};

use crate::{
    lost::CLOSE,
    textile::{ANNA, BEN, CAS, MadeUp},
    voices::{Heard, PACKET, SILENCE, Speaker, tone},
};

const PACKETS: u64 = 2 * 60 * 60 * 50;
/// Everybody says something at the same moments: every 10 seconds, for a second.
const EVERY: u64 = 500;
const LONG: u64 = 50;
/// Textile's own clock is slow.
const TEXTILE: f64 = 1.0 - 50e-6;

/// Somebody with a clock of their own, and a way to Textile that takes this long.
struct Person {
    speaker: Speaker,
    speed: f64,
    delay: u64,
    /// Whose microphone is always on, so that no silence gives a chance to start anew.
    is_open: bool,
}

#[tokio::test(start_paused = true)]
async fn everybody_stays_together_for_two_hours() {
    let textile = MadeUp::start().await;
    let people = [(ANNA, 100e-6, 20, false), (BEN, -100e-6, 35, false), (CAS, 80e-6, 25, true)];
    people.iter().for_each(|(who, ..)| textile.arrive(*who));
    let began = Instant::now();
    let mut recording = textile.record(began).await;
    let mut people = people.map(|(who, drift, delay, is_open)| Person {
        speaker: Speaker::new(who),
        speed: 1.0 + drift,
        delay,
        is_open,
    });
    let (word, quiet) = (tone(300.0, LONG as usize), tone(0.0, 1).remove(0));

    let listening = tokio::spawn(async move {
        let mut heard = Heard::default();
        heard.rest(&mut recording).await;
        heard
    });
    // Packets on their way, by when they arrive. They overtake each other now and then.
    let mut under_way: BTreeMap<(u64, Id, u16), (u32, Vec<u8>)> = BTreeMap::new();
    let mut random = 1u64;
    let start = Instant::now();
    for packet in 0..PACKETS {
        let now = packet * 20;
        for Person { speaker, speed, delay, is_open } in &mut people {
            let place = packet % EVERY;
            let opus = match place {
                0..LONG => &word[place as usize],
                _ if *is_open => &quiet,
                LONG..55 => SILENCE.as_slice(),
                _ => continue,
            };
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let jitter = match random >> 56 {
                // Now and then one is too late to use. The first ones of a word say where it is, so those do come.
                0 if place > 5 => 150,
                some => some % 30,
            };
            // Their computer counts what it hears by its own clock.
            let moment = ((now * 48) as f64 * *speed) as u64 as u32;
            let (number, _) = speaker.count();
            under_way.insert((now + *delay + jitter, speaker.who, number), (moment, opus.to_vec()));
        }
        if packet > 0 {
            advance(PACKET).await;
        }
        // Steno may run a little behind, as it does in a real network.
        if packet % 10 == 0 {
            textile.reach().await;
        }
        while let Some(first) = under_way.first_entry().filter(|first| first.key().0 <= now) {
            let ((_, who, number), (moment, opus)) = first.remove_entry();
            textile.pass_on_at(TEXTILE, who, number, moment, who.0 as u32, &opus);
        }
    }
    textile.reach().await;
    textile.close_sound(1000);
    let heard = listening.await.unwrap();

    let offset = start.duration_since(began).as_millis() as u64 * 16;
    let words = [ANNA, BEN, CAS].map(|who| words(&heard, who));
    for (number, at) in (0..PACKETS).step_by(EVERY as usize).enumerate() {
        let late = [0, 1, 2].map(|who: usize| words[who][number] as i64 - (offset + at * SAMPLES) as i64);
        let (least, most) = (late.iter().min().unwrap(), late.iter().max().unwrap());
        assert!(most - least <= CLOSE as i64, "word {number} is off by {late:?}");
    }
    assert!(words.iter().all(|words| words.len() as u64 == PACKETS / EVERY));
}

const SAMPLES: u64 = crate::voices::SAMPLES;

/// Where each word begins: the first loud sample after half a second without any.
fn words(heard: &Heard, who: Id) -> Vec<u64> {
    let mut words = Vec::new();
    let mut last = None;
    for (start, samples) in &heard.sounds[&who] {
        for (at, _) in samples.iter().enumerate().filter(|(_, sample)| sample.abs() > 0.1) {
            let at = start + at as u64;
            if last.is_none_or(|last| at - last > 8000) {
                words.push(at);
            }
            last = Some(at);
        }
    }
    words
}
