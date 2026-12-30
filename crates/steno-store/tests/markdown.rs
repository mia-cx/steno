mod common;

use std::{
    cell::Cell,
    fs,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use common::{Keys, SECOND, day, files, turn};
use steno_core::transcript::{SpeakerId, TurnId};
use steno_store::{Artifact, CallId, Gap, NoteLine, NotesText, Store};

fn example(folder: &Path) -> (Store, CallId) {
    let mut store = Store::open(&folder.join("store"), &Keys(folder.join("keys"))).unwrap();
    let call = store.start_call("Budget: Q1/Q2", day(0)).unwrap();
    let [mic, teams] = ["Mic", "Teams"].map(|name| store.add_source(call, common::steady(name)).unwrap());
    for (source, second, text) in [(mic, 0, "um we need more"), (teams, 65, "How much?")] {
        store.save_heard(call, source, &turn(source, 0, 0, second, text)).unwrap();
    }
    store.save_cleaned(call, TurnId { source: mic, number: 0 }, "We need more.").unwrap();
    store.name_speaker(call, SpeakerId { source: mic, number: 0 }, "Anna").unwrap();
    let line =
        |text: &str, second: Option<u64>| NoteLine { text: text.into(), at: second.map(|at| at * SECOND as u64) };
    let text = NotesText {
        summary: "They need\nmore.".into(),
        decisions: Vec::new(),
        todos: vec![line("Find out how much (Anna)", Some(65)), line("Bring cake", None)],
        questions: vec![line("Who pays?", Some(3_700))],
    };
    store.save_notes(call, &(), &text).unwrap();
    let second = SECOND as u64;
    store.add_gap(call, &Gap { source: Some(teams), gap: 70 * second..80 * second }).unwrap();
    store.add_gap(call, &Gap { source: None, gap: 10 * second..61 * second }).unwrap();
    let vault = folder.join("vault");
    fs::create_dir(vault).unwrap();
    (store, call)
}

#[test]
fn a_call_becomes_a_readable_file() {
    let folder = tempfile::tempdir().unwrap();
    let (store, call) = example(folder.path());
    let path = store.write_markdown(call, &folder.path().join("vault"), || true).unwrap().unwrap();
    let name = path.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("20") && name.ends_with(" Budget Q1 Q2.md"), "{name}");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("---\nsteno: ") && text.contains("\n---\n\n# Budget: Q1/Q2\n"), "{text}");
    let body = "\n\nThey need more.\n\n## To-dos\n\n- Find out how much (Anna) (1:05)\n- Bring cake\n\n\
        ## Open questions\n\n- Who pays? (1:01:40)\n\n## Transcript\n\n\
        **Anna** (0:00): We need more.\n\n*Nothing was recorded between 0:10 and 1:01.*\n\n\
        **Speaker 1 (Teams)** (1:05): How much?\n\n*No sound from Teams between 1:10 and 1:20.*\n";
    assert!(text.ends_with(body), "{text}");
}

#[test]
fn the_file_only_changes_when_the_call_does() {
    let folder = tempfile::tempdir().unwrap();
    let (store, call) = example(folder.path());
    let vault = folder.path().join("vault");
    let path = store.write_markdown(call, &vault, || true).unwrap().unwrap();
    let written = fs::metadata(&path).unwrap().modified().unwrap();
    thread::sleep(Duration::from_millis(20));
    assert_eq!(store.write_markdown(call, &vault, || true).unwrap().unwrap(), path);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), written);

    // A new title changes the text and not the name, so links to it keep working.
    store.rename_call(call, "Costs").unwrap();
    assert_eq!(store.write_markdown(call, &vault, || true).unwrap().unwrap(), path);
    assert!(fs::read_to_string(&path).unwrap().contains("# Costs"));
    assert_eq!(files(&vault).len(), 1);
}

#[test]
fn a_file_that_steno_did_not_write_stays() {
    let folder = tempfile::tempdir().unwrap();
    let (store, call) = example(folder.path());
    let vault = folder.path().join("vault");
    // The owner changes Steno's file, and it becomes theirs.
    let path = store.write_markdown(call, &vault, || true).unwrap().unwrap();
    let changed = fs::read_to_string(&path).unwrap() + "\nMy own thoughts\n";
    fs::write(&path, &changed).unwrap();
    // The owner turned it off while the folder took its time.
    assert_eq!(store.write_markdown(call, &vault, || false).unwrap(), None);
    let second = store.write_markdown(call, &vault, || true).unwrap().unwrap();
    assert_ne!(second, path);
    assert_eq!(fs::read_to_string(&path).unwrap(), changed);
    // Later changes go to the second one.
    store.rename_call(call, "Costs").unwrap();
    assert_eq!(store.write_markdown(call, &vault, || true).unwrap().unwrap(), second);
    assert_eq!(files(&vault).len(), 2);

    // The file of another Call with the same title and time isn't this one's either.
    store.stop_call(call, day(0)).unwrap();
    let twin = store.start_call("Costs", day(0)).unwrap();
    store.stop_call(twin, day(0)).unwrap();
    let last = store.start_call("Costs", day(0)).unwrap();
    let paths = [twin, last].map(|call| store.write_markdown(call, &vault, || true).unwrap().unwrap());
    assert_ne!(paths[0], paths[1]);
    assert_eq!(files(&vault).len(), 4);
}

/// Every connection that opens looks for files that nobody finished. One that is being written isn't one of those.
#[test]
fn a_file_is_written_while_other_connections_open() {
    let folder = tempfile::tempdir().unwrap();
    let (store, call) = example(folder.path());
    let vault = folder.path().join("vault");
    let is_over = AtomicBool::new(false);
    std::thread::scope(|threads| {
        for _ in 0..3 {
            threads.spawn(|| {
                while !is_over.load(Ordering::Relaxed) {
                    Store::open(&folder.path().join("store"), &Keys(folder.path().join("keys"))).unwrap();
                }
            });
        }
        for number in 0..200 {
            store.rename_call(call, &format!("Plan {number}")).unwrap();
            let written = store.write_markdown(call, &vault, || true);
            is_over.store(written.is_err() || number == 199, Ordering::Relaxed);
            let text = fs::read_to_string(written.unwrap().unwrap()).unwrap();
            assert!(text.contains(&format!("# Plan {number}\n")));
        }
    });
    assert_eq!(files(&vault).len(), 1);
}

/// The Call can be deleted, or the folder be another one, while its file is written.
#[test]
fn a_file_that_nobody_wants_any_more_gets_no_name() {
    let folder = tempfile::tempdir().unwrap();
    let (store, call) = example(folder.path());
    let vault = folder.path().join("vault");
    let asks = Cell::new(0);
    let is_wanted = || {
        asks.set(asks.get() + 1);
        // The last question comes when only the name is missing.
        files(&vault).values().all(|text| text.is_empty())
    };
    assert_eq!(store.write_markdown(call, &vault, is_wanted).unwrap(), None);
    assert!(asks.get() > 1 && files(&vault).is_empty());
}

fn board(store: &Store, call: CallId, name: &str, words: &str) {
    let content = format!("{{\n  \"elements\": [{{ \"text\": \"{words}\" }}],\n  \"files\": {{}}\n}}").into_bytes();
    store.save_draft(call, &Artifact { name: name.into(), content }, &(), false).unwrap();
}

/// A whiteboard is a copy as well. Nothing comes back from it.
#[test]
fn a_whiteboard_goes_beside_its_call_and_is_never_touched_again_once_somebody_changed_it() {
    let folder = tempfile::tempdir().unwrap();
    let (mut store, call) = example(folder.path());
    let vault = folder.path().join("vault");
    let there = || files(&vault).into_iter().map(|(path, text)| (path, String::from_utf8(text).unwrap()));
    let texts = || there().map(|(_, text)| text).collect::<Vec<_>>();
    board(&store, call, "the plan.excalidraw", "one");
    board(&store, call, "a mail.md", "no copy of this");
    store.write_boards(call, &vault, || true).unwrap();
    let (path, text) = there().next().unwrap();
    assert!(path.to_str().unwrap().ends_with(" the plan.excalidraw") && text.contains("one"), "{path:?}");
    let file: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(file["elements"][0]["text"], "one");
    // The next version takes its place.
    board(&store, call, "the plan.excalidraw", "two");
    store.write_boards(call, &vault, || false).unwrap();
    assert!(texts()[0].contains("one"), "nobody wants it any more");
    store.write_boards(call, &vault, || true).unwrap();
    assert!(texts().len() == 1 && texts()[0].contains("two"));

    // Somebody writes in it, and has half of it on the disk for a moment.
    for theirs in [text.replace("one", "theirs"), text[..text.len() / 2].into(), String::new()] {
        fs::write(&path, &theirs).unwrap();
        for words in ["three", "four"] {
            board(&store, call, "the plan.excalidraw", words);
            store.write_boards(call, &vault, || true).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), theirs);
            assert!(texts().len() == 2 && texts().iter().any(|text| text.contains(words)));
        }
    }
    // Its image is somewhere else in the store, and in the file it is back in its place. A damaged board has no file, and the
    // others still get theirs.
    let whole = "{\n  \"elements\": [{ \"fileId\": \"photo\" }, { \"fileId\": \"lost\" }],\n  \"files\": {}\n}";
    for (name, content) in [("an image.excalidraw", whole), ("0 damaged.excalidraw", "{ \"elements\": [")] {
        let artifact = Artifact { name: name.into(), content: content.into() };
        store.save_draft(call, &artifact, &(), false).unwrap();
    }
    store.save_image(call, "photo", "{\"id\":\"photo\",\"dataURL\":\"data:image/png;base64,iVBOR\"}").unwrap();
    store.write_boards(call, &vault, || true).unwrap();
    let (path, text) = there().find(|(path, _)| path.to_str().unwrap().ends_with(" an image.excalidraw")).unwrap();
    let file: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(file["files"]["photo"]["dataURL"], "data:image/png;base64,iVBOR");
    assert!(texts().len() == 3 && file["files"].as_object().unwrap().len() == 1);
    fs::remove_file(path).unwrap();
    store.delete_artifact(call, "an image.excalidraw").unwrap();
    // One from before there was a drawing board gets its file when it changes.
    let old = Artifact { name: "old.canvas".into(), content: b"{\n  \"nodes\": []\n}".into() };
    store.save_draft(call, &old, &(), false).unwrap();
    store.write_boards(call, &vault, || true).unwrap();
    assert_eq!(texts().len(), 2);
    board(&store, call, "old.canvas", "five");
    store.write_boards(call, &vault, || true).unwrap();
    assert!(there().any(|(path, text)| path.to_str().unwrap().ends_with(" old.excalidraw") && text.contains("five")));
    // Deleting the Call leaves the copies, as with its Markdown file.
    store.stop_call(call, day(0)).unwrap();
    store.complete_call(call).unwrap();
    store.delete_call(call).unwrap();
    assert_eq!(texts().len(), 3);
}
