//! A long Call has to cost the same per second at its end as at its start. Time differs from run to run, so this counts
//! memory: a growing list or a copy of the transcript shows up there too.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use steno_core::{
    SAMPLE_RATE,
    transcript::{Activity, SourceId, Token, Transcript},
    turns::Turns,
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
fn hear(turns: &mut Turns, transcript: &mut Transcript, seconds: std::ops::Range<usize>, is_silent: bool) {
    const TENTH: u64 = SAMPLE_RATE as u64 / 10;
    for tenth in seconds.start as u64 * 10..seconds.end as u64 * 10 {
        let (start, end) = (tenth * TENTH, (tenth + 1) * TENTH);
        let is_word = !is_silent && tenth % 5 == 2;
        let word = is_word.then(|| Token { text: "▁word".into(), start, end: start + 3 * TENTH });
        transcript.apply(turns.hear_words(word.as_slice(), end));
        let voice = (tenth / 100 % 2) as u32;
        let activity = (!is_silent).then_some(Activity { voice, start, end, level: 0.9 });
        transcript.apply(turns.hear_voices(activity.as_slice(), end));
    }
}

#[test]
fn a_long_call_costs_the_same_at_its_end_as_at_its_start() {
    let in_use = || ALLOCATED.load(Relaxed) - FREED.load(Relaxed);
    let source = SourceId(0);
    // One person makes one turn that goes on for hours.
    for (mut turns, turn_count) in [(Turns::new(source), 6 * HOUR / 10), (Turns::one_person(source), 1)] {
        let mut transcript = Transcript::default();
        let start = ALLOCATED.load(Relaxed);
        hear(&mut turns, &mut transcript, 0..HOUR, false);
        let (first_hour, in_use_then) = (ALLOCATED.load(Relaxed) - start, in_use());
        hear(&mut turns, &mut transcript, HOUR..5 * HOUR, false);
        let before = ALLOCATED.load(Relaxed);
        hear(&mut turns, &mut transcript, 5 * HOUR..6 * HOUR, false);
        let last_hour = ALLOCATED.load(Relaxed) - before;
        assert!(last_hour < 2 * first_hour, "{first_hour} bytes in the first hour, {last_hour} in the last");

        // An hour of voices is 23 MB, and the text of six hours is less than 1 MB.
        hear(&mut turns, &mut transcript, 6 * HOUR..7 * HOUR, true);
        let growth = in_use() - in_use_then;
        assert!(growth < 1_000_000, "{growth} bytes more in use");

        transcript.apply(turns.finish());
        assert_eq!(transcript.turns.len(), turn_count);
        let words: usize = transcript.turns.iter().map(|turn| turn.text.split(' ').count()).sum();
        assert_eq!(words, 6 * HOUR * 2);
    }
}
