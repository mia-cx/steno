//! A long Call has to cost the same per second at its end as at its start. Time differs from run to run, so this counts
//! memory: a growing list or a copy of the transcript shows up there too.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use steno_core::{
    transcript::SpeakerId,
    turns::{Turns, Voice, WordPiece},
};

static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
static FREED: AtomicUsize = AtomicUsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.fetch_add(layout.size(), Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        FREED.fetch_add(layout.size(), Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const HOUR: usize = 3600;

/// Two people take turns of ten seconds and say a word every half second, or nobody says anything.
fn hear(turns: &mut Turns, seconds: std::ops::Range<usize>, is_silent: bool) {
    for second in seconds {
        let speaker = SpeakerId((second / 10 % 2) as u32);
        for tenth in 0..10 {
            let now = second as f64 + tenth as f64 / 10.0;
            let is_word = !is_silent && tenth % 5 == 2;
            let word = is_word.then(|| WordPiece { text: "▁word".into(), start: now, end: now + 0.3 });
            turns.hear_words(word.as_slice(), now + 0.1);
            let voice = (!is_silent).then_some(Voice { speaker, start: now, end: now + 0.1, level: 0.9 });
            turns.hear_voices(voice.as_slice(), now + 0.1);
        }
    }
}

#[test]
fn a_long_call_costs_the_same_at_its_end_as_at_its_start() {
    let in_use = || ALLOCATED.load(Relaxed) - FREED.load(Relaxed);
    let mut turns = Turns::new();

    hear(&mut turns, 0..HOUR, false);
    let (first_hour, in_use_then) = (ALLOCATED.load(Relaxed), in_use());
    hear(&mut turns, HOUR..5 * HOUR, false);
    let before = ALLOCATED.load(Relaxed);
    hear(&mut turns, 5 * HOUR..6 * HOUR, false);
    let last_hour = ALLOCATED.load(Relaxed) - before;
    assert!(last_hour < 2 * first_hour, "{first_hour} bytes in the first hour, {last_hour} in the last");

    // An hour of voices is 11 MB, and the text of six hours is less than 1 MB.
    hear(&mut turns, 6 * HOUR..7 * HOUR, true);
    let growth = in_use() - in_use_then;
    assert!(growth < 1_000_000, "{growth} bytes more in use");

    hear(&mut turns, 7 * HOUR..7 * HOUR + 10, false);
    let transcript = turns.finish();
    assert_eq!(transcript.turns.len(), 6 * HOUR / 10 + 1);
    assert!(transcript.turns.iter().all(|turn| turn.speaker == SpeakerId(turn.id % 2)));
}
