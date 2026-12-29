#![allow(dead_code)] // Each test file uses its own part of this.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use steno_core::transcript::{SourceId, SpeakerId, Token, Turn, TurnChange, TurnId};
use steno_store::{Error, KeyStore, Result};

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

/// One finished turn, with one token for all of it.
pub fn turn(source: SourceId, number: u32, speaker: u32, second: u64, text: &str) -> (Token, [TurnChange; 2]) {
    let (id, speaker) = (TurnId { source, number }, SpeakerId { source, number: speaker });
    let (start, end) = (second * SECOND as u64, (second + 1) * SECOND as u64);
    let token = Token { text: format!(" {text}"), start, end };
    (token, [TurnChange::Started(Turn { id, speaker, start, end, text: text.into() }), TurnChange::Finished(id)])
}

/// A tone that doesn't repeat itself exactly.
pub fn tone(count: usize, volume: f32) -> Vec<f32> {
    (0..count).map(|i| (i as f32 * 0.07).sin() * (i as f32 * 0.0011).cos() * volume).collect()
}
