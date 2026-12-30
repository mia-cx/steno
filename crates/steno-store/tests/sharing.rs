//! Several copies of the app on one folder, and one vault for several stores.

mod common;

use std::{fs, thread};

use common::{Keys, SECOND, day, files, recordings, tone};
use steno_store::{Audio, Error, NewSource, NotesText, Store};

#[test]
fn copies_that_make_a_store_at_once_share_one() {
    for _ in 0..10 {
        let folder = tempfile::tempdir().unwrap();
        let open = || Store::open(&folder.path().join("store"), &Keys(folder.path().join("keys")));
        thread::scope(|scope| {
            for number in 0..8 {
                scope.spawn(move || open().unwrap().set_setting(&number.to_string(), &number).unwrap());
            }
        });
        let store = open().unwrap();
        for number in 0..8 {
            assert_eq!(store.setting(&number.to_string()).unwrap(), Some(number));
        }
    }
}

#[test]
fn only_one_copy_records_and_the_other_can_read() {
    let folder = tempfile::tempdir().unwrap();
    let open = || Store::open(&folder.path().join("store"), &Keys(folder.path().join("keys"))).unwrap();
    let (first, second) = (open(), open());
    let audio = Audio::Dictation(first.start_dictation("Mail", day(0)).unwrap());
    let mut recorder = first.record(audio).unwrap();
    recorder.append(&tone(SECOND * 2, 0.5)).unwrap();
    assert!(matches!(second.record(audio), Err(Error::InUse)));
    assert!(matches!(second.start_call("Plan", day(0)), Err(Error::InUse)));
    assert_eq!(second.listen(audio).unwrap().unwrap().end(), 2 * SECOND as u64);
    // The recorder goes on without its store, so the place stays taken.
    drop(first);
    assert!(second.record(audio).is_err());
    drop(recorder);
    assert_eq!(second.record(audio).unwrap().saved_until(), 2 * SECOND as u64);
}

#[test]
fn two_threads_of_one_app_record_at_the_same_time() {
    let folder = tempfile::tempdir().unwrap();
    let open = || Store::open(&folder.path().join("store"), &Keys(folder.path().join("keys"))).unwrap();
    let (store, stranger) = (open(), open());
    let shared = store.share().unwrap();
    let dictation = Audio::Dictation(store.start_dictation("Mail", day(0)).unwrap());
    let call = shared.start_call("Plan", day(0)).unwrap();
    let mic = shared.add_source(call, NewSource { key: "mic", name: "Me", is_owner: true, is_steady: true }).unwrap();
    let (mut one, mut other) = (store.record(dictation).unwrap(), shared.record(Audio::Call(call, mic)).unwrap());
    one.append(&tone(SECOND, 0.5)).unwrap();
    other.append(&tone(SECOND, 0.5)).unwrap();
    assert!(matches!(shared.record(dictation), Err(Error::InUse)));
    // The right to record goes on with the last of the two.
    drop((store, one));
    assert!(matches!(stranger.record(dictation), Err(Error::InUse)));
    drop((shared, other));
    stranger.record(dictation).unwrap();
}

#[test]
fn a_recording_has_one_recorder_at_a_time() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&folder.path().join("store"), &Keys(folder.path().join("keys"))).unwrap();
    let [audio, other] = [0, 1].map(|on| Audio::Dictation(store.start_dictation("Mail", day(on)).unwrap()));
    let mut recorder = store.record(audio).unwrap();
    // Also before anything is saved, when the second one would begin with an empty file.
    assert!(matches!(store.record(audio), Err(Error::InUse)));
    recorder.append(&tone(SECOND * 2, 0.5)).unwrap();
    assert!(matches!(store.record(audio), Err(Error::InUse)));
    store.record(other).unwrap().append(&tone(SECOND, 0.5)).unwrap();
    recorder.append(&tone(SECOND, 0.5)).unwrap();
    assert_eq!(store.listen(audio).unwrap().unwrap().pieces_from(0).map(Result::unwrap).count(), 3);
    drop(recorder);
    assert_eq!(store.record(audio).unwrap().saved_until(), 3 * SECOND as u64);
}

#[test]
fn a_saved_recording_is_never_cut_off_or_made_anew() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&folder.path().join("store"), &Keys(folder.path().join("keys"))).unwrap();
    let audio = Audio::Dictation(store.start_dictation("Mail", day(0)).unwrap());
    store.record(audio).unwrap().append(&tone(SECOND * 5, 0.5)).unwrap();
    let (path, whole) = recordings(folder.path()).pop_first().unwrap();
    for short in [0, 10, whole.len() / 2, whole.len() - 1] {
        fs::write(&path, &whole[..short]).unwrap();
        assert!(matches!(store.record(audio), Err(Error::Damaged)), "{short}");
        assert!(matches!(store.listen(audio), Err(Error::Damaged)), "{short}");
        assert_eq!(fs::read(&path).unwrap().len(), short);
    }
    fs::remove_file(&path).unwrap();
    assert!(matches!(store.record(audio), Err(Error::Missing)));
    assert!(matches!(store.listen(audio), Err(Error::Missing)));
    assert!(!path.exists());
}

#[test]
fn files_that_steno_did_not_make_stay() {
    let folder = tempfile::tempdir().unwrap();
    let store = folder.path().join("store");
    fs::create_dir(&store).unwrap();
    let export = folder.path().join("copy.steno");
    let holidays = ["steno-temporary", "steno-temporary-holiday"].map(|name| store.join(name));
    holidays.iter().for_each(|path| fs::create_dir(path).unwrap());
    let theirs = [
        store.join("new.db"),
        store.join("export.db"),
        folder.path().join("copy.steno.part"),
        holidays[0].join("photo"),
        holidays[1].join("photo"),
    ];
    theirs.iter().for_each(|path| fs::write(path, "mine").unwrap());
    // The second time, it cleans up first.
    for _ in 0..2 {
        Store::open(&store, &Keys(folder.path().join("keys"))).unwrap().export(&export, "a password").unwrap();
    }
    for path in theirs {
        assert_eq!(fs::read(&path).ok().as_deref(), Some(&b"mine"[..]), "{}", path.display());
    }
}

#[test]
fn two_stores_with_one_vault_leave_each_others_files() {
    let folder = tempfile::tempdir().unwrap();
    let vault = folder.path().join("vault");
    fs::create_dir(&vault).unwrap();
    let paths = ["one", "two"].map(|name| {
        let store = Store::open(&folder.path().join(name), &Keys(folder.path().join("keys"))).unwrap();
        let call = store.start_call("Plan", day(0)).unwrap();
        store.add_source(call, common::steady(name)).unwrap();
        store.save_notes(call, &name, &NotesText { summary: name.into(), ..NotesText::default() }).unwrap();
        store.write_markdown(call, &vault, || true).unwrap().unwrap()
    });
    assert_ne!(paths[0], paths[1]);
    assert_eq!(files(&vault).len(), 2);
}
