//! A made-up history of StenoTab. The tables, the encryption and the names in the JSON are those of its source. Nothing
//! here looks at the real one or at the Keychain.
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use steno_store::{Error, KeyStore, Part, Result, StenoTab, Written};

const KEY: [u8; 64] = [7; 64];
const START: SystemTime = UNIX_EPOCH;

/// From `PersonalizationDatabase.schema`.
const SCHEMA: &str = "
    CREATE TABLE personalization_metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL);
    CREATE TABLE personalization_scope (
        id INTEGER PRIMARY KEY, kind TEXT NOT NULL, lookup_hmac BLOB NOT NULL, value_sealed BLOB NOT NULL,
        key_version INTEGER NOT NULL, created_at_ms INTEGER NOT NULL, UNIQUE(kind, lookup_hmac)
    );
    CREATE TABLE personalization_event (
        sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, kind TEXT NOT NULL,
        captured_at_ms INTEGER NOT NULL, payload_sealed BLOB NOT NULL, payload_hmac BLOB NOT NULL,
        key_version INTEGER NOT NULL
    );
    CREATE INDEX personalization_event_kind_time ON personalization_event(kind, captured_at_ms DESC);";

/// Gives this answer, and counts how often somebody asked.
struct Keychain(fn() -> Result<Vec<u8>>, Cell<usize>);

impl KeyStore for Keychain {
    fn read(&self, name: &str) -> Result<Vec<u8>> {
        assert_eq!(name, "corpus-key-v1");
        self.1.set(self.1.get() + 1);
        (self.0)()
    }

    fn write(&self, _: &str, _: &[u8]) -> Result<()> {
        panic!("nobody writes there")
    }
}

fn keychain() -> Keychain {
    Keychain(|| Ok(KEY.to_vec()), Cell::default())
}

struct Old {
    folder: tempfile::TempDir,
    db: Connection,
}

impl Old {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let db = Connection::open(folder.path().join("personalization.sqlite")).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        Self { folder, db }
    }

    fn path(&self) -> PathBuf {
        self.folder.path().join("personalization.sqlite")
    }

    fn tab(&self) -> StenoTab {
        StenoTab::new(self.path())
    }

    fn read(&self) -> Vec<Written> {
        self.tab().read(&keychain(), START).unwrap().1
    }

    fn count(&self) -> usize {
        self.tab().count(START, 0).unwrap().0
    }

    fn add(&self, kind: &str, at: i64, event: Value) {
        add(&self.db, kind, at, &event);
    }

    fn accept(&self, id: &str, before: &str, text: &str, at: i64) {
        let event = json!({
            "id": id, "field": field(before, "!"), "insertion": text, "acceptanceScope": "next_word",
            "context": context("com.apple.mail"), "capturedAt": at as f64 + 0.25,
        });
        self.add("accepted_suggestion", at, event);
    }
}

fn add(db: &Connection, kind: &str, at: i64, event: &Value) {
    let count: i64 = db.query_row("SELECT count(*) FROM personalization_event", [], |row| row.get(0)).unwrap();
    let nonce = [count as u8; 12];
    let sealed = Aes256Gcm::new_from_slice(&KEY[..32]).unwrap().encrypt(
        &Nonce::from(nonce),
        Payload { msg: event.to_string().as_bytes(), aad: b"cx.mia.stenotab.personalization:v1" },
    );
    let sealed = [&nonce[..], &sealed.unwrap()].concat();
    let sql = "INSERT INTO personalization_event (id, kind, captured_at_ms, payload_sealed, payload_hmac, key_version)
        VALUES (?1, ?2, ?3, ?4, x'00', 1)";
    db.execute(sql, params![format!("event {count}"), kind, at, sealed]).unwrap();
}

/// The cursor is between the two.
fn field(before: &str, after: &str) -> Value {
    let text = format!("{before}{after}");
    json!({ "text": text, "selection": { "location": before.encode_utf16().count(), "length": 0 } })
}

fn context(app: &str) -> Value {
    json!({ "applicationBundleIdentifier": app, "inputKind": "comment", "editorIdentifier": "secret window" })
}

fn edit(provenance: &str, before: &str, text: &str, at: i64) -> Value {
    json!({
        "insertedText": text, "provenance": provenance, "fieldBefore": field(before, " from somebody else"),
        "selectionBefore": { "location": 0, "length": 0 }, "selectionAfter": { "location": 0, "length": 0 },
        "startedAt": at - 5, "endedAt": at,
    })
}

fn episode(edits: Vec<Value>, at: i64) -> Value {
    json!({
        "id": "an episode", "initialField": field("a letter from somebody else", ""),
        "finalField": field("the whole field", ""), "edits": edits, "context": context("com.apple.Notes"),
        "startedAt": 1, "endedAt": at, "boundary": "submitted",
    })
}

fn moment(at: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(at)
}

/// Everything in the folder: names, content, and when it changed last.
fn everything(folder: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let entries = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path());
    entries
        .map(|path| (path.clone(), (fs::read(&path).unwrap(), path.metadata().unwrap().modified().unwrap())))
        .collect()
}

#[test]
fn only_what_the_owner_typed_or_accepted_comes_over() {
    let old = Old::new();
    old.accept("first", "Hallo 👋 daar", " allemaal", 1_000);
    old.accept("mistake", "Hallo", " nee", 2_000);
    let undone = json!({ "id": "x", "kind": "reverted", "acceptanceID": "mistake", "affectedText": " nee" });
    old.add("completion_feedback", 2_500, undone);
    let followed = json!({ "id": "y", "kind": "typed_suggestion_match", "affectedText": "typed along" });
    old.add("completion_feedback", 2_600, followed);
    let edits = vec![
        edit("directly_typed", "one\ntwo ", "three", 2_990),
        edit("accepted_suggestion", "", "its own event", 2_991),
        edit("reconciled", "", "pasted by the app", 2_992),
        json!({
            "insertedText": "", "deletedText": "gone", "provenance": "directly_typed", "startedAt": 1, "endedAt": 2_993,
            "selectionBefore": { "location": 0, "length": 0 }, "selectionAfter": { "location": 0, "length": 0 },
        }),
    ];
    old.add("writing_episode", 3_000, episode(edits, 3_000));
    old.add("writing_episode", 4_000, episode(vec![edit("reconciled", "", "not theirs", 4_000)], 4_000));

    let written = |at, app: &str, is_typed, part| Written {
        at: moment(at),
        app: Some(app.into()),
        website: None,
        kind: Some("comment".into()),
        is_typed,
        parts: vec![part],
    };
    let part = |before: &str, text: &str, at| Part { before: before.into(), text: text.into(), at: moment(at) };
    let wanted = [
        written(1_000, "com.apple.mail", false, part("Hallo 👋 daar", " allemaal", 1_000)),
        written(3_000, "com.apple.Notes", true, part("one\ntwo ", "three", 2_990)),
    ];
    assert_eq!(old.read(), wanted);
    // Without the key nobody can tell which of them are left out.
    assert_eq!(old.tab().count(START, 0).unwrap(), (4, 6));
    assert_eq!(old.tab().count(moment(2_000), 0).unwrap(), (3, 6));
    assert_eq!(old.tab().count(START, 5).unwrap(), (1, 6));
    assert_eq!(old.tab().count(START, 6).unwrap(), (0, 6));
    assert_eq!(old.tab().read(&keychain(), moment(2_600)).unwrap().1.len(), 1);
}

/// Between two changes, with changes that are only in the log yet, and in the middle of a change. StenoTab is open in all
/// of them, and stays so.
#[test]
fn reading_leaves_every_file_as_it_was() {
    let old = Old::new();
    old.accept("first", "a", "b", 1_000);
    let is_untouched = |count| {
        let before = everything(old.folder.path());
        assert_eq!((old.count(), old.read().len()), (count, count));
        assert_eq!(everything(old.folder.path()), before);
        before.len()
    };
    assert_eq!(is_untouched(1), 1);

    // A change that doesn't fit in memory is in the file before it is certain. The log knows how to undo it.
    let fill = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
        INSERT INTO personalization_event (id, kind, captured_at_ms, payload_sealed, payload_hmac, key_version)
        SELECT 'half ' || i, 'writing_episode', 1, zeroblob(3000), x'00', 1 FROM n";
    let size = old.path().metadata().unwrap().len();
    old.db.execute_batch(&format!("PRAGMA cache_size = 5; BEGIN; {fill}")).unwrap();
    assert!(old.path().metadata().unwrap().len() > size, "the change is in the file");
    assert_eq!(is_untouched(1), 2, "the file and the log");
    old.db.execute_batch("ROLLBACK").unwrap();

    // StenoTab doesn't use this kind of log now, and an older or a newer one may.
    old.db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())).unwrap();
    let size = old.path().metadata().unwrap().len();
    old.accept("second", "a", "b", 2_000);
    assert_eq!(old.path().metadata().unwrap().len(), size);
    assert_eq!(is_untouched(2), 3, "the file, the log and its index");
    let files = ["", "-wal"].map(|end| old.folder.path().join(format!("personalization.sqlite{end}")));

    // The same files after StenoTab crashed. Opening them would finish the change and remove the log.
    let crashed = tempfile::tempdir().unwrap();
    for file in &files {
        fs::copy(file, crashed.path().join(file.file_name().unwrap())).unwrap();
    }
    let before = everything(crashed.path());
    let tab = StenoTab::new(crashed.path().join("personalization.sqlite"));
    assert_eq!((tab.count(START, 0).unwrap().0, tab.read(&keychain(), START).unwrap().1.len()), (2, 2));
    assert_eq!(everything(crashed.path()), before);
}

#[test]
fn it_reads_whole_changes_while_stenotab_writes() {
    for log in ["DELETE", "WAL"] {
        let old = Old::new();
        old.db.query_row(&format!("PRAGMA journal_mode = {log}"), [], |_| Ok(())).unwrap();
        let (path, stops) = (old.path(), Arc::new(AtomicBool::new(false)));
        let for_writer = stops.clone();
        let writer = std::thread::spawn(move || {
            let mut db = Connection::open(path).unwrap();
            let mut count = 0;
            while !for_writer.load(Ordering::Relaxed) {
                let step = db.transaction().unwrap();
                // Always two at once.
                for _ in 0..2 {
                    add(&step, "accepted_suggestion", 1_000, &json!({}));
                }
                step.commit().unwrap();
                count += 2;
                std::thread::sleep(Duration::from_millis(7));
            }
            count
        });
        let mut last = 0;
        for _ in 0..60 {
            let count = old.count();
            assert!(count >= last && count.is_multiple_of(2), "{count} after {last}");
            last = count;
        }
        stops.store(true, Ordering::Relaxed);
        assert_eq!(old.count(), writer.join().unwrap());
        assert!(last > 10, "{last}");
    }
}

#[test]
fn without_a_history_nobody_is_asked_for_a_key() {
    let folder = tempfile::tempdir().unwrap();
    let tab = StenoTab::new(folder.path().join("StenoTab/personalization.sqlite"));
    let keys = keychain();
    assert_eq!(tab.count(START, 0).unwrap(), (0, 0));
    assert_eq!(tab.read(&keys, START).unwrap(), (0, Vec::new()));
    assert_eq!((keys.1.get(), everything(folder.path()).len()), (0, 0));
    assert_eq!(Old::new().count(), 0);
}

#[test]
fn without_the_right_key_nothing_comes_over() {
    let old = Old::new();
    old.accept("first", "a", "b", 1_000);
    let error = |answer| old.tab().read(&Keychain(answer, Cell::default()), START).unwrap_err();
    assert!(matches!(error(|| Err(Error::KeyLocked("the owner said no".into()))), Error::KeyLocked(_)));
    assert!(matches!(error(|| Err(Error::KeyMissing)), Error::KeyMissing));
    assert!(matches!(error(|| Ok(vec![7; 32])), Error::KeyWrong));
    assert!(matches!(error(|| Ok(vec![8; 64])), Error::Damaged));

    // One event that is broken doesn't keep the others.
    old.db.execute("UPDATE personalization_event SET payload_sealed = x'0102'", []).unwrap();
    old.accept("second", "a", "c", 2_000);
    assert_eq!(old.read().len(), 1);
}
