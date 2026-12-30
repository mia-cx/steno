//! Every kind of thing a store holds, looked for in every file, and taken to another computer.

mod common;

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, SystemTime},
};

use common::{Keys, SECOND, copy, day, files, names, recordings, tone, turn};
use steno_core::{
    call::MutedBy,
    transcript::{SpeakerId, TurnId},
    word_lists::{Pair, WordLists},
};
use steno_store::{Artifact, Audio, Delivery, Destination, Error, Gap, NewSource, NoteLine, NotesText, Store};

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
    store.start_memo(&secret("memo"), Destination::Cursor, day(0)).unwrap();
    let memo = store.memo(&secret("memo")).unwrap().id;
    store.record(Audio::Dictation(memo)).unwrap().append(&sound()).unwrap();
    store.set_delivery(&secret("memo"), Delivery::Sent).unwrap();
    store.finish_memo(&secret("memo")).unwrap();
    store.add_learned(SystemTime::now(), &secret("writing")).unwrap();
    let pairs = || vec![Pair { from: secret("from"), to: secret("to") }];
    let lists = WordLists { dictionary: vec![secret("term")], corrections: pairs(), replacements: pairs() };
    store.set_word_lists(&lists).unwrap();
    store.set_setting(&secret("setting"), &secret("value")).unwrap();

    let call = store.start_call(&secret("title"), day(1)).unwrap();
    let (key, name) = (secret("key"), secret("source"));
    let source = NewSource { key: &key, name: &name, is_owner: true, is_steady: false };
    let mic = store.add_source(call, source).unwrap();
    store.set_muted_by(call, Some(MutedBy::App)).unwrap();
    store.add_gap(call, &Gap { source: Some(mic), gap: 5..9 }).unwrap();
    // Enough text that SQLite moves it out of its memory and into its files.
    for number in 0..400 {
        let said = secret(&format!("said {number} ")).repeat(20);
        store.save_heard(call, mic, &turn(mic, number, 0, number.into(), &said)).unwrap();
    }
    store.save_cleaned(call, TurnId { source: mic, number: 0 }, &secret("cleaned")).unwrap();
    store.name_speaker(call, SpeakerId { source: mic, number: 0 }, &secret("name")).unwrap();
    store.join_speakers(call, SpeakerId { source: mic, number: 1 }, SpeakerId { source: mic, number: 0 }).unwrap();
    let line = |what| vec![NoteLine { text: secret(what), at: Some(0) }];
    let (decisions, todos, questions) = (line("decision"), line("to-do"), line("question"));
    let text = NotesText { summary: secret("summary"), decisions, todos, questions };
    store.save_notes(call, &secret("state of the notes"), &text).unwrap();
    let draft = Artifact { name: secret("mail.md"), content: secret("mail").into() };
    store.save_draft(call, &draft, &secret("state of the draft"), false).unwrap();
    store.save_artifact(call, &Artifact { name: secret("spec.md"), content: secret("spec").into() }).unwrap();
    let mut recorder = store.record(Audio::Call(call, mic)).unwrap();
    recorder.append(&sound()).unwrap();
    recorder.skip_to(9 * SECOND as u64).unwrap();
    store.stop_call(call, day(2)).unwrap();
    store.complete_call(call).unwrap();
}

/// Everything that can be read from a store, as text.
fn everything(store: &Store) -> String {
    everything_but(store, &[])
}

/// The same without the sound of these recordings.
fn everything_but(store: &Store, left_out: &[Audio]) -> String {
    let mut all = format!("{:?}", (store.dictations(99), store.learned::<String>(), store.word_lists(), store.keep()));
    all += &format!("{:?}", store.setting::<String>(&format!("{SECRET} setting")));
    all += &format!("{:?}", store.search(SECRET, 9_999));
    let mut audio: Vec<Audio> = store.dictations(99).unwrap().iter().map(|it| Audio::Dictation(it.id)).collect();
    for call in store.calls().unwrap() {
        let (id, source) = (call.id, call.sources[0].id);
        audio.push(Audio::Call(id, source));
        all += &format!("{call:?}{:?}", store.transcript(id, source));
        all += &format!("{:?}{:?}{:?}", store.cleaned(id), store.speakers(id), store.gaps(id));
        all += &format!("{:?}{:?}", store.notes::<String>(id), store.artifacts(id));
        for artifact in store.artifacts(id).unwrap() {
            all += &format!("{:?}", store.draft::<String>(id, &artifact.name));
        }
    }
    for audio in audio.into_iter().filter(|audio| !left_out.contains(audio)) {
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
    assert!(store_folder.join("store/steno.db-wal").metadata().unwrap().len() > 0, "the log has to be looked at too");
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
    Store::import(&export, "a password", &new, &keys).unwrap();
    let imported = Store::open(&new, &keys).unwrap();
    assert_eq!(everything(&imported), everything(&store));
    drop(imported);
    let left = names(&new).into_iter().filter(|path| !path.parent().unwrap().ends_with("recordings"));
    assert_eq!(left.collect::<Vec<_>>(), [new.join("store/steno.db")]);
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
    let mut database = fs::read(changed.join("store/steno.db")).unwrap();
    // The first page stays good, so the damage only shows on reading.
    database[4096..].iter_mut().step_by(4096).for_each(|byte| *byte ^= 1);
    fs::write(changed.join("store/steno.db"), database).unwrap();
    let store = Store::open(&changed, &keys);
    assert!(matches!(store.and_then(|store| store.calls()), Err(Error::Damaged)));
}

#[test]
fn an_export_holds_one_moment_while_things_are_deleted() {
    for delay in [0, 20, 60, 120, 200] {
        let folder = tempfile::tempdir().unwrap();
        let open = || Store::open(&folder.path().join("old"), &Keys(folder.path().join("old keys"))).unwrap();
        let mut store = open();
        let ids: Vec<_> = (0..40).map(|_| store.start_dictation("Mail", day(0)).unwrap()).collect();
        for id in &ids {
            store.record(Audio::Dictation(*id)).unwrap().append(&tone(SECOND, 0.5)).unwrap();
        }
        let (export, exporting) = (folder.path().join("export"), open());
        thread::scope(|scope| {
            let target = &export;
            let running = scope.spawn(move || exporting.export(target, "a password"));
            thread::sleep(Duration::from_millis(delay));
            for id in &ids {
                store.delete_dictation(*id).unwrap();
            }
            running.join().unwrap().unwrap();
        });
        let (new, keys) = (folder.path().join("new"), Keys(folder.path().join("keys")));
        Store::import(&export, "a password", &new, &keys).unwrap();
        let new = Store::open(&new, &keys).unwrap();
        for dictation in new.dictations(99).unwrap() {
            assert!(new.listen(Audio::Dictation(dictation.id)).unwrap().is_some(), "after {delay} ms");
        }
        assert_eq!(store.dictations(99).unwrap(), []);
        assert_eq!(recordings(&folder.path().join("old")).len(), 0);
    }
}

#[test]
fn an_export_leaves_out_what_is_damaged_or_missing_and_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let old = folder.path().join("old");
    let mut store = Store::open(&old, &Keys(folder.path().join("old keys"))).unwrap();
    fill(&mut store);
    // A dictation whose recording gets damaged, and a Call whose recording goes missing.
    let record = |store: &Store, audio| {
        let before = recordings(&old);
        store.record(audio).unwrap().append(&tone(SECOND * 3, 0.5)).unwrap();
        recordings(&old).into_iter().find(|(path, _)| !before.contains_key(path)).unwrap()
    };
    let damaged = Audio::Dictation(store.start_dictation("Mail", day(3)).unwrap());
    let call = store.start_call("Plan", day(3)).unwrap();
    let missing = Audio::Call(call, store.add_source(call, common::steady("Mic")).unwrap());
    let ((damaged_path, mut content), (missing_path, _)) = (record(&store, damaged), record(&store, missing));
    content[500] ^= 1;
    fs::write(damaged_path, content).unwrap();
    fs::remove_file(missing_path).unwrap();

    let export = folder.path().join("export");
    let left_out = store.export(&export, "a password").unwrap();
    assert_eq!(left_out.len(), 2);
    assert!(left_out.contains(&damaged) && left_out.contains(&missing));

    let (new, keys) = (folder.path().join("new"), Keys(folder.path().join("keys")));
    Store::import(&export, "a password", &new, &keys).unwrap();
    let new = Store::open(&new, &keys).unwrap();
    assert_eq!(everything_but(&new, &left_out), everything_but(&store, &left_out));
    for audio in left_out {
        assert!(matches!(new.listen(audio), Err(Error::Missing)));
    }
    // The new store has nothing more to lose.
    assert_eq!(new.export(&export, "a password").unwrap(), []);
}

#[test]
fn half_a_piece_after_the_saved_ones_is_no_damage() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&folder.path().join("old"), &Keys(folder.path().join("old keys"))).unwrap();
    let id = store.start_dictation("Mail", day(0)).unwrap();
    store.record(Audio::Dictation(id)).unwrap().append(&tone(SECOND * 3, 0.5)).unwrap();
    let export = folder.path().join("export");
    let (path, content) = recordings(&folder.path().join("old")).pop_first().unwrap();
    // This is what a recording that goes on looks like.
    fs::write(&path, [&content[..], &content[..5_000]].concat()).unwrap();
    assert_eq!(store.export(&export, "a password").unwrap(), []);
    let (new, keys) = (folder.path().join("new"), Keys(folder.path().join("keys")));
    Store::import(&export, "a password", &new, &keys).unwrap();
    let new = Store::open(&new, &keys).unwrap();
    assert_eq!(new.listen(Audio::Dictation(id)).unwrap().unwrap().end(), 3 * SECOND as u64);
}

#[test]
fn an_import_checks_every_recording() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&folder.path().join("old"), &Keys(folder.path().join("old keys"))).unwrap();
    let id = store.start_dictation("Mail", day(0)).unwrap();
    store.record(Audio::Dictation(id)).unwrap().append(&tone(SECOND * 3, 0.5)).unwrap();
    let export = folder.path().join("export");
    store.export(&export, "a password").unwrap();
    let recording = recordings(&folder.path().join("old")).pop_first().unwrap().1;
    let mut content = fs::read(&export).unwrap();
    let at = content.windows(24).position(|part| part == &recording[..24]).unwrap();
    // In the first piece, and in the last.
    for damaged in [at + 500, at + recording.len() - 500] {
        content[damaged] ^= 1;
        fs::write(&export, &content).unwrap();
        let new = folder.path().join("new");
        let imported = Store::import(&export, "a password", &new, &Keys(folder.path().join("keys")));
        assert!(matches!(imported, Err(Error::Damaged)));
        assert_eq!(names(&new).len(), 0);
        content[damaged] ^= 1;
    }
}
