#![allow(dead_code)] // Each test file uses its own part of this.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use steno_core::transcript::{SourceId, SpeakerId, Turn, TurnChange, TurnId, Update};
use steno_store::{Error, KeyStore, NewSource, Result};

pub const SECOND: usize = 16_000;

/// Keeps keys as files in a folder, so that a second process can read them too.
pub struct Keys(pub PathBuf);

impl KeyStore for Keys {
    fn read(&self, name: &str) -> Result<Vec<u8>> {
        fs::read(self.0.join(name)).map_err(|_| Error::KeyMissing)
    }

    fn write(&self, name: &str, key: &[u8]) -> Result<()> {
        fs::create_dir_all(&self.0)?;
        Ok(fs::write(self.0.join(name), key)?)
    }
}

/// Every file below a folder, with its content.
pub fn files(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(self::files(&path));
        } else {
            files.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    files
}

/// The files that hold something, so without those that only say who is busy or who made a folder.
pub fn names(folder: &Path) -> Vec<PathBuf> {
    let holds_something =
        |path: &PathBuf| !path.ends_with("made-by-steno") && path.extension().is_none_or(|end| end != "lock");
    files(folder).into_keys().filter(holds_something).collect()
}

pub fn copy(from: &Path, to: &Path) {
    for (path, content) in files(from) {
        let target = to.join(path.strip_prefix(from).unwrap());
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, content).unwrap();
    }
}

pub fn day(day: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs((20_000 + day) * 24 * 60 * 60)
}

/// A Source that always gives sound.
pub fn steady(name: &str) -> NewSource<'_> {
    NewSource { key: name, name, is_owner: false, is_steady: true }
}

/// What a turn builder gives for one finished turn.
pub fn turn(source: SourceId, number: u32, speaker: u32, second: u64, text: &str) -> Update {
    let (id, speaker) = (TurnId { source, number }, SpeakerId { source, number: speaker });
    let (start, end) = (second * SECOND as u64, (second + 1) * SECOND as u64);
    let started = TurnChange::Started(Turn { id, speaker, start, end, text: text.into() });
    Update { changes: vec![started, TurnChange::Finished(id)], ..Update::default() }
}

/// A tone that doesn't repeat itself exactly.
pub fn tone(count: usize, volume: f32) -> Vec<f32> {
    (0..count).map(|i| (i as f32 * 0.07).sin() * (i as f32 * 0.0011).cos() * volume).collect()
}

/// The files of the recordings of a store.
pub fn recordings(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let is_recording = |path: &PathBuf| path.parent().is_some_and(|parent| parent.ends_with("recordings"));
    files(folder).into_iter().filter(|(path, _)| is_recording(path)).collect()
}
