//! A full disk at every write in turn. After it there is room again, and nothing that anybody said may be missing.

mod common;

use std::{
    collections::BTreeSet,
    env,
    process::{Command, Stdio},
    sync::Arc,
};

use common::{ALL, Disk, Models, Phone, Room, allow_files_of, sound};
use steno_phone::{Destination, Entry, Recording, Result, Steno, StenoError};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Memo,
    Call,
    /// iOS ends the app halfway.
    CutOffCall,
}

/// Tries again until there is room, as the app does.
fn until_it_works<T>(disk: &mut Disk, name: &'static str, mut work: impl FnMut() -> Result<T>) -> T {
    for _ in 0..2 {
        if let Ok(done) = disk.write(name, &mut work) {
            return done;
        }
    }
    disk.write(name, work).unwrap()
}

/// Goes on from what is stored after every error, as the app does.
fn hear(models: &mut Models, recording: &Recording, is_new: bool) -> bool {
    let mut has_to_start = is_new;
    loop {
        if has_to_start {
            models.lines = Vec::new();
            let heard = until_it_works(&mut models.disk, "start hearing", || recording.start_hearing());
            models.take(heard);
        }
        match models.try_to_hear(recording, 1000) {
            Ok(is_done) => return is_done,
            Err(_) => has_to_start = true,
        }
    }
}

/// Who said what, raw and clean.
type Said = Vec<(u32, String, String)>;

/// Records something with one full disk along the way, and gives everything that is left of it at the end, on the screen and
/// in the store. Gives nothing when that moment writes nothing.
fn record(kind: Kind, full_at: Option<usize>) -> Option<(Said, Disk)> {
    let room = Room {
        words: vec![
            (" one", 0.5, 0.9),
            (" two", 1.2, 1.6),
            (" three.", 3.2, 3.6),
            // After a phone call of 20 seconds.
            (" four", 25.1, 25.4),
            (" five", 26.2, 26.5),
            // In the last piece, which is shorter than a second.
            (" six.", 28.1, 28.3),
        ],
        // As long as their words, because a Speaker is only recognised after an error when those two cover each other.
        talking: vec![(0, 0.35, 1.5), (1, 3.05, 3.5), (0, 25.0, 26.4), (1, 27.95, 28.2)],
    };
    let phone = Phone::new();
    let mut models = Models::new(&room);
    models.disk.full_at = full_at;
    let open = |disk: &mut Disk| until_it_works(disk, "open", || phone.try_open());
    let mut steno = open(&mut models.disk);
    let mut recording: Arc<Recording> = until_it_works(&mut models.disk, "start", || match kind {
        Kind::Memo => {
            let memo = steno.clone().start_memo("a1".into(), Destination::NewNote)?;
            Ok(memo.expect("half a start is not a Memo that is there already"))
        }
        Kind::Call | Kind::CutOffCall => steno.clone().start_call(),
    });

    let mut is_new = true;
    for (from, to) in [(0.0, 2.0), (2.0, 5.4), (25.0, 26.0), (26.0, 28.6)] {
        if from == 25.0 {
            // An error says that it is written later.
            let _ = models.disk.write("pause", || recording.pause(19.6));
        }
        let _ = models.disk.write("append", || recording.append(sound(from, to)));
        hear(&mut models, &recording, is_new);
        is_new = false;
        clean(&mut models, &recording);
        if models.disk.is_harmless {
            return None;
        }
    }
    if kind == Kind::CutOffCall {
        // This crash costs less than a second of sound, so the last write has to work before it.
        recording.pause(0.0).unwrap();
        drop((recording, steno));
        steno = open(&mut models.disk);
        recording = steno.clone().unfinished().pop().unwrap();
        is_new = true;
    } else {
        until_it_works(&mut models.disk, "stop", || recording.stop());
    }
    assert!(hear(&mut models, &recording, is_new));
    clean(&mut models, &recording);
    assert!(recording.is_finished());
    if models.disk.is_harmless {
        return None;
    }

    let shown = models.lines.clone();
    let stored = |steno: &Steno| match steno.history().unwrap().pop().unwrap() {
        Entry::Call { call } => steno.call_lines(call.id).unwrap(),
        Entry::Memo { memo } => {
            assert!(memo.is_finished);
            vec![steno_phone::Line { raw: memo.raw, cleaned: memo.cleaned, ..shown[0].clone() }]
        }
    };
    assert_eq!(stored(&steno), shown);
    drop((recording, steno));
    let steno = phone.open();
    assert_eq!(stored(&steno), shown);
    assert_eq!(steno.clone().unfinished().len(), 0);
    assert_eq!(steno.history().unwrap().len(), 1, "half a start stays behind");

    // A restart can cut a turn in two, so what one Speaker says in a row counts as one.
    let mut said: Said = Vec::new();
    for line in shown {
        match said.last_mut() {
            Some((speaker, raw, cleaned)) if *speaker == line.speaker => {
                *raw += &format!(" {}", line.raw);
                *cleaned += &format!(" {}", line.cleaned);
            }
            _ => said.push((line.speaker, line.raw, line.cleaned)),
        }
    }
    Some((said, models.disk))
}

fn clean(models: &mut Models, recording: &Recording) {
    while let Some(piece) = recording.next_piece() {
        let mut answer = Some(piece.to_uppercase());
        let heard = until_it_works(&mut models.disk, "clean", || recording.clean(answer.take()));
        models.take(heard);
    }
}

fn try_every_write(kind: Kind, expected: &[(u32, &str)], writes: &[&str]) {
    let expected: Said = expected.iter().map(|(who, raw)| (*who, (*raw).to_owned(), raw.to_uppercase())).collect();
    let (said, disk) = record(kind, None).unwrap();
    assert_eq!(said, expected, "with room");
    let mut failed = BTreeSet::new();
    for full_at in 1..=disk.writes {
        let Some((said, disk)) = record(kind, Some(full_at)) else { continue };
        assert_eq!(said, expected, "full at {full_at}: {:?}", disk.failed);
        failed.extend(disk.failed);
    }
    // Every kind of write really failed, or this would prove nothing.
    assert_eq!(failed.into_iter().collect::<Vec<_>>(), writes);
}

const CALL: [(u32, &str); 4] = [(0, "one two"), (1, "three."), (0, "four five"), (1, "six.")];

#[test]
fn a_full_disk_loses_nothing_whichever_write_it_hits() {
    // The disk is full for a whole process, so each kind of recording gets its own.
    let kinds = [
        "in_a_memo",
        "in_a_call",
        "in_a_call_that_ios_cuts_off",
        "between_the_steps_of_a_start",
        "then_the_memo_is_deleted",
    ]
    .map(|test| {
        let mut command = Command::new(env::current_exe().unwrap());
        command.args([test, "--exact", "--ignored", "--nocapture"]).stdout(Stdio::piped()).stderr(Stdio::piped());
        command.spawn().unwrap()
    });
    for kind in kinds {
        let output = kind.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success() && text.contains("1 passed"), "{text}");
    }
}

#[test]
#[ignore = "the first test starts it"]
fn in_a_memo() {
    let writes = ["append", "clean", "next step", "open", "pause", "start", "stop"];
    try_every_write(Kind::Memo, &[(0, "one two three. four five six.")], &writes);
}

#[test]
#[ignore = "the first test starts it"]
fn in_a_call() {
    let writes =
        ["append", "clean", "next step", "open", "pause", "speakers", "start", "start hearing", "stop", "words"];
    try_every_write(Kind::Call, &CALL, &writes);
}

#[test]
#[ignore = "the first test starts it"]
fn in_a_call_that_ios_cuts_off() {
    let writes = ["append", "clean", "next step", "open", "pause", "speakers", "start", "start hearing", "words"];
    try_every_write(Kind::CutOffCall, &CALL, &writes);
}

/// The others let a whole start fail. Here the database can grow a bit more each time, so a start breaks off after each of
/// its steps.
#[test]
#[ignore = "the first test starts it"]
fn between_the_steps_of_a_start() {
    const PAGE: u64 = 4096;
    let start_memo = |steno: &Arc<Steno>| steno.clone().start_memo("a1".into(), Destination::NewNote);
    for (is_call, is_closed) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut broke_off_later = false;
        for pages in 0.. {
            let phone = Phone::new();
            let mut steno = phone.open();
            // What is written first is the database's log.
            let log = phone.folder.path().join("store/steno.db-wal").metadata().map_or(0, |log| log.len());
            allow_files_of(log + pages * PAGE);
            let failed = if is_call { steno.clone().start_call().err() } else { start_memo(&steno).err() };
            // This is left when there was no room to take it back either.
            broke_off_later |= failed.is_some() && !steno.history().unwrap().is_empty();
            allow_files_of(ALL);
            if failed.is_none() {
                break;
            }

            // The next ones start, in the same app and also after it was closed.
            if is_closed {
                drop(steno);
                steno = phone.open();
                assert_eq!(steno.clone().unfinished().len(), 0);
            }
            let memo = start_memo(&steno).unwrap().expect("a failed start is not a Memo that is there already");
            memo.append(sound(0.0, 1.0)).unwrap();
            memo.stop().unwrap();
            let call = steno.clone().start_call().unwrap();
            call.append(sound(0.0, 1.0)).unwrap();
            call.stop().unwrap();
            assert_eq!(steno.history().unwrap().len(), 2, "call {is_call}, closed {is_closed}, {pages} pages");
        }
        assert!(broke_off_later, "no start of a call ({is_call}) broke off halfway");
    }
}

/// The last sound can't be written, and the owner deletes the Memo before there is another try. The models may not wait for
/// that sound then, because everything behind it would wait too.
#[test]
#[ignore = "the first test starts it"]
fn then_the_memo_is_deleted() {
    let steno_of = Phone::new();
    let steno = steno_of.open();
    let memo = steno.clone().start_memo("a1".into(), Destination::NewNote).unwrap().unwrap();
    memo.append(sound(0.0, 1.5)).unwrap();
    memo.start_hearing().unwrap();
    let mut models = Models::new(&Room::default());
    assert!(!models.hear(&memo, 100));
    allow_files_of(0);
    assert!(memo.stop().is_err());
    allow_files_of(ALL);
    steno.delete_memo("a1".into()).unwrap();
    assert!(matches!(memo.stop(), Err(StenoError::NotFound)));
    let heard = models.try_to_hear(&memo, 100);
    assert!(matches!(heard, Err(StenoError::NotFound)), "the models still wait: {heard:?}");
}
