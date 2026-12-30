//! Recordings: files that only grow, one per Source.
//!
//! A file is a row of pieces of the same size, so a damaged one never hides those after it. Each holds up to a second:
//!
//! | Bytes | |
//! | --- | --- |
//! | 24 | a random nonce |
//! | 8 | the moment it starts, encrypted from here on |
//! | 4 | how many samples it holds. The rest is filled up with zeros |
//! | 4 | its volume factor, `f32` |
//! | 32,000 | samples of 16 bits |
//! | 16 | what proves that nobody changed it |
//!
//! The Source and the place in the file aren't stored, but a piece only opens with the right ones. A gap is a piece without
//! sound that starts where the gap ends. All numbers are little-endian.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    ops::Range,
    sync::{Arc, PoisonError},
};

use chacha20poly1305::{
    XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use steno_core::{SAMPLE_RATE, transcript::SourceId};

use crate::{
    CallId, DictationId, Error, Result, Store, connect,
    folder::{self, RecordingLock},
    found,
    key::{Id, random},
    missing,
};

/// How many samples fit in a piece.
const LONGEST: usize = SAMPLE_RATE as usize;
const NONCE: usize = 24;
const HEAD: usize = 16;
const PROOF: usize = 16;
const SIZE: usize = NONCE + HEAD + LONGEST * 2 + PROOF;

/// What a recording belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audio {
    Dictation(DictationId),
    Call(CallId, SourceId),
}

/// Sound without a gap in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// The moment it starts. After the end of the piece before it, there is a gap between them.
    pub start: u64,
    pub samples: Vec<f32>,
}

impl Piece {
    /// What it holds from this moment on.
    fn after(mut self, moment: u64) -> Option<Self> {
        let before = moment.saturating_sub(self.start).min(self.samples.len() as u64);
        self.samples.drain(..before as usize);
        self.start += before;
        (!self.samples.is_empty()).then_some(self)
    }

    pub(crate) fn end(&self) -> u64 {
        self.start + self.samples.len() as u64
    }
}

/// A recording as the database knows it.
pub(crate) struct Saved {
    pub audio: Audio,
    pub id: Id,
    /// How many pieces are surely on the disk, and the moment where they end.
    pub count: u64,
    pub end: u64,
}

impl Saved {
    /// In bytes. After this, a file can hold a piece that wasn't finished.
    pub fn size(&self) -> u64 {
        self.count * SIZE as u64
    }
}

impl Store {
    /// Starts the recording, or goes on at the end of the one that is there. It has one recorder at a time, and a second one
    /// gets [`Error::InUse`]. What a crash left after the last saved piece is
    /// dropped. But when something saved is missing, this gives [`Error::Missing`] or [`Error::Damaged`] and changes
    /// nothing.
    pub fn record(&self, audio: Audio) -> Result<Recorder> {
        let lock = self.lock_recording()?;
        // The file is there before anybody can see the row.
        let step = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let saved = match find_saved(&step, audio)? {
            Some(saved) => saved,
            None => {
                let id: Id = random();
                let (dictation, call, source) = columns(audio);
                let sql = "INSERT INTO recordings (id, dictation, call, source) VALUES (?1, ?2, ?3, ?4)";
                step.execute(sql, params![id, dictation, call, source])?;
                Saved { audio, id, count: 0, end: 0 }
            }
        };
        let place = Place::take(lock, saved.id)?;
        let path = self.recording_path(&saved.id);
        let is_new = saved.count == 0;
        let file =
            File::options().read(true).write(true).create(is_new).truncate(is_new).open(path).map_err(missing)?;
        if is_new {
            file.sync_all()?;
            folder::sync_folder(&folder::recordings(&self.folder))?;
        }
        let pieces = self.pieces(file, &saved)?;
        pieces.file.set_len(saved.size())?;
        step.commit()?;
        let db = connect(&folder::database(&self.folder), &self.key)?;
        Ok(Recorder { pieces, db, saved, waiting: Vec::with_capacity(LONGEST), _place: place })
    }

    /// Reads a recording, also while it still grows. `None` when there never was one, or when it was cleared.
    pub fn listen(&self, audio: Audio) -> Result<Option<Listener>> {
        let Some(saved) = find_saved(&self.db, audio)? else { return Ok(None) };
        let file = File::open(self.recording_path(&saved.id)).map_err(missing)?;
        Ok(Some(Listener { pieces: self.pieces(file, &saved)?, saved }))
    }

    /// Reads every saved piece of a recording, and gives its file when all of them are good.
    pub(crate) fn check_recording(&self, saved: &Saved) -> Result<File> {
        let file = File::open(self.recording_path(&saved.id)).map_err(missing)?;
        let mut pieces = self.pieces(file, saved)?;
        let mut end = 0;
        for index in 0..saved.count {
            end = pieces.read(index)?.end();
        }
        if end == saved.end { Ok(pieces.file) } else { Err(Error::Damaged) }
    }

    fn pieces(&self, file: File, saved: &Saved) -> Result<Pieces> {
        if file.metadata()?.len() < saved.size() {
            return Err(Error::Damaged);
        }
        let source = columns(saved.audio).2.unwrap_or_default();
        Ok(Pieces { file, cipher: self.key.recording_cipher(&saved.id), source })
    }
}

fn find_saved(db: &Connection, audio: Audio) -> Result<Option<Saved>> {
    let (dictation, call, source) = columns(audio);
    let query = "SELECT id, pieces, saved_until FROM recordings WHERE dictation = ?1 OR (call = ?2 AND source = ?3)";
    let row = db.query_row(query, params![dictation, call, source], |row| {
        Ok(Saved { audio, id: row.get(0)?, count: row.get(1)?, end: row.get(2)? })
    });
    Ok(row.optional()?)
}

/// All recordings, except those that an export left out before this store was imported from it.
pub(crate) fn all_saved(db: &Connection) -> Result<Vec<Saved>> {
    let mut query =
        db.prepare("SELECT id, pieces, saved_until, dictation, call, source FROM recordings WHERE NOT is_left_out")?;
    let rows = query.query_map([], |row| {
        let audio = match row.get(3)? {
            Some(dictation) => Audio::Dictation(DictationId(dictation)),
            None => Audio::Call(CallId(row.get(4)?), SourceId(row.get(5)?)),
        };
        Ok(Saved { audio, id: row.get(0)?, count: row.get(1)?, end: row.get(2)? })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn columns(audio: Audio) -> (Option<i64>, Option<i64>, Option<u32>) {
    match audio {
        Audio::Dictation(id) => (Some(id.0), None, None),
        Audio::Call(call, source) => (None, Some(call.0), Some(source.0)),
    }
}

/// The right to write one recording, until this is dropped.
struct Place {
    lock: Arc<RecordingLock>,
    id: Id,
}

impl Place {
    fn take(lock: Arc<RecordingLock>, id: Id) -> Result<Self> {
        let is_free = lock.taken.lock().unwrap_or_else(PoisonError::into_inner).insert(id);
        if is_free { Ok(Self { lock, id }) } else { Err(Error::InUse) }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.lock.taken.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.id);
    }
}

/// Writes one recording. It doesn't need the [`Store`] any more, so it can live on its own thread.
pub struct Recorder {
    pieces: Pieces,
    db: Connection,
    saved: Saved,
    /// Sound that doesn't fill a piece yet.
    waiting: Vec<f32>,
    _place: Place,
}

impl Recorder {
    /// Adds sound at the end. It is written for each full second, so a crash costs at most the last one.
    ///
    /// After an error, such as a full disk, everything on the disk is still good and nothing is lost: the sound stays in
    /// memory, and the next call tries again.
    pub fn append(&mut self, samples: &[f32]) -> Result<()> {
        self.waiting.extend_from_slice(samples);
        while self.waiting.len() >= LONGEST {
            self.write(LONGEST)?;
        }
        Ok(())
    }

    /// Leaves a gap until this moment, where the next sound will start. It does nothing when that moment has passed.
    pub fn skip_to(&mut self, moment: u64) -> Result<()> {
        self.finish()?;
        if moment > self.saved.end {
            self.save(&Piece { start: moment, samples: Vec::new() })?;
        }
        Ok(())
    }

    /// Writes what is left, less than a second. Without this it is lost.
    pub fn finish(&mut self) -> Result<()> {
        self.append(&[])?;
        if self.waiting.is_empty() { Ok(()) } else { self.write(self.waiting.len()) }
    }

    /// Where the sound that is safe on the disk ends.
    pub fn saved_until(&self) -> u64 {
        self.saved.end
    }

    fn write(&mut self, count: usize) -> Result<()> {
        self.save(&Piece { start: self.saved.end, samples: self.waiting[..count].to_vec() })?;
        self.waiting.drain(..count);
        Ok(())
    }

    /// A piece counts once it is on the disk and the database knows that. After an error the next try writes at the same
    /// place again, so half a piece never stays in the middle.
    fn save(&mut self, piece: &Piece) -> Result<()> {
        let count = self.saved.count + 1;
        self.pieces.write(self.saved.count, piece)?;
        let sql = "UPDATE recordings SET pieces = ?2, saved_until = ?3, is_left_out = 0 WHERE id = ?1";
        found(self.db.prepare_cached(sql)?.execute(params![self.saved.id, count, piece.end()])?)?;
        (self.saved.count, self.saved.end) = (count, piece.end());
        Ok(())
    }
}

/// Reads one recording, as it was when this was made.
pub struct Listener {
    pieces: Pieces,
    saved: Saved,
}

impl Listener {
    /// Where the recording ends, gaps included.
    pub fn end(&self) -> u64 {
        self.saved.end
    }

    /// Everything from this moment on. A damaged piece gives an error, and those after it still come.
    pub fn pieces_from(&mut self, moment: u64) -> impl Iterator<Item = Result<Piece>> {
        let pieces = (self.piece_at(moment)..self.saved.count).map(|index| self.pieces.read(index));
        pieces.filter_map(move |piece| piece.map(|piece| piece.after(moment)).transpose())
    }

    /// The same, with the place of what is damaged instead of the error. A damaged piece doesn't say where it was. One alone
    /// follows on the good one before it. Several can have a gap between them, so they are all that lies between good ones.
    pub fn sound_from(&mut self, moment: u64) -> impl Iterator<Item = std::result::Result<Piece, Range<u64>>> {
        let (end, mut known, mut count) = (self.saved.end, 0, 0);
        let pieces = (self.piece_at(moment)..self.saved.count).map(|index| self.pieces.read(index).ok());
        let parts = pieces.map(Some).chain([None]).flat_map(move |piece| {
            let piece = match piece {
                Some(None) => {
                    count += 1;
                    return [None, None];
                }
                piece => piece.flatten(),
            };
            let next = piece.as_ref().map_or(end, |piece| piece.start);
            let next = match std::mem::take(&mut count) {
                0 => known,
                1 => next.min(known + LONGEST as u64),
                _ => next,
            };
            let damaged = known.max(moment)..next;
            known = piece.as_ref().map_or(end, Piece::end);
            [(!damaged.is_empty()).then_some(Err(damaged)), piece.and_then(|piece| piece.after(moment)).map(Ok)]
        });
        parts.flatten()
    }

    /// The last good piece that starts at this moment or before it, or the first one.
    fn piece_at(&mut self, moment: u64) -> u64 {
        // It is in front of `end`, and either `found` or behind `start`.
        let (mut found, mut start, mut end) = (0, 0, self.saved.count);
        while start < end {
            let middle = start.midpoint(end);
            // A damaged piece doesn't say when it starts, so the next good one has to.
            let good = (middle..end).find_map(|index| Some((index, self.pieces.read(index).ok()?.start)));
            match good {
                Some((index, starts_at)) if starts_at <= moment => (found, start) = (index, index + 1),
                _ => end = middle,
            }
        }
        found
    }
}

struct Pieces {
    file: File,
    cipher: XChaCha20Poly1305,
    source: u32,
}

impl Pieces {
    fn read(&mut self, index: u64) -> Result<Piece> {
        let mut stored = vec![0; SIZE];
        self.file.seek(SeekFrom::Start(index * SIZE as u64))?;
        self.file.read_exact(&mut stored)?;
        let (nonce, msg) = stored.split_first_chunk::<NONCE>().ok_or(Error::Damaged)?;
        let aad = &self.place(index);
        let plain = self.cipher.decrypt(nonce.into(), Payload { msg, aad }).map_err(|_| Error::Damaged)?;
        Ok(decode(&plain))
    }

    fn write(&mut self, index: u64, piece: &Piece) -> Result<()> {
        let nonce: [u8; NONCE] = random();
        let aad = &self.place(index);
        let sealed = self.cipher.encrypt(&nonce.into(), Payload { msg: &encode(piece), aad });
        let mut stored = nonce.to_vec();
        stored.extend(sealed.expect("a second of sound is far below what the cipher can take"));
        self.file.seek(SeekFrom::Start(index * SIZE as u64))?;
        self.file.write_all(&stored)?;
        Ok(self.file.sync_data()?)
    }

    fn place(&self, index: u64) -> [u8; 12] {
        let mut place = [0; 12];
        place[..4].copy_from_slice(&self.source.to_le_bytes());
        place[4..].copy_from_slice(&index.to_le_bytes());
        place
    }
}

/// The loudest sample becomes the largest number that fits, so a quiet microphone uses all 16 bits too.
fn encode(piece: &Piece) -> Vec<u8> {
    let finite = piece.samples.iter().map(|sample| sample.abs()).filter(|size| size.is_finite());
    let loudest = finite.fold(0.0, f32::max);
    let factor = loudest / f32::from(i16::MAX);
    let mut plain = Vec::with_capacity(SIZE);
    plain.extend(piece.start.to_le_bytes());
    plain.extend((piece.samples.len() as u32).to_le_bytes());
    plain.extend(factor.to_le_bytes());
    // Silence divides zero by zero, and `as` turns that into 0.
    plain.extend(piece.samples.iter().flat_map(|sample| ((sample / factor).round() as i16).to_le_bytes()));
    plain.resize(HEAD + LONGEST * 2, 0);
    plain
}

fn decode(plain: &[u8]) -> Piece {
    let number = |at: usize| [plain[at], plain[at + 1], plain[at + 2], plain[at + 3]];
    let start = u64::from(u32::from_le_bytes(number(0))) | u64::from(u32::from_le_bytes(number(4))) << 32;
    let count = u32::from_le_bytes(number(8)) as usize;
    let factor = f32::from_le_bytes(number(12));
    let samples = plain[HEAD..].as_chunks().0.iter().take(count);
    let samples = samples.map(|pair| f32::from(i16::from_le_bytes(*pair)) * factor).collect();
    Piece { start, samples }
}
