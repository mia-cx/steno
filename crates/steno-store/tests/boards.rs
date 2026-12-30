//! Whiteboards that somebody also changes as files.

mod common;

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use common::{Keys, day};
use steno_store::{CallId, Exchange, Store};

const NAME: &str = "servers.canvas";

fn open(folder: &Path) -> (Store, CallId, PathBuf) {
    let store = Store::open(&folder.join("store"), &Keys(folder.join("keys"))).unwrap();
    let call = store.start_call("Plan", day(0)).unwrap();
    let vault = folder.join("vault");
    fs::create_dir(&vault).unwrap();
    (store, call, vault)
}

/// A file is a whiteboard when it begins and ends like one.
fn is_board(text: &str) -> bool {
    text.starts_with('{') && text.ends_with('}')
}

fn exchange(store: &Store, call: CallId, content: Option<&str>, vault: &Path) -> Exchange {
    store.exchange_board(call, NAME, content, vault, is_board, || true).unwrap()
}

fn files(vault: &Path) -> Vec<String> {
    let mut names: Vec<_> =
        fs::read_dir(vault).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn a_change_in_the_file_is_read_before_the_file_is_written() {
    let folder = tempfile::tempdir().unwrap();
    let (store, call, vault) = open(folder.path());
    assert_eq!(exchange(&store, call, None, &vault), Exchange::Same);
    assert!(files(&vault).is_empty() && store.board_files(call).unwrap().is_empty());
    // Somebody else's file with this name stays.
    assert_eq!(exchange(&store, call, Some("{1}"), &vault), Exchange::Same);
    let path = vault.join(&files(&vault)[0]);
    assert!(path.file_name().unwrap().to_str().unwrap().ends_with(" servers.canvas"));
    let other = store.start_call("Plan", day(0));
    assert!(other.is_err(), "one Call at a time");
    assert_eq!(exchange(&store, call, Some("{1}"), &vault), Exchange::Same);

    fs::write(&path, "{mine}").unwrap();
    let changed = || Exchange::Changed { before: "{1}".into(), now: "{mine}".into() };
    for content in [Some("{2}"), None, Some("{3}")] {
        assert_eq!(exchange(&store, call, content, &vault), changed());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{mine}");
    }
    store.took_board(call, NAME, "{mine}").unwrap();
    assert_eq!(exchange(&store, call, Some("{mine and 3}"), &vault), Exchange::Same);
    assert_eq!(fs::read_to_string(&path).unwrap(), "{mine and 3}");

    // Half of a file is no change, and nobody writes over it.
    fs::write(&path, "{mine and").unwrap();
    assert_eq!(exchange(&store, call, Some("{4}"), &vault), Exchange::Unreadable);
    assert_eq!(fs::read_to_string(&path).unwrap(), "{mine and");
    fs::write(&path, "{mine and 3}").unwrap();

    // The folder was turned off, and later the file was thrown away.
    let unwanted = store.exchange_board(call, NAME, Some("{4}"), &vault, is_board, || false).unwrap();
    assert_eq!((unwanted, fs::read_to_string(&path).unwrap().as_str()), (Exchange::Unwanted, "{mine and 3}"));
    fs::remove_file(&path).unwrap();
    assert_eq!(exchange(&store, call, None, &vault), Exchange::Same);
    assert_eq!(exchange(&store, call, Some("{4}"), &vault), Exchange::Same);
    assert_eq!((files(&vault).len(), fs::read_to_string(&path).unwrap().as_str()), (1, "{4}"));
}

#[test]
fn a_file_of_somebody_else_stays() {
    let folder = tempfile::tempdir().unwrap();
    let (store, call, vault) = open(folder.path());
    exchange(&store, call, Some("{1}"), &vault);
    let name = files(&vault).remove(0);
    let elsewhere = folder.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::write(elsewhere.join(&name), "{theirs}").unwrap();
    // It has the name that this one would get, and it isn't a change to it.
    let second = "a.canvas";
    fs::write(elsewhere.join(name.replace("servers", "a")), "{theirs}").unwrap();
    store.exchange_board(call, second, Some("{a}"), &elsewhere, is_board, || true).unwrap();
    assert_eq!(files(&elsewhere).len(), 3);
    assert_eq!(store.board_files(call).unwrap(), [second, NAME]);
    let theirs = fs::read_to_string(elsewhere.join(name.replace("servers", "a"))).unwrap();
    assert_eq!(theirs, "{theirs}");
}

/// Somebody writes the file at any moment, also while Steno does, and in both ways that programs write.
#[test]
fn nothing_that_somebody_wrote_is_lost_however_close_it_is() {
    const CHANGES: usize = 150;
    let folder = tempfile::tempdir().unwrap();
    let (store, call, vault) = open(folder.path());
    exchange(&store, call, Some("{0}"), &vault);
    let path = vault.join(&files(&vault)[0]);
    let beside = folder.path().join("beside");
    let writer = thread::spawn(move || {
        for number in 1..=CHANGES {
            let text = format!("{{theirs {number}}}");
            if number % 2 == 0 {
                fs::write(&path, text).unwrap();
            } else {
                fs::write(&beside, text).unwrap();
                fs::rename(&beside, &path).unwrap();
            }
            // Mostly at once again, and every third time long enough for Steno to get a turn.
            let pause = (number as u64 * 7_919) % if number % 3 == 0 { 70_000 } else { 4_000 };
            thread::sleep(Duration::from_micros(pause));
        }
    });
    let (mut last, mut written) = (0, 0);
    let mut look = |number: usize| match exchange(&store, call, Some(&format!("{{ours {number}}}")), &vault) {
        Exchange::Changed { now, .. } => {
            store.took_board(call, NAME, &now).unwrap();
            last = now.trim_matches(['{', '}']).strip_prefix("theirs ").unwrap().parse().unwrap();
            last
        }
        Exchange::Same => {
            written += 1;
            last
        }
        _ => last,
    };
    let mut number = 0;
    while !writer.is_finished() {
        number += 1;
        look(number);
    }
    writer.join().unwrap();
    for _ in 0..5 {
        number += 1;
        look(number);
    }
    assert_eq!(look(number), CHANGES, "the last change of somebody else is gone");
    assert!(written > 15, "{written}");
    assert_eq!(files(&vault).len(), 1, "{:?}", files(&vault));
}
