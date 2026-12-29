//! Runs in a mount namespace of its own, where this test can have a tiny disk and take away the folders for temporary
//! files, without any rights and without touching the rest of the computer.
#![cfg(target_os = "linux")]

mod common;

use std::{env, fs, path::Path, process::Command};

use common::{Keys, SECOND, day, names, tone, turn};
use steno_core::transcript::{Checkpoint, Update};
use steno_store::{Audio, Error, Store};

const DISK: &str = "STENO_TEST_DISK";

fn run(test: &str, mounts: &str) {
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let output = Command::new("unshare")
        .args(["--user", "--map-root-user", "--mount", "sh", "-ec"])
        .arg(format!("{mounts}\nexec \"$0\" {test} --exact --ignored --nocapture"))
        .arg(env::current_exe().unwrap())
        .env(DISK, folder.path())
        .output()
        .expect("unshare comes with util-linux");
    let text = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && text.contains("1 passed"), "{text}");
}

#[test]
fn a_full_disk_gives_a_clear_error_and_damages_nothing() {
    run("on_a_tiny_disk", &format!("mount -t tmpfs -o size=6m none \"${DISK}\""));
}

#[test]
fn an_import_that_ran_out_of_room_can_be_tried_again() {
    run("imports_with_ever_more_room", &format!("mount -t tmpfs -o size=8m none \"${DISK}\""));
}

#[test]
fn sqlite_never_needs_a_temporary_file() {
    // Every place where SQLite looks for one becomes read-only, so making one would fail.
    let mounts = "for folder in /tmp /var/tmp; do mount -t tmpfs -o ro none $folder; done
        cd /tmp; unset TMPDIR SQLITE_TMPDIR
        if touch /tmp/x /var/tmp/x /usr/tmp/x 2>/dev/null; then exit 1; fi";
    run("without_temporary_files", mounts);
}

fn leave_room(disk: &Path, bytes: usize) {
    fs::write(disk.join("ballast"), []).unwrap();
    let output = Command::new("df").args(["--output=avail", "-B1"]).arg(disk).output().unwrap();
    let free = String::from_utf8(output.stdout).unwrap().lines().last().unwrap().trim().parse::<usize>().unwrap();
    fs::write(disk.join("ballast"), vec![1; free - bytes]).unwrap();
}

#[test]
#[ignore = "the first test starts it"]
fn on_a_tiny_disk() {
    let disk = env::var(DISK).unwrap();
    let disk = Path::new(&disk);
    // On a full disk there is no new store, and no key for one either.
    let space = |bytes| leave_room(disk, bytes);
    let keys = Keys(disk.join("keys"));
    fs::create_dir(&keys.0).unwrap();
    space(40_000);
    assert!(matches!(Store::open(&disk.join("store"), &keys), Err(Error::DiskFull)));
    assert_eq!(fs::read_dir(&keys.0).unwrap().count(), 0);
    fs::remove_file(disk.join("ballast")).unwrap();

    let mut store = Store::open(&disk.join("store"), &keys).unwrap();
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
    let audio = Audio::Call(call, mic);
    store.export(&disk.join("export"), "a password").unwrap();
    let export = fs::read(disk.join("export")).unwrap();
    let sound = tone(SECOND * 30, 0.5);
    let note = store.start_dictation("Mail", day(0)).unwrap();
    store.record(Audio::Dictation(note)).unwrap().append(&sound[..SECOND]).unwrap();
    let mut recorder = store.record(audio).unwrap();
    recorder.append(&sound[..SECOND * 10]).unwrap();

    // Sound, in the middle of a piece.
    space(50_000);
    assert!(matches!(recorder.append(&sound[SECOND * 10..SECOND * 20]), Err(Error::DiskFull)));
    assert_eq!(recorder.saved_until(), 11 * SECOND as u64);
    assert_eq!(store.listen(audio).unwrap().unwrap().end(), 11 * SECOND as u64);

    // Words, until nothing fits.
    space(100_000);
    let mut saved = 0;
    let error = loop {
        let update = Update {
            resume_from: Checkpoint { moment: u64::from(saved) + 1, words: 0 },
            ..turn(mic, saved, 0, saved.into(), &"word ".repeat(400))
        };
        match store.save_heard(call, mic, &update) {
            Ok(()) => saved += 1,
            Err(error) => break error,
        }
    };
    assert!(matches!(error, Error::DiskFull), "{error:?}");
    let check = |store: &Store| {
        assert_eq!(store.transcript(call, mic).unwrap().turns.len(), saved as usize);
        assert_eq!(store.call(call).unwrap().sources[0].resume_from.moment, u64::from(saved));
    };
    assert!(saved > 0);
    check(&store);
    check(&Store::open(&disk.join("store"), &keys).unwrap());

    // An export and an import, which leave the earlier export and no half files.
    assert!(matches!(store.export(&disk.join("export"), "a password"), Err(Error::DiskFull)));
    assert_eq!(fs::read(disk.join("export")).unwrap(), export);
    let new = Store::import(&disk.join("export"), "a password", &disk.join("new"), &keys);
    assert!(matches!(new, Err(Error::DiskFull)));
    assert_eq!(names(&disk.join("new")).len(), 0);
    assert!(!names(disk).iter().any(|path| path.to_string_lossy().contains("steno-temporary")));

    // Deleting works on a full disk too, and makes room.
    store.delete_dictation(note).unwrap();
    assert!(store.listen(Audio::Dictation(note)).unwrap().is_none());

    // With room again, the same recorder goes on, and no sound is missing.
    fs::remove_file(disk.join("ballast")).unwrap();
    recorder.append(&sound[SECOND * 20..]).unwrap();
    let mut listener = store.listen(audio).unwrap().unwrap();
    let heard: Vec<f32> = listener.pieces_from(0).flat_map(|piece| piece.unwrap().samples).collect();
    assert_eq!(heard.len(), sound.len());
    assert!(heard.iter().zip(&sound).all(|(a, b)| (a - b).abs() < 0.0001));
    check(&store);
    store.save_heard(call, mic, &turn(mic, saved, 0, saved.into(), "more")).unwrap();
}

#[test]
#[ignore = "the third test starts it"]
fn without_temporary_files() {
    let disk = env::var(DISK).unwrap();
    let disk = Path::new(&disk);
    let keys = Keys(disk.join("keys"));
    let mut store = Store::open(&disk.join("store"), &keys).unwrap();
    let call = store.start_call("Plan", day(0)).unwrap();
    let mic = store.add_source(call, common::steady("Mic")).unwrap();
    // More than SQLite's own memory for pages, which is 2 MB.
    for number in 0..300 {
        store
            .save_heard(call, mic, &turn(mic, number, 0, number.into(), &format!("word{number} ").repeat(1_500)))
            .unwrap();
    }
    assert_eq!(store.search("word", 500).unwrap().len(), 300);
    store.export(&disk.join("export"), "a password").unwrap();
    Store::import(&disk.join("export"), "a password", &disk.join("new"), &keys).unwrap();
    store.stop_call(call, day(1)).unwrap();
    store.delete_call(call).unwrap();
}

#[test]
#[ignore = "the second test starts it"]
fn imports_with_ever_more_room() {
    let disk = env::var(DISK).unwrap();
    let disk = Path::new(&disk);
    let store = Store::open(&disk.join("store"), &Keys(disk.join("keys"))).unwrap();
    let note = store.start_dictation("Mail", day(0)).unwrap();
    store.save_dictation(note, "hello", "Hello.").unwrap();
    store.record(Audio::Dictation(note)).unwrap().append(&tone(SECOND, 0.5)).unwrap();
    let export = disk.join("export");
    store.export(&export, "a password").unwrap();
    let size = fs::metadata(&export).unwrap().len() as usize;
    let (new, keys) = (disk.join("new"), Keys(disk.join("new keys")));
    fs::create_dir(&keys.0).unwrap();

    // From just too little to unpack it, in steps of one block, so that it runs out of room at every later point too.
    let mut failures = 0;
    for room in (size - 16_384..).step_by(4096) {
        leave_room(disk, room);
        match Store::import(&export, "a password", &new, &keys) {
            Ok(()) => {
                leave_room(disk, 200_000);
                let imported = Store::open(&new, &keys).unwrap();
                assert_eq!(imported.dictation(note).unwrap().cleaned, "Hello.");
                break;
            }
            Err(Error::DiskFull) => failures += 1,
            Err(error) => panic!("with room for {room}: {error:?}"),
        }
        assert_eq!(names(&new), [disk; 0], "with room for {room}");
    }
    assert!(failures > 5, "{failures}");
}
