use std::{collections::VecDeque, ops::Range};

use steno_core::SAMPLE_RATE;

/// The most that is kept of one stream, 5 minutes or 19 MB. That is enough for a new helper to go on after a crash. The
/// caller has the rest on disk.
const KEPT: u64 = 300 * SAMPLE_RATE as u64;
/// Sound is kept and forgotten in blocks of at most this length, so that memory follows what is kept.
const BLOCK: usize = SAMPLE_RATE as usize;

/// The newest sound of one stream.
pub(crate) struct Sound {
    blocks: VecDeque<Vec<f32>>,
    /// How far the caller has given sound, and where the kept part begins.
    end: u64,
    first: u64,
    is_complete: bool,
}

impl Sound {
    pub fn starting_at(moment: u64) -> Self {
        Self { blocks: VecDeque::new(), end: moment, first: moment, is_complete: false }
    }

    pub fn end(&self) -> u64 {
        self.end
    }

    /// No more sound comes.
    pub fn complete(&mut self) {
        self.is_complete = true;
    }

    pub fn is_complete(&self) -> bool {
        self.is_complete
    }

    pub fn add(&mut self, samples: &[f32]) {
        if self.is_complete {
            return;
        }
        for block in samples.chunks(BLOCK) {
            self.end += block.len() as u64;
            self.blocks.push_back(block.to_vec());
            self.forget_before(self.end.saturating_sub(KEPT));
        }
    }

    pub fn forget_before(&mut self, moment: u64) {
        while self.blocks.front().is_some_and(|block| self.first + block.len() as u64 <= moment) {
            self.first += self.blocks.pop_front().map_or(0, |block| block.len() as u64);
        }
    }

    /// This part of the sound, if it is all kept.
    pub fn get(&self, wanted: Range<u64>) -> Option<Vec<f32>> {
        if wanted.start < self.first {
            return None;
        }
        let mut samples = Vec::with_capacity((wanted.end - wanted.start) as usize);
        let mut at = self.first;
        for block in &self.blocks {
            let place = |moment: u64| (moment.saturating_sub(at) as usize).min(block.len());
            samples.extend_from_slice(&block[place(wanted.start)..place(wanted.end)]);
            at += block.len() as u64;
        }
        Some(samples)
    }
}
