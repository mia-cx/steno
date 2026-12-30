//! The sound of one Source: what goes to the disk, and what the models hear.
use std::{collections::VecDeque, ops::Range};
use steno_core::{SAMPLE_RATE, transcript::SourceId};
use steno_mac::{call, microphone::Chunk};
use steno_store::{Audio, CallId, Recorder, Store};

/// Sound that is older than this comes from the disk. The models are only this far behind when they lack memory.
const KEPT: u64 = 60 * SAMPLE_RATE as u64;
/// While the disk takes nothing, this much sound waits for it: five minutes, which is 20 MB for each side.
pub const MOST: usize = if cfg!(test) { 10 } else { 5 * 60 } * SAMPLE_RATE as usize;

/// Some sound in memory, with its places in the Call.
#[derive(Default)]
pub struct Buffer(VecDeque<Chunk>);

impl Buffer {
    pub fn add(&mut self, chunk: Chunk) {
        if !chunk.samples.is_empty() {
            self.0.push_back(chunk);
        }
    }

    /// `None` when some of it isn't here.
    pub fn read(&self, range: &Range<u64>) -> Option<Vec<f32>> {
        let mut found = Vec::with_capacity((range.end - range.start) as usize);
        for chunk in &self.0 {
            let next = range.start + found.len() as u64;
            if chunk.end() <= next || next == range.end {
                continue;
            }
            if chunk.at > next {
                return None;
            }
            let end = range.end.min(chunk.end());
            found.extend(&chunk.samples[(next - chunk.at) as usize..(end - chunk.at) as usize]);
        }
        (range.start + found.len() as u64 == range.end).then_some(found)
    }

    /// Forgets everything before this moment.
    pub fn forget_before(&mut self, at: u64) {
        while self.0.front().is_some_and(|chunk| chunk.end() <= at) {
            self.0.pop_front();
        }
        if let Some(chunk) = self.0.front_mut().filter(|chunk| chunk.at < at) {
            chunk.samples.drain(..(at - chunk.at) as usize);
            chunk.at = at;
        }
    }

    /// Takes out what is here of this part.
    pub fn take(&mut self, range: &Range<u64>) -> Vec<Chunk> {
        let (mut left, mut taken) = (VecDeque::new(), Vec::new());
        for chunk in std::mem::take(&mut self.0) {
            let Chunk { at, samples } = chunk;
            let end = at + samples.len() as u64;
            let (before, after) = (range.start.clamp(at, end) - at, range.end.clamp(at, end) - at);
            let part = |from: u64, until: u64| {
                let samples = &samples[from as usize..until.max(from) as usize];
                (!samples.is_empty()).then(|| Chunk { at: at + from, samples: samples.into() })
            };
            left.extend(part(0, before).into_iter().chain(part(after.max(before), end - at)));
            taken.extend(part(before, after));
        }
        self.0 = left;
        taken
    }
}

/// The sound of one Source: as it came, on its way to the disk, and as the models hear it.
#[derive(Default)]
pub struct Sound {
    recorder: Option<Recorder>,
    /// Where the recording ends, with what the recorder has but couldn't write yet.
    written: u64,
    /// What the disk doesn't have, with its own places. So a full disk moves nothing, and leaves gaps as they were.
    waiting: VecDeque<Chunk>,
    /// Something is in memory only, also in the recorder.
    is_unsaved: bool,
    /// What didn't fit in memory while the disk was full.
    lost: Vec<Range<u64>>,

    /// The sound as it is, until it is known whether it may be kept.
    pub raw: Buffer,
    /// The same without echo and loud enough, for the models.
    pub clear: Buffer,
    /// What came and wasn't let through yet.
    pub coming: VecDeque<Range<u64>>,
    /// Where the sound ends that was let through so far.
    pub end: u64,
}

impl Sound {
    /// Goes on after what is on the disk.
    pub fn after(end: u64) -> Self {
        Self { written: end, end, ..Self::default() }
    }

    /// Something new, for the models. The same as it is has to be there already.
    pub fn come(&mut self, chunk: Chunk) {
        self.coming.push_back(chunk.at..chunk.end());
        self.clear.add(chunk);
    }

    /// Forgets this part, because nobody may hear it.
    pub fn drop(&mut self, range: &Range<u64>) {
        self.raw.take(range);
        self.clear.take(range);
    }

    /// Keeps this part for the disk.
    pub fn keep(&mut self, range: &Range<u64>) {
        self.waiting.extend(self.raw.take(range));
        self.is_unsaved = true;
        let mut count: usize = self.waiting.iter().map(|chunk| chunk.samples.len()).sum();
        while count > MOST
            && let Some(chunk) = self.waiting.pop_front()
        {
            count -= chunk.samples.len();
            match self.lost.last_mut().filter(|lost| lost.end == chunk.at) {
                Some(lost) => lost.end = chunk.end(),
                None => self.lost.push(chunk.at..chunk.end()),
            }
        }
    }

    /// Writes everything that waits. After an error the rest still does.
    pub fn write(&mut self, open: impl FnOnce() -> steno_store::Result<Recorder>) -> steno_store::Result<()> {
        if self.waiting.is_empty() && self.recorder.is_none() {
            return Ok(());
        }
        let recorder = match &mut self.recorder {
            Some(recorder) => recorder,
            None => self.recorder.insert(open()?),
        };
        // What it kept after the last error goes first. As long as it still does, it gets no more.
        recorder.append(&[])?;
        while let Some(chunk) = self.waiting.front() {
            if chunk.at > self.written {
                recorder.skip_to(chunk.at)?;
            }
            let chunk = self.waiting.pop_front().expect("just seen");
            self.written = chunk.end();
            recorder.append(&chunk.samples)?;
        }
        Ok(())
    }

    /// Writes everything, also the last part of a second. Then nothing is only in memory.
    pub fn finish(&mut self, open: impl FnOnce() -> steno_store::Result<Recorder>) -> steno_store::Result<()> {
        self.write(open)?;
        self.recorder.as_mut().map_or(Ok(()), Recorder::finish)?;
        self.is_unsaved = false;
        Ok(())
    }

    pub fn is_unsaved(&self) -> bool {
        self.is_unsaved || !self.lost.is_empty()
    }

    /// What is gone for good, once the disk takes sound again and can keep that as well.
    pub fn take_lost(&mut self) -> Vec<Range<u64>> {
        std::mem::take(&mut self.lost)
    }

    pub fn forget_old(&mut self) {
        self.raw.forget_before(self.end);
        self.clear.forget_before(self.end.saturating_sub(KEPT));
    }
}

/// This part of a recording for the models, with silence where there is none, and which of that is damaged. On the disk is
/// the microphone as it was, so beside an app `clear` takes the echo out once more, as [`call::clear_again`] does.
pub fn read(
    store: &Store,
    id: CallId,
    source: SourceId,
    range: &Range<u64>,
    clear: impl FnOnce(&[f32], &[f32]) -> Vec<f32>,
) -> steno_store::Result<(Vec<f32>, Vec<Range<u64>>)> {
    let sources = store.call(id)?.sources;
    let is_owner = sources.iter().any(|there| there.id == source && there.is_owner);
    let app = sources.iter().find(|there| is_owner && !there.is_owner && there.is_steady);
    let Some(app) = app else { return read_raw(store, id, source, range) };
    let start = range.start.saturating_sub(call::LEARNS);
    let (microphone, mut damaged) = read_raw(store, id, source, &(start..range.end))?;
    damaged.iter_mut().for_each(|gap| gap.start = gap.start.max(range.start));
    damaged.retain(|gap| !gap.is_empty());
    if microphone[(range.start - start) as usize..].iter().all(|sample| *sample == 0.) {
        return Ok((vec![0.; (range.end - range.start) as usize], damaged));
    }
    let (app, _) = read_raw(store, id, app.id, &(start..range.end))?;
    Ok((clear(&microphone, &app).split_off((range.start - start) as usize), damaged))
}

fn read_raw(
    store: &Store,
    id: CallId,
    source: SourceId,
    range: &Range<u64>,
) -> steno_store::Result<(Vec<f32>, Vec<Range<u64>>)> {
    let (mut samples, mut damaged) = (vec![0.; (range.end - range.start) as usize], Vec::new());
    if let Some(mut listener) = store.listen(Audio::Call(id, source))? {
        // A damaged second doesn't hide the others.
        for piece in listener.sound_from(range.start) {
            let piece = match piece {
                Ok(piece) if piece.start < range.end => piece,
                Err(gap) if gap.start < range.end => {
                    damaged.push(gap.start..gap.end.min(range.end));
                    continue;
                }
                _ => break,
            };
            let at = (piece.start - range.start) as usize;
            let count = piece.samples.len().min(samples.len() - at);
            samples[at..at + count].copy_from_slice(&piece.samples[..count]);
        }
    }
    Ok((samples, damaged))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn buffer() -> Buffer {
        let mut buffer = Buffer::default();
        for (at, length) in [(10, 5), (15, 5), (30, 10)] {
            buffer.add(Chunk { at, samples: (at..at + length).map(|n| n as f32).collect() });
        }
        buffer
    }

    #[test]
    fn a_buffer_gives_only_what_it_has() {
        let mut buffer = buffer();
        assert_eq!(buffer.read(&(12..18)).unwrap(), [12., 13., 14., 15., 16., 17.]);
        assert!(buffer.read(&(15..15)).unwrap().is_empty());
        assert!(
            buffer.read(&(18..31)).is_none() && buffer.read(&(9..12)).is_none() && buffer.read(&(38..41)).is_none()
        );
        assert_eq!(buffer.take(&(13..17)).iter().map(|chunk| chunk.samples.len()).sum::<usize>(), 4);
        assert!(buffer.read(&(12..14)).is_none());
        assert_eq!((buffer.read(&(10..13)).unwrap().len(), buffer.read(&(17..20)).unwrap()[0]), (3, 17.));
        buffer.forget_before(35);
        assert!(buffer.read(&(34..36)).is_none());
        assert_eq!(buffer.read(&(35..40)).unwrap()[0], 35.);
    }
}
