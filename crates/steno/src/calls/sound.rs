//! The sound of one Source: what goes to the disk, and what the models hear.
use std::{collections::VecDeque, ops::Range};
use steno_core::SAMPLE_RATE;
use steno_mac::microphone::Chunk;
use steno_store::Recorder;

/// Sound that is older than this comes from the disk. The models are only this far behind when they lack memory.
const KEPT: u64 = 60 * SAMPLE_RATE as u64;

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

    /// Forgets this part, and keeps what is around it.
    pub fn remove(&mut self, range: &Range<u64>) {
        let mut left = VecDeque::new();
        for Chunk { at, samples } in std::mem::take(&mut self.0) {
            let end = at + samples.len() as u64;
            let (before, after) = (range.start.clamp(at, end) - at, range.end.clamp(at, end) - at);
            let parts = [(at, &samples[..before as usize]), (at + after, &samples[after as usize..])];
            for (at, samples) in parts.into_iter().filter(|(_, samples)| !samples.is_empty()) {
                left.push_back(Chunk { at, samples: samples.into() });
            }
        }
        self.0 = left;
    }
}

#[derive(Default)]
pub struct Sound {
    pub recorder: Option<Recorder>,
    /// Where the recording ends.
    pub written: u64,
    /// The sound as it is, until it is on the disk.
    pub raw: Buffer,
    /// The same without echo and loud enough, for the models.
    pub clear: Buffer,
    /// Where the sound ends that came so far.
    pub end: u64,
}

impl Sound {
    /// Writes what the microphone gave to the disk. After an error the recorder keeps it and tries again with the next.
    pub fn write(&mut self, range: &Range<u64>) -> steno_store::Result<()> {
        let (Some(recorder), Some(samples)) = (&mut self.recorder, self.raw.read(range)) else { return Ok(()) };
        let gap = if range.start > self.written { recorder.skip_to(range.start) } else { Ok(()) };
        self.written = range.end;
        recorder.append(&samples).and(gap)
    }

    pub fn forget_old(&mut self) {
        self.raw.forget_before(self.end);
        self.clear.forget_before(self.end.saturating_sub(KEPT));
    }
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
        buffer.remove(&(13..17));
        assert!(buffer.read(&(12..14)).is_none());
        assert_eq!((buffer.read(&(10..13)).unwrap().len(), buffer.read(&(17..20)).unwrap()[0]), (3, 17.));
        buffer.forget_before(35);
        assert!(buffer.read(&(34..36)).is_none());
        assert_eq!(buffer.read(&(35..40)).unwrap()[0], 35.);
    }
}
