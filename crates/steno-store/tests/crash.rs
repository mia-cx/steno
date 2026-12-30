//! Kills a process that records a Call, many times.

mod common;

use std::{
    env,
    io::{BufRead, BufReader},
    iter,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

use common::{Keys, SECOND, day, names};
use steno_core::transcript::{Checkpoint, SourceId, SpeakerId, Turn, TurnChange, TurnId, Update};
use steno_store::{Audio, Call, Error, Store};

const FOLDER: &str = "STENO_TEST_FOLDER";
/// In seconds of sound. Every second has one word.
const WORDS_IN_TURN: u64 = 5;

fn open(folder: &Path) -> Store {
    Store::open(&folder.join("store"), &Keys(folder.join("keys"))).unwrap()
}

/// Every second sounds different, so that a lost or doubled one shows.
fn sound(second: u64) -> Vec<f32> {
    vec![(second % 100 + 1) as f32 / 200.0; SECOND]
}

fn moment(second: u64) -> u64 {
    second * SECOND as u64
}

/// Not a test by itself: the process that gets killed. It goes on with the Call of the one before it, as the app does.
#[test]
#[ignore = "the test below starts it"]
fn records_until_it_is_killed() {
    println!("opening");
    let mut store = open(Path::new(&env::var(FOLDER).unwrap()));
    let call = match store.resume_calls().unwrap().pop() {
        Some(call) => call.id,
        None => store.start_call("Plan", day(0)).unwrap(),
    };
    let sources = store.call(call).unwrap().sources;
    let source = sources
        .first()
        .map(|source| source.id)
        .unwrap_or_else(|| store.add_source(call, common::steady("Mic")).unwrap());
    let mut recorder = store.record(Audio::Call(call, source)).unwrap();
    let mut heard = store.call(call).unwrap().sources[0].resume_from.moment / SECOND as u64;
    let mut turns = store.transcript(call, source).unwrap().turns.len() as u32;
    let mut words = 0;
    loop {
        if heard == recorder.saved_until() / SECOND as u64 {
            recorder.append(&sound(heard)).unwrap();
        }
        let (text, start, end) = (format!(" w{heard}"), moment(heard), moment(heard + 1));
        let id = TurnId { source, number: turns };
        let mut changes = Vec::new();
        if words == 0 {
            let speaker = SpeakerId { source, number: 0 };
            changes.push(TurnChange::Started(Turn { id, speaker, start, end, text: text.trim().into() }));
        } else {
            changes.push(TurnChange::Grew { id, end, text });
        }
        words += 1;
        if words == WORDS_IN_TURN {
            changes.push(TurnChange::Finished(id));
            (words, turns) = (0, turns + 1);
        }
        let resume_from = Checkpoint { moment: end, words: 0 };
        store.save_heard(call, source, &Update { changes, pending: String::new(), resume_from }).unwrap();
        heard += 1;
        println!("saved {heard}");
    }
}

fn start(process: &str, folder: &Path) -> Child {
    Command::new(env::current_exe().unwrap())
        .args([process, "--exact", "--ignored", "--nocapture"])
        .env(FOLDER, folder)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Runs one of the processes in this file, and kills it a while after it said `first`. Gives how many seconds it said it had saved.
fn run_and_kill(process: &str, folder: &Path, first: &str, after: Duration) -> u64 {
    let mut child = start(process, folder);
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
    let Some(line) = lines.by_ref().find(|line| line.contains(first)) else {
        panic!("it stopped by itself: {}", std::io::read_to_string(child.stderr.take().unwrap()).unwrap());
    };
    thread::sleep(after);
    assert!(child.try_wait().unwrap().is_none(), "it stopped by itself");
    child.kill().unwrap();
    child.wait().unwrap();
    let count = |line: String| line.strip_prefix("saved ").and_then(|count| count.parse().ok());
    iter::once(line).chain(lines).filter_map(count).last().unwrap_or(0)
}

/// Checks all words, and the sound from the second `from`. Gives how many seconds have words.
fn check(store: &Store, call: &Call, saved: u64, from: u64) -> u64 {
    let source: SourceId = call.sources[0].id;
    let heard = call.sources[0].resume_from.moment / SECOND as u64;
    assert!((saved..=saved + 1).contains(&heard), "it said {saved} and there are {heard}");

    let words: Vec<String> = (0..heard).map(|second| format!("w{second}")).collect();
    let transcript = store.transcript(call.id, source).unwrap();
    assert_eq!(transcript.growing, None);
    let text: Vec<&str> = transcript.turns.iter().flat_map(|turn| turn.text.split(' ')).collect();
    assert_eq!(text, words);

    let mut listener = store.listen(Audio::Call(call.id, source)).unwrap().unwrap();
    let end = listener.end() / SECOND as u64;
    assert!((heard..=heard + 1).contains(&end), "sound until {end}, words until {heard}");
    let pieces: Vec<_> = listener.pieces_from(moment(from)).map(Result::unwrap).collect();
    assert_eq!(pieces.len() as u64, end - from);
    for (second, piece) in (from..).zip(pieces) {
        assert_eq!(piece.start, moment(second));
        assert!(piece.samples.iter().zip(sound(second)).all(|(a, b)| (a - b).abs() < 0.0001), "second {second}");
    }
    heard
}

#[test]
fn a_killed_call_goes_on_with_everything_that_was_saved() {
    let folder = tempfile::tempdir().unwrap();
    let mut before = 0;
    for round in 0..40 {
        let saved =
            run_and_kill("records_until_it_is_killed", folder.path(), "saved", Duration::from_micros(round * 1_700));
        let store = open(folder.path());
        let call = store.resume_calls().unwrap().pop().expect("nobody stopped the Call");
        let heard = check(&store, &call, saved, before);
        assert!(heard > before);
        before = heard;
    }
    let store = open(folder.path());
    let call = store.resume_calls().unwrap().remove(0);
    check(&store, &call, before, 0);
}

#[test]
fn a_second_process_can_read_but_not_record() {
    let folder = tempfile::tempdir().unwrap();
    let mut child = start("records_until_it_is_killed", folder.path());
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
    assert!(lines.any(|line| line == "saved 3"));
    let store = open(folder.path());
    let call = store.calls().unwrap().remove(0);
    let audio = Audio::Call(call.id, call.sources[0].id);
    assert!(store.listen(audio).unwrap().unwrap().end() >= moment(3));
    assert!(matches!(store.record(audio), Err(Error::InUse)));
    assert!(matches!(store.resume_calls(), Err(Error::InUse)));
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(store.resume_calls().unwrap().len(), 1);
    store.record(audio).unwrap();
}

/// Not a test by itself either: it exports the store until it is killed.
#[test]
#[ignore = "the test below starts it"]
fn exports_until_it_is_killed() {
    let folder = env::var(FOLDER).unwrap();
    let store = open(Path::new(&folder));
    println!("exporting");
    loop {
        store.export(&Path::new(&folder).join("exports/copy"), "a password").unwrap();
    }
}

#[test]
fn a_killed_export_leaves_nothing_behind_after_the_next_start() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("exports")).unwrap();
    open(folder.path()).set_setting("a", &"text".repeat(100_000)).unwrap();
    let mut before = names(folder.path());
    before.push(folder.path().join("exports/copy"));
    let mut left = 0;
    for round in 0..15 {
        run_and_kill("exports_until_it_is_killed", folder.path(), "exporting", Duration::from_millis(round * 20));
        let is_extra = |path: &std::path::PathBuf| !before.contains(path);
        left += usize::from(
            names(folder.path()).iter().any(|path| is_extra(path) && path.metadata().unwrap().len() > 100_000),
        );
        drop(open(folder.path()));
        let extra: Vec<_> = names(folder.path()).into_iter().filter(is_extra).collect();
        assert!(extra.is_empty(), "round {round}: {extra:?}");
    }
    assert!(left > 0, "no kill came at the right moment");
}

#[test]
fn a_kill_while_the_store_is_made_leaves_one_that_opens() {
    // Making one takes a few milliseconds.
    for round in 0..60 {
        let folder = tempfile::tempdir().unwrap();
        run_and_kill("records_until_it_is_killed", folder.path(), "opening", Duration::from_micros(round * 100));
        let store = open(folder.path());
        store.resume_calls().unwrap();
        store.set_setting("works", &true).unwrap();
        assert_eq!(open(folder.path()).setting("works").unwrap(), Some(true));
    }
}

/// Every program that starts has a copy of the open files of the one that starts it, for some milliseconds.
#[test]
fn a_lock_that_is_almost_free_is_worth_waiting_for() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(folder.path());
    let mut lock = std::fs::File::options();
    let lock = lock.write(true).create(true).truncate(false).open(folder.path().join("store/recording.lock")).unwrap();
    lock.lock().unwrap();
    let holds = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        drop(lock);
    });
    store.resume_calls().unwrap();
    holds.join().unwrap();
}
