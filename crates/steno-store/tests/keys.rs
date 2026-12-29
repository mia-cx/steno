mod common;

use std::fs;

use common::{Keys, copy, day, files, tone};
use steno_store::{Audio, Error, KeyStore, Result, Store};

struct Locked;

impl KeyStore for Locked {
    fn read(&self, _: &str) -> Result<Vec<u8>> {
        Err(Error::KeyLocked("the owner said no".into()))
    }

    fn write(&self, _: &str, _: &[u8]) -> Result<()> {
        panic!("a store that exists never gets a new key")
    }
}

#[test]
fn without_its_key_a_store_says_why_and_stays_the_same() {
    let folder = tempfile::tempdir().unwrap();
    let (original, keys) = (folder.path().join("original"), folder.path().join("keys"));
    let store = Store::open(&original, &Keys(keys.clone())).unwrap();
    let dictation = store.start_dictation("Mail", day(0)).unwrap();
    store.save_dictation(dictation, "hello", "Hello.").unwrap();
    store.record(Audio::Dictation(dictation)).unwrap().append(&tone(20_000, 0.5)).unwrap();
    // A copy of an open store is what a crash leaves: part of it is still in the write-ahead log.
    let crashed = folder.path().join("crashed");
    copy(&original, &crashed);
    assert!(crashed.join("store/steno.db-wal").exists());
    let before = files(&crashed);

    let no_keys = folder.path().join("no keys");
    assert!(matches!(Store::open(&crashed, &Keys(no_keys.clone())), Err(Error::KeyMissing)));
    assert!(!no_keys.exists(), "it made a new key");

    assert!(matches!(Store::open(&crashed, &Locked), Err(Error::KeyLocked(_))));

    let wrong_keys = folder.path().join("wrong keys");
    let name = fs::read_dir(&keys).unwrap().next().unwrap().unwrap().file_name();
    for wrong in [vec![7; 32], b"too short".to_vec()] {
        Keys(wrong_keys.clone()).write(name.to_str().unwrap(), &wrong).unwrap();
        assert!(matches!(Store::open(&crashed, &Keys(wrong_keys.clone())), Err(Error::KeyWrong)));
        assert_eq!(fs::read(wrong_keys.join(&name)).unwrap(), wrong);
    }

    assert_eq!(files(&crashed), before);
    let store = Store::open(&crashed, &Keys(keys)).unwrap();
    assert_eq!(store.dictation(dictation).unwrap().cleaned, "Hello.");
}

#[test]
fn a_database_that_is_cut_off_is_damaged_and_not_new() {
    let folder = tempfile::tempdir().unwrap();
    let keys = Keys(folder.path().join("keys"));
    fs::create_dir(folder.path().join("store")).unwrap();
    assert!(matches!(Store::open(folder.path(), &keys), Err(Error::Missing)));
    for size in [0, 10] {
        fs::write(folder.path().join("store/steno.db"), vec![1; size]).unwrap();
        assert!(matches!(Store::open(folder.path(), &keys), Err(Error::Damaged)));
        assert_eq!(fs::read(folder.path().join("store/steno.db")).unwrap(), vec![1; size]);
    }
}
