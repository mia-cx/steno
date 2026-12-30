//! Made-up models that hear a recording the way the app's own do, and a disk that is full when a test says so.
#![allow(dead_code, reason = "each file of tests uses its own part")]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use steno_phone::{Heard, KeyError, KeyStore, Line, Recording, Result, Steno, Step, Token};

#[derive(Default)]
pub struct Keys(Mutex<HashMap<String, Vec<u8>>>);

impl KeyStore for Keys {
    fn read(&self, name: String) -> std::result::Result<Vec<u8>, KeyError> {
        self.0.lock().unwrap().get(&name).cloned().ok_or(KeyError::Missing)
    }

    fn write(&self, name: String, key: Vec<u8>) -> std::result::Result<(), KeyError> {
        self.0.lock().unwrap().insert(name, key);
        Ok(())
    }
}

pub struct Phone {
    pub folder: tempfile::TempDir,
    pub keys: Arc<Keys>,
}

impl Phone {
    pub fn new() -> Self {
        Self { folder: tempfile::tempdir().unwrap(), keys: Arc::default() }
    }

    pub fn open(&self) -> Arc<Steno> {
        self.try_open().unwrap()
    }

    pub fn try_open(&self) -> Result<Arc<Steno>> {
        Steno::open(self.folder.path().to_str().unwrap().into(), self.keys.clone())
    }
}

/// What people say at which moment, and who talks from when to when. In seconds.
#[derive(Clone, Default)]
pub struct Room {
    pub words: Vec<(&'static str, f64, f64)>,
    pub talking: Vec<(usize, f64, f64)>,
}

pub const RATE: f64 = 16_000.0;
/// Small enough to survive the 16 bits of a recording.
const CODES: u64 = 32_000;

pub fn at(seconds: f64) -> u64 {
    (seconds * RATE).round() as u64
}

/// Sound that says which moment it is: every two samples hold the low and the high part of their own place.
pub fn sound(from: f64, to: f64) -> Vec<f32> {
    let code = |place: u64| {
        if place.is_multiple_of(2) { (place / 2 % CODES) as f32 } else { -((place / 2 / CODES + 1) as f32) }
    };
    (at(from)..at(to)).map(|place| code(place) / 32_767.0).collect()
}

/// The moment of the first of these samples.
fn moment(samples: &[f32]) -> u64 {
    let code = |place: usize| (samples[place] * 32_767.0).round() as i64;
    let skipped = usize::from(code(0) < 0);
    2 * (code(skipped) as u64 + CODES * (-code(skipped + 1) - 1) as u64) - skipped as u64
}

/// Models that hear the room, and know nothing about the recording besides the sound they get.
pub struct Models {
    room: Room,
    pub lines: Vec<Line>,
    pub pending: String,
    /// When the words model started afresh, how much it heard since, and the moment until which it gave words.
    began: u64,
    heard: u64,
    given: u64,
    pub restarts: usize,
    late_levels: Vec<f32>,
    pub disk: Disk,
}

impl Models {
    pub fn new(room: &Room) -> Self {
        Self {
            room: room.clone(),
            lines: Vec::new(),
            pending: String::new(),
            began: 0,
            heard: 0,
            given: 0,
            restarts: 0,
            late_levels: Vec::new(),
            disk: Disk::default(),
        }
    }

    pub fn take(&mut self, heard: Heard) {
        for line in heard.lines {
            let place = line.number as usize;
            self.lines.resize(self.lines.len().max(place + 1), line.clone());
            self.lines[place] = line;
        }
        self.pending = heard.pending.unwrap_or(std::mem::take(&mut self.pending));
    }

    /// Does what the recording says, until it has to wait or is done.
    pub fn hear(&mut self, recording: &Recording, most_steps: usize) -> bool {
        self.try_to_hear(recording, most_steps).unwrap()
    }

    pub fn try_to_hear(&mut self, recording: &Recording, most_steps: usize) -> Result<bool> {
        for _ in 0..most_steps {
            match self.disk.write("next step", || recording.next_step())? {
                Step::Words { samples, is_first, is_last } => {
                    if is_first {
                        (self.began, self.heard) = (if samples.is_empty() { 0 } else { moment(&samples) }, 0);
                        self.given = self.began;
                        self.restarts += 1;
                    }
                    self.heard += samples.len() as u64;
                    // The last two seconds can still change, until nothing follows.
                    let known = if is_last { self.heard } else { self.heard.saturating_sub(at(2.0)) };
                    let until = self.began + known;
                    let new = self.room.words.iter().filter(|(_, start, _)| (self.given..until).contains(&at(*start)));
                    let token = |(text, start, end): &(&str, f64, f64)| Token {
                        text: (*text).into(),
                        start: at(*start) - self.began,
                        end: at(*end) - self.began,
                    };
                    let tokens = new.map(token).collect();
                    self.given = until.max(self.given);
                    let heard = self.disk.write("words", || recording.hear_words(tokens, known))?;
                    self.take(heard);
                }
                Step::Speakers { samples, is_first, is_last } => {
                    let first = if samples.is_empty() { 0 } else { moment(&samples) };
                    let mut levels = vec![0.05; samples.len() / 160 * 8];
                    for (frame, levels) in levels.chunks_mut(8).enumerate() {
                        let now = first + frame as u64 * 160;
                        for (who, start, end) in &self.room.talking {
                            if (at(*start)..at(*end)).contains(&now) {
                                levels[*who] = 0.9;
                            }
                        }
                    }
                    // Like the real one it is three seconds behind, until nothing follows.
                    if is_first {
                        self.late_levels.clear();
                    }
                    self.late_levels.extend(levels);
                    let late = if is_last { 0 } else { 3 * 100 * 8 };
                    let ready = self.late_levels.len().saturating_sub(late);
                    let levels = self.late_levels.drain(..ready).collect();
                    let heard = self.disk.write("speakers", || recording.hear_speakers(levels))?;
                    self.take(heard);
                }
                Step::Voice { samples, .. } => {
                    assert_eq!(samples.len() % 4096, 0);
                    let talks = |piece: &[f32]| {
                        let (start, mut words) = (moment(piece), self.room.words.iter());
                        if words.any(|(_, from, to)| at(*from) < start + 4096 && at(*to) > start) { 0.9 } else { 0.1 }
                    };
                    recording.hear_voice(samples.chunks(4096).map(talks).collect());
                }
                Step::Wait => return Ok(false),
                Step::Done { heard } => {
                    self.take(heard);
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn texts(&self) -> Vec<(u32, &str)> {
        self.lines.iter().map(|line| (line.speaker, line.raw.as_str())).collect()
    }
}

/// Counts the writes. It gets full at one of them, and stays that way during the next, so trying again fails once too.
#[derive(Default)]
pub struct Disk {
    pub writes: usize,
    pub full_at: Option<usize>,
    /// What didn't work because of that.
    pub failed: Vec<&'static str>,
    /// It got full during something that writes nothing, so everything after that goes as always.
    pub is_harmless: bool,
}

impl Disk {
    pub fn write<T>(&mut self, name: &'static str, work: impl FnOnce() -> Result<T>) -> Result<T> {
        self.writes += 1;
        let is_first = self.full_at == Some(self.writes);
        let is_second = !self.failed.is_empty() && self.full_at.is_some_and(|full_at| self.writes == full_at + 1);
        if !is_first && !is_second {
            return work();
        }
        allow_files_of(0);
        let result = work();
        allow_files_of(ALL);
        self.is_harmless |= is_first && result.is_ok();
        if result.is_err() {
            self.failed.push(name);
        }
        result
    }
}

/// As large as files want to be.
pub const ALL: u64 = libc::RLIM_INFINITY;

/// Files can't get larger than this. With 0 bytes the system refuses everything that this process writes to a file, and nothing that it writes elsewhere. It
/// is the nearest thing to a full disk on a Mac, and it works for exactly as long as a test wants.
pub fn allow_files_of(bytes: u64) {
    // SAFETY: both only change settings of this process, and get valid values.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
        limit.rlim_cur = bytes.min(limit.rlim_max);
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
    }
}
