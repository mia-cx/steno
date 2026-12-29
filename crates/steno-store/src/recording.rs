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
    io::{self, Read, Seek, SeekFrom, Write},
};

use chacha20poly1305::{
    XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use rusqlite::{OptionalExtension, params};
use steno_core::{SAMPLE_RATE, transcript::SourceId};

use crate::{
    CallId, DictationId, Error, Result, Store,
    key::{Id, random},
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
    fn end(&self) -> u64 {
        self.start + self.samples.len() as u64
    }
}

impl Store {
    /// Starts the recording, or goes on at the end of the one that is there. A last piece that was only half written is
    /// dropped. Have one of these at a time for each recording.
    pub fn record(&self, audio: Audio) -> Result<Recorder> {
        let id = match self.recording_id(audio)? {
            Some(id) => id,
            None => {
                let id: Id = random();
                let (dictation, call, source) = columns(audio);
                let sql = "INSERT INTO recordings (id, dictation, call, source) VALUES (?1, ?2, ?3, ?4)";
                self.db.execute(sql, params![id, dictation, call, source])?;
                id
            }
        };
        let path = self.recording_path(&id);
        let file = File::options().read(true).write(true).create(true).truncate(false).open(path)?;
        let (pieces, end) = self.pieces(file, &id, audio)?;
        pieces.file.set_len(pieces.count * SIZE as u64)?;
        Ok(Recorder { pieces, end, waiting: Vec::with_capacity(LONGEST) })
    }

    /// Reads a recording, also while it still grows. `None` when there is none, or when it was cleared.
    pub fn listen(&self, audio: Audio) -> Result<Option<Listener>> {
        let Some(id) = self.recording_id(audio)? else { return Ok(None) };
        let file = match File::open(self.recording_path(&id)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            file => file?,
        };
        let (pieces, end) = self.pieces(file, &id, audio)?;
        Ok(Some(Listener { pieces, end }))
    }

    fn recording_id(&self, audio: Audio) -> Result<Option<Id>> {
        let (dictation, call, source) = columns(audio);
        let query = "SELECT id FROM recordings WHERE dictation = ?1 OR (call = ?2 AND source = ?3)";
        Ok(self.db.query_row(query, params![dictation, call, source], |row| row.get(0)).optional()?)
    }

    /// The whole pieces in a file, and the moment where they end.
    fn pieces(&self, file: File, id: &Id, audio: Audio) -> Result<(Pieces, u64)> {
        let source = columns(audio).2.unwrap_or_default();
        let count = file.metadata()?.len() / SIZE as u64;
        let mut pieces = Pieces { file, cipher: self.key.recording_cipher(id), source, count };
        // After a power cut the last piece can have its full size without its content. Each piece is on the disk before the
        // next one starts, so that can't happen to any other.
        for dropped in 0..=1 {
            let Some(last) = count.checked_sub(dropped + 1) else { break };
            match pieces.read(last) {
                Ok(piece) => {
                    pieces.count = last + 1;
                    return Ok((pieces, piece.end()));
                }
                Err(Error::Damaged) => {}
                Err(error) => return Err(error),
            }
        }
        if count > 1 {
            return Err(Error::Damaged);
        }
        pieces.count = 0;
        Ok((pieces, 0))
    }
}

fn columns(audio: Audio) -> (Option<i64>, Option<i64>, Option<u32>) {
    match audio {
        Audio::Dictation(id) => (Some(id.0), None, None),
        Audio::Call(call, source) => (None, Some(call.0), Some(source.0)),
    }
}

/// Writes one recording. It doesn't need the [`Store`] any more, so it can live on its own thread.
pub struct Recorder {
    pieces: Pieces,
    /// Where the pieces on the disk end.
    end: u64,
    /// Sound that doesn't fill a piece yet.
    waiting: Vec<f32>,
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
        if moment > self.end {
            self.pieces.append(&Piece { start: moment, samples: Vec::new() })?;
            self.end = moment;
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
        self.end
    }

    fn write(&mut self, count: usize) -> Result<()> {
        let piece = Piece { start: self.end, samples: self.waiting[..count].to_vec() };
        self.pieces.append(&piece)?;
        self.end = piece.end();
        self.waiting.drain(..count);
        Ok(())
    }
}

/// Reads one recording, as it was when this was made.
pub struct Listener {
    pieces: Pieces,
    end: u64,
}

impl Listener {
    /// Where the recording ends, gaps included.
    pub fn end(&self) -> u64 {
        self.end
    }

    /// Everything from this moment on. A damaged piece gives an error, and those after it still come.
    pub fn pieces_from(&mut self, moment: u64) -> impl Iterator<Item = Result<Piece>> {
        // From the end, because that is where a Call goes on after a crash.
        let count = self.pieces.count;
        let starts_before = |index: &u64| self.pieces.read(*index).is_ok_and(|piece| piece.start <= moment);
        let first = (0..count).rev().find(starts_before).unwrap_or(0);
        (first..count).map(|index| self.pieces.read(index)).filter_map(move |piece| match piece {
            Ok(mut piece) => {
                let before = moment.saturating_sub(piece.start).min(piece.samples.len() as u64);
                piece.samples.drain(..before as usize);
                piece.start += before;
                (!piece.samples.is_empty()).then_some(Ok(piece))
            }
            damaged => Some(damaged),
        })
    }
}

struct Pieces {
    file: File,
    cipher: XChaCha20Poly1305,
    source: u32,
    count: u64,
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

    /// Writes at the same place again after it failed, so half a piece never stays in the middle.
    fn append(&mut self, piece: &Piece) -> Result<()> {
        let nonce: [u8; NONCE] = random();
        let aad = &self.place(self.count);
        let sealed = self.cipher.encrypt(&nonce.into(), Payload { msg: &encode(piece), aad });
        let mut stored = nonce.to_vec();
        stored.extend(sealed.expect("a second of sound is far below what the cipher can take"));
        self.file.seek(SeekFrom::Start(self.count * SIZE as u64))?;
        self.file.write_all(&stored)?;
        self.file.sync_data()?;
        self.count += 1;
        Ok(())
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
    let samples = plain[HEAD..].chunks_exact(2).take(count);
    let samples = samples.map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) * factor).collect();
    Piece { start, samples }
}
