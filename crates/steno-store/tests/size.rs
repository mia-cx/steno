//! What two hours cost. Only true for a release build: scripts/cargo test --release -p steno-store --test size

mod common;

use std::time::Duration;

use common::{Keys, SECOND, day, files, tone};
use cpu_time::ThreadTime;
use steno_core::transcript::SourceId;
use steno_store::{Audio, Store};

#[test]
#[cfg_attr(debug_assertions, ignore = "needs a release build")]
fn two_hours_of_two_sources_stay_small_and_cheap() {
    const SECONDS: usize = 2 * 60 * 60;
    // A real disk, because on one in memory it would cost less.
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let store = Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    let call = store.start_call("Plan", day(0)).unwrap();
    let mut recorders = ["Mic", "Teams"].map(|name| {
        let source = store.add_source(call, common::steady(name)).unwrap();
        store.record(Audio::Call(call, source)).unwrap()
    });
    let second = tone(SECOND, 0.5);
    let start = ThreadTime::now();
    for _ in 0..SECONDS {
        for recorder in &mut recorders {
            recorder.append(&second).unwrap();
        }
    }
    let each = start.elapsed() / (SECONDS * recorders.len()) as u32;
    let size: usize = files(folder.path()).values().map(Vec::len).sum();
    println!("{each:?} for each second, {size} bytes together");
    let mut listener = store.listen(Audio::Call(call, SourceId(0))).unwrap().unwrap();
    let mut jump_to = |second: usize| {
        const TIMES: u32 = 20;
        let start = ThreadTime::now();
        for _ in 0..TIMES {
            assert!(listener.pieces_from((second * SECOND) as u64).next().unwrap().is_ok());
        }
        start.elapsed() / TIMES
    };
    let (end, middle) = (jump_to(SECONDS - 1), jump_to(SECONDS / 2));
    println!("{middle:?} to jump to the middle, {end:?} to jump to the end");
    assert!(middle < end * 4);
    assert!(each < Duration::from_millis(1));
    assert!(size < 500_000_000);
}
