//! Every kind of thing a store holds, looked for in every file, and taken to another computer.

mod common;

use std::{fs, path::Path};

use common::{Keys, SECOND, copy, day, files, turn};
use steno_core::{
    transcript::{SpeakerId, TurnId},
    word_lists::{Pair, WordLists},
};
use steno_store::{Artifact, Audio, Error, Note, Store};

/// In every text and name below.
const SECRET: &str = "Quokka";

/// Sound that would show: the same two loud samples again and again.
fn sound() -> Vec<f32> {
    [0.5, -0.5].repeat(SECOND * 3 / 2)
}

fn fill(store: &mut Store) {
    let secret = |what: &str| format!("{SECRET} {what}");
    let dictation = store.start_dictation(&secret("app"), day(0)).unwrap();
    store.save_dictation(dictation, &secret("raw"), &secret("cleaned")).unwrap();
    let mut recorder = store.record(Audio::Dictation(dictation)).unwrap();
    recorder.append(&sound()).unwrap();
    recorder.finish().unwrap();
    store.add_learned(&secret("writing")).unwrap();
    let pairs = || vec![Pair { from: secret("from"), to: secret("to") }];
    let lists = WordLists { dictionary: vec![secret("term")], corrections: pairs(), replacements: pairs() };
    store.set_word_lists(&lists).unwrap();
    store.set_setting(&secret("setting"), &secret("value")).unwrap();

    let call = store.start_call(&secret("title"), day(1)).unwrap();
    let mic = store.add_source(call, &secret("source")).unwrap();
    // Enough text that SQLite moves it out of its memory and into its files.
    for number in 0..400 {
        let (token, changes) = turn(mic, number, 0, number.into(), &secret(&format!("said {number} ")).repeat(20));
        store.save_heard(call, mic, &[token], &changes, number.into()).unwrap();
    }
    store.save_cleaned(call, TurnId { source: mic, number: 0 }, &secret("cleaned")).unwrap();
    store.name_speaker(call, SpeakerId { source: mic, number: 0 }, &secret("name")).unwrap();
    store.join_speakers(call, SpeakerId { source: mic, number: 1 }, SpeakerId { source: mic, number: 0 }).unwrap();
    store.save_notes(call, &[Note { text: secret("note"), turn: None, is_from_owner: true }]).unwrap();
    store.save_artifact(call, &Artifact { name: secret("spec.md"), content: secret("spec").into() }).unwrap();
    let mut recorder = store.record(Audio::Call(call, mic)).unwrap();
    recorder.append(&sound()).unwrap();
    recorder.skip_to(9 * SECOND as u64).unwrap();
    store.stop_call(call, day(2)).unwrap();
}

/// Everything that can be read from a store, as text.
fn everything(store: &Store) -> String {
    let mut all = format!("{:?}", (store.dictations(99), store.learned::<String>(), store.word_lists(), store.keep()));
    all += &format!("{:?}", store.setting::<String>(&format!("{SECRET} setting")));
    all += &format!("{:?}", store.search(SECRET, 9_999));
    let mut audio: Vec<Audio> = store.dictations(99).unwrap().iter().map(|it| Audio::Dictation(it.id)).collect();
    for call in store.calls().unwrap() {
        let (id, source) = (call.id, call.sources[0].id);
        audio.push(Audio::Call(id, source));
        all += &format!("{call:?}{:?}{:?}", store.tokens(id, source), store.transcript(id, source));
        all += &format!("{:?}{:?}", store.cleaned(id), store.speakers(id));
        all += &format!("{:?}{:?}", store.notes(id), store.artifacts(id));
    }
    for audio in audio {
        let mut listener = store.listen(audio).unwrap().unwrap();
        all += &format!("{}{:?}", listener.end(), listener.pieces_from(0).collect::<Vec<_>>());
    }
    assert!(!all.contains("Err("));
    all
}

fn assert_nothing_shows(folder: &Path) {
    let loud = i16::MAX.to_le_bytes().into_iter().chain((-i16::MAX).to_le_bytes()).collect::<Vec<u8>>().repeat(4);
    let float = sound()[..4].iter().flat_map(|sample| sample.to_le_bytes()).collect::<Vec<u8>>();
    let files = files(folder);
    assert!(files.len() > 2);
    for (path, content) in files {
        assert!(!path.strip_prefix(folder).unwrap().to_str().unwrap().contains(SECRET));
        for secret in [SECRET.as_bytes(), SECRET.to_lowercase().as_bytes(), b"SQLite format", &loud, &float] {
            assert!(!content.windows(secret.len()).any(|part| part == secret), "in {}", path.display());
        }
    }
}

#[test]
fn no_file_shows_text_names_or_sound() {
    let folder = tempfile::tempdir().unwrap();
    let store_folder = folder.path().join("store");
    let mut store = Store::open(&store_folder, &Keys(folder.path().join("keys"))).unwrap();
    fill(&mut store);
    store.export(&store_folder.join("copy"), "a password").unwrap();
    assert!(store_folder.join("steno.db-wal").metadata().unwrap().len() > 0, "the log has to be looked at too");
    assert_nothing_shows(&store_folder);
    store.clear(day(20)).unwrap();
    assert_nothing_shows(&store_folder);
    drop(store);
    assert_nothing_shows(&store_folder);
}

#[test]
fn an_export_opens_on_a_new_computer_and_holds_everything() {
    let folder = tempfile::tempdir().unwrap();
    let export = folder.path().join("everything.steno");
    fs::write(&export, "an earlier export").unwrap();
    let mut store = Store::open(&folder.path().join("old"), &Keys(folder.path().join("old keys"))).unwrap();
    fill(&mut store);
    store.export(&export, "a password").unwrap();
    let before = files(folder.path()).into_keys().filter(|path| path.extension().is_some_and(|end| end == "part"));
    assert_eq!(before.count(), 0);

    let (new, keys) = (folder.path().join("new"), Keys(folder.path().join("new keys")));
    assert!(matches!(Store::import(&export, "a pasword", &new, &keys), Err(Error::PasswordWrong)));
    let imported = Store::import(&export, "a password", &new, &keys).unwrap();
    assert_eq!(everything(&imported), everything(&store));
    drop(imported);
    let names: Vec<_> = files(&new).into_keys().filter(|path| path.parent() == Some(&new)).collect();
    assert_eq!(names, [new.join("steno.db")]);
    assert_eq!(everything(&Store::open(&new, &keys).unwrap()), everything(&store));
    assert!(matches!(Store::import(&export, "a password", &new, &keys), Err(Error::AlreadyExists)));
}

#[test]
fn a_damaged_export_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let export = folder.path().join("everything.steno");
    let mut store = Store::open(&folder.path().join("old"), &Keys(folder.path().join("old keys"))).unwrap();
    fill(&mut store);
    store.export(&export, "a password").unwrap();
    let whole = fs::read(&export).unwrap();
    let mut changed = whole.clone();
    changed[whole.len() - 20_000] ^= 1;
    let (new, keys) = (folder.path().join("new"), folder.path().join("new keys"));
    for broken in [&whole[..50], &whole[..100_000], &whole[..whole.len() - 50_000], &changed] {
        fs::write(&export, broken).unwrap();
        assert!(matches!(Store::import(&export, "a password", &new, &Keys(keys.clone())), Err(Error::Damaged)));
        assert!(!keys.exists());
    }
    fs::write(&export, whole).unwrap();
    Store::import(&export, "a password", &new, &Keys(keys)).unwrap();
}

#[test]
fn a_changed_page_in_the_database_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let keys = Keys(folder.path().join("keys"));
    let original = folder.path().join("original");
    fill(&mut Store::open(&original, &keys).unwrap());
    let changed = folder.path().join("changed");
    copy(&original, &changed);
    let mut database = fs::read(changed.join("steno.db")).unwrap();
    // The first page stays good, so the damage only shows on reading.
    database[4096..].iter_mut().step_by(4096).for_each(|byte| *byte ^= 1);
    fs::write(changed.join("steno.db"), database).unwrap();
    let store = Store::open(&changed, &keys);
    assert!(matches!(store.and_then(|store| store.calls()), Err(Error::Damaged)));
}
