use steno_core::SAMPLE_RATE;

/// A stream counts as deaf after this much voice without a word. Doubles each time that waking it brought no words, because
/// then it was laughter or the like.
const DEAF: u64 = 4 * SAMPLE_RATE as u64;
/// The model hears a voice a moment after it begins.
const EARLIER: u64 = SAMPLE_RATE as u64 * 3 / 10;

/// Notices when voices are heard and no words come from them.
#[derive(Debug)]
pub(crate) struct Attention {
    /// Voices before this moment have their words, or never get any.
    settled: u64,
    /// Where the first voice after that began, and how much there was since.
    began: Option<u64>,
    voice: u64,
    /// Up to where voices are counted, because people talk at the same time.
    counted: u64,
    patience: u64,
}

impl Attention {
    pub fn from(moment: u64) -> Self {
        Self { settled: moment, began: None, voice: 0, counted: moment, patience: DEAF }
    }

    pub fn hear_voice(&mut self, start: u64, end: u64) {
        let start = start.max(self.settled);
        if end <= start {
            return;
        }
        self.began = Some(self.began.map_or(start, |began| began.min(start)));
        self.voice += end.saturating_sub(start.max(self.counted));
        self.counted = self.counted.max(end);
    }

    /// The last word that came ended here.
    pub fn hear_word(&mut self, end: u64) {
        self.settle(end);
        self.patience = DEAF;
    }

    /// Words can still come from this moment on, if the stream is woken.
    pub fn waits_since(&self) -> Option<u64> {
        self.began.map(|began| began.saturating_sub(EARLIER))
    }

    /// Whether to wake the stream now, and from which moment on it should listen again. `now` is how far the sound goes.
    pub fn is_deaf(&mut self, now: u64) -> Option<u64> {
        let from = self.waits_since().filter(|_| self.voice >= self.patience)?;
        self.settle(now);
        self.patience *= 2;
        Some(from)
    }

    fn settle(&mut self, moment: u64) {
        (self.settled, self.began, self.voice) = (self.settled.max(moment), None, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u64 = SAMPLE_RATE as u64;

    /// Whether it is deaf after every second, when these seconds have a voice or a word.
    fn deaf_at(seconds: &str) -> Vec<(usize, u64)> {
        let mut attention = Attention::from(0);
        let mut found = Vec::new();
        for (index, sound) in seconds.chars().enumerate() {
            let start = index as u64 * SECOND;
            match sound {
                'v' => attention.hear_voice(start, start + SECOND),
                // Two people at once, and then the word that one of them said.
                'w' => {
                    attention.hear_voice(start, start + SECOND);
                    attention.hear_voice(start, start + SECOND);
                    attention.hear_word(start + SECOND);
                }
                'b' => {
                    attention.hear_voice(start, start + SECOND);
                    attention.hear_voice(start, start + SECOND);
                }
                _ => {}
            }
            found.extend(attention.is_deaf(start + SECOND).map(|from| (index, from)));
        }
        found
    }

    #[test]
    fn a_stream_is_deaf_when_voices_bring_no_words() {
        let from = |second: u64| (second * SECOND).saturating_sub(EARLIER);
        assert_eq!(deaf_at("wwwwwwwwww"), []);
        assert_eq!(deaf_at("vvvwvvvwvvvw"), [], "a word answers the voices before it");
        assert_eq!(deaf_at("..vv...vv"), [(8, from(2))], "it listens again from the first of them");
        assert_eq!(deaf_at("bbbb"), [(3, 0)], "two people at once count once");
        assert_eq!(deaf_at("wwvvvv"), [(5, from(2))], "also in the middle");
        // Nothing came after the first time, so it waits for twice as much voice.
        assert_eq!(deaf_at("vvvvvvvvvvvv"), [(3, 0), (11, from(4))]);
        assert_eq!(deaf_at("vvvvwvvvv"), [(3, 0), (8, from(5))], "a word makes it attentive again");
    }
}
