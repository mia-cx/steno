//! What went wrong, for when the owner asks. No line holds words, or names of apps or windows.
use std::{
    fs::{self, File},
    io::Write,
    path::PathBuf,
};

/// It starts over at this size, and keeps one older file.
const LARGEST: u64 = 1 << 20;

#[derive(Clone)]
pub struct Log(Option<PathBuf>);

impl Log {
    pub fn to(path: PathBuf) -> Self {
        Self(Some(path))
    }

    /// A log that can't be written is no reason to stop anything.
    pub fn write(&self, line: &str) {
        let Some(path) = &self.0 else { return };
        if fs::metadata(path).is_ok_and(|file| file.len() > LARGEST) {
            let _ = fs::rename(path, path.with_extension("old.log"));
        }
        if let Ok(mut file) = File::options().create(true).append(true).open(path) {
            let _ = writeln!(file, "{} {line}", jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S"));
        }
    }
}
