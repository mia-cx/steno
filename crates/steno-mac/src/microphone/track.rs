//! Turns what a device delivers into 16 kHz mono on one line of time.
use super::Chunk;
use std::f64::consts::PI;

/// What speech models hear, as `steno_core::SAMPLE_RATE` says.
const RATE: f64 = 16_000.;

/// One delivery of a device: its samples as they came, and when the first one was heard.
pub struct Packet<'a> {
    /// In nanoseconds on a clock that also runs while the Mac sleeps.
    pub time: u64,
    pub rate: f64,
    pub channels: usize,
    /// One sample of every channel, then the next ones.
    pub samples: &'a [f32],
}

/// Places every packet by the time it was heard. Devices run on clocks of their own, so a small difference is taken
/// away by playing a tiny bit faster or slower. A real gap shows as a jump in [`Chunk::at`].
pub struct Track {
    began: u64,
    /// The place of the next sample that comes out.
    next: u64,
    resampler: Option<Resampler>,
}

impl Track {
    pub fn new(began: u64) -> Self {
        Self { began, next: 0, resampler: None }
    }

    /// How many samples there would be if none were missing until this moment.
    fn place(&self, time: u64) -> f64 {
        time.saturating_sub(self.began) as f64 * RATE / 1e9
    }

    pub fn has_reached(&self, time: u64) -> bool {
        self.next as f64 >= self.place(time)
    }

    pub fn push(&mut self, packet: &Packet, on_audio: &mut impl FnMut(Chunk)) {
        /// Shorter differences are the clocks, and longer ones are missing audio. In samples: 5 milliseconds.
        const GAP: f64 = 80.;
        let place = self.place(packet.time);
        let next = self.next as f64;
        let late = self.resampler.as_ref().map(|resampler| place - (next + resampler.waiting()));
        let is_same = self.resampler.as_ref().is_some_and(|resampler| resampler.rate == packet.rate);
        if !is_same || late.is_some_and(|late| late > GAP) {
            self.finish(on_audio);
            self.next = self.next.max(place.round() as u64);
        }
        let resampler = self.resampler.get_or_insert_with(|| Resampler::new(packet.rate));
        resampler.catch_up(late.filter(|_| is_same).unwrap_or(0.));
        let channels = packet.channels;
        // With three or more, the rest are raw or empty, and mixing them can cancel the voice. A call app that uses
        // Apple's voice processing makes the built-in microphone look like that.
        let mixed = if channels == 2 { 2 } else { 1 };
        let mono = |frame: &[f32]| frame[..mixed].iter().sum::<f32>() / mixed as f32;
        resampler.input.extend(packet.samples.chunks_exact(channels).map(mono));
        let samples = resampler.run();
        self.send(samples, on_audio);
    }

    /// Lets out the last samples, which wait for more audio to be worked out.
    pub fn finish(&mut self, on_audio: &mut impl FnMut(Chunk)) {
        if let Some(resampler) = self.resampler.take() {
            self.send(resampler.finish(), on_audio);
        }
    }

    fn send(&mut self, samples: Vec<f32>, on_audio: &mut impl FnMut(Chunk)) {
        if samples.is_empty() {
            return;
        }
        let at = self.next;
        self.next += samples.len() as u64;
        on_audio(Chunk { at, samples });
    }
}

/// How many waves of the filter count on each side of a sample. More gives a sharper cut at 8 kHz.
const WAVES: f64 = 24.;
/// The part of the new rate's range that stays. The rest is where the filter fades out.
const KEPT: f64 = 0.94;

/// Changes the rate with a windowed sinc filter, which also takes away what 16 kHz can't hold. It can read between two
/// samples, so its speed may change at any moment.
struct Resampler {
    rate: f64,
    /// Input that is still needed, with silence before the first sample.
    input: Vec<f32>,
    /// Where in `input` the next output sample is.
    position: f64,
    /// How far the input moves for one output sample.
    step: f64,
    /// Half the filter's length, in input samples.
    reach: f64,
    /// Half of the filter, in small steps.
    filter: Vec<f32>,
}

impl Resampler {
    /// Steps of the filter per input sample. Between two of them a straight line is close enough.
    const FINE: f64 = 128.;

    fn new(rate: f64) -> Self {
        let step = rate / RATE;
        // Up to which part of the input's range sound stays.
        let cut = KEPT * (1. / step).min(1.);
        let reach = (WAVES / cut).ceil();
        let filter = (0..=(reach * Self::FINE) as usize + 1).map(|n| {
            let x = n as f64 / Self::FINE;
            let sinc = if n == 0 { 1. } else { (PI * cut * x).sin() / (PI * cut * x) };
            let inside = (x / reach).min(1.);
            let window = 0.42 + 0.5 * (PI * inside).cos() + 0.08 * (2. * PI * inside).cos();
            (cut * sinc * window) as f32
        });
        Self { rate, input: vec![0.; reach as usize], position: reach, step, reach, filter: filter.collect() }
    }

    /// How much output the input so far still gives.
    fn waiting(&self) -> f64 {
        (self.input.len() as f64 - self.position) / self.step
    }

    /// Runs a little slower or faster, so that the difference is gone in some seconds.
    fn catch_up(&mut self, late: f64) {
        const SECONDS: f64 = 5.;
        /// Half a percent is too little to hear.
        const MOST: f64 = 0.005;
        self.step = self.rate / RATE / (1. + (late / (SECONDS * RATE)).clamp(-MOST, MOST));
    }

    fn run(&mut self) -> Vec<f32> {
        let mut output = Vec::with_capacity(self.waiting().max(0.) as usize + 1);
        while self.position + self.reach < self.input.len() as f64 {
            let first = (self.position - self.reach).ceil().max(0.) as usize;
            let last = (self.position + self.reach).floor() as usize;
            let sum = self.input[first..=last].iter().enumerate().map(|(n, sample)| {
                let place = ((first + n) as f64 - self.position).abs() * Self::FINE;
                let (whole, part) = (place as usize, place.fract() as f32);
                sample * (self.filter[whole] + (self.filter[whole + 1] - self.filter[whole]) * part)
            });
            output.push(sum.sum());
            self.position += self.step;
        }
        let done = ((self.position - self.reach).floor().max(0.) as usize).min(self.input.len());
        self.input.drain(..done);
        self.position -= done as f64;
        output
    }

    fn finish(mut self) -> Vec<f32> {
        let left = self.waiting().max(0.).ceil() as usize;
        self.input.extend(std::iter::repeat_n(0., self.reach as usize + 1 + self.step.ceil() as usize));
        let mut output = self.run();
        output.truncate(left);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u64 = 1_000_000_000;

    fn wave(hertz: f64, seconds: f64) -> f32 {
        ((2. * PI * hertz * seconds).sin() * 0.5) as f32
    }

    /// A device that plays one tone in packets of 512 frames. `clock` is how fast its clock runs.
    struct Tone {
        rate: f64,
        channels: usize,
        clock: f64,
        hertz: f64,
    }

    impl Tone {
        fn play(&self, track: &mut Track, from: f64, seconds: f64, chunks: &mut Vec<Chunk>) {
            const FRAMES: usize = 512;
            for packet in 0..(seconds * self.rate) as usize / FRAMES {
                let when = |frame: usize| from + (packet * FRAMES + frame) as f64 / (self.rate * self.clock);
                let samples: Vec<f32> = (0..FRAMES)
                    .flat_map(|frame| {
                        let sample = wave(self.hertz, when(frame));
                        // From three channels on, the others carry the opposite, which mixing would show.
                        (0..self.channels)
                            .map(move |channel| if self.channels > 2 && channel > 0 { -sample } else { sample })
                    })
                    .collect();
                let time = (when(0) * SECOND as f64) as u64;
                let packet = Packet { time, rate: self.rate, channels: self.channels, samples: &samples };
                track.push(&packet, &mut |chunk| chunks.push(chunk));
            }
        }
    }

    /// How loud the difference with the real wave is, next to the wave itself, in decibels.
    fn error(chunks: &[Chunk], hertz: f64, skip: usize) -> f64 {
        let (mut wrong, mut right) = (0., 0.);
        for chunk in chunks {
            for (n, sample) in chunk.samples.iter().enumerate() {
                let place = chunk.at as usize + n;
                if place >= skip {
                    let wanted = wave(hertz, place as f64 / RATE);
                    wrong += f64::from(sample - wanted).powi(2);
                    right += f64::from(wanted).powi(2);
                }
            }
        }
        10. * (wrong / right).log10()
    }

    fn assert_no_gaps(chunks: &[Chunk]) {
        for pair in chunks.windows(2) {
            assert_eq!(pair[0].at + pair[0].samples.len() as u64, pair[1].at);
        }
    }

    #[test]
    fn every_rate_and_channel_count_gives_the_same_sound_at_the_same_time() {
        let devices = [(8_000., 1), (16_000., 1), (24_000., 2), (44_100., 3), (48_000., 1), (48_000., 9), (96_000., 2)];
        for (rate, channels) in devices {
            let (mut track, mut chunks) = (Track::new(0), Vec::new());
            Tone { rate, channels, clock: 1., hertz: 1_000. }.play(&mut track, 0., 1., &mut chunks);
            track.finish(&mut |chunk| chunks.push(chunk));
            assert_no_gaps(&chunks);
            let count: usize = chunks.iter().map(|chunk| chunk.samples.len()).sum();
            let wanted = (rate as usize / 512 * 512) as f64 * RATE / rate;
            assert!((count as f64 - wanted).abs() <= 1., "{count} samples at {rate}");
            // The first and the last milliseconds sit next to silence, so only the middle is compared.
            chunks.retain(|chunk| (chunk.at as usize) < 14_000);
            let error = error(&chunks, 1_000., 200);
            assert!(error < -50., "{error} dB at {rate} with {channels} channels");
        }
    }

    #[test]
    fn sound_above_the_new_range_is_gone() {
        let (mut track, mut chunks) = (Track::new(0), Vec::new());
        Tone { rate: 48_000., channels: 1, clock: 1., hertz: 9_000. }.play(&mut track, 0., 1., &mut chunks);
        let level = chunks[3..].iter().map(Chunk::level).fold(0., f32::max);
        assert!(level < 0.35 / 1_000., "{level}");
    }

    #[test]
    fn a_clock_that_runs_differently_stays_in_time() {
        for clock in [0.9996, 1.0004] {
            let (mut track, mut chunks) = (Track::new(0), Vec::new());
            Tone { rate: 48_000., channels: 1, clock, hertz: 10. }.play(&mut track, 0., 40., &mut chunks);
            assert_no_gaps(&chunks);
            // Left alone, it would be 16 milliseconds off by now, which is a sixth of this wave. That gives -0.3 dB.
            let late = chunks.split_off(chunks.len() - 100);
            let error = error(&late, 10., 0);
            assert!(error < -15., "{error} dB");
        }
    }

    #[test]
    fn a_gap_moves_the_time_and_not_the_sound() {
        let (mut track, mut chunks) = (Track::new(0), Vec::new());
        let tone = Tone { rate: 48_000., channels: 2, clock: 1., hertz: 500. };
        tone.play(&mut track, 0., 0.5, &mut chunks);
        // An hour of sleep.
        tone.play(&mut track, 3_600., 0.5, &mut chunks);
        let jumps: Vec<_> =
            chunks.windows(2).filter(|pair| pair[0].at + pair[0].samples.len() as u64 != pair[1].at).collect();
        assert_eq!(jumps.len(), 1);
        assert_eq!(jumps[0][1].at, 3_600 * 16_000);
    }

    #[test]
    fn nothing_before_the_first_packet_is_made_up() {
        let (mut track, mut chunks) = (Track::new(5 * SECOND), Vec::new());
        Tone { rate: 44_100., channels: 1, clock: 1., hertz: 500. }.play(&mut track, 5.12, 0.3, &mut chunks);
        assert_eq!(chunks[0].at, 1_920);
        assert!(track.has_reached(5 * SECOND + SECOND / 4) && !track.has_reached(6 * SECOND));
    }
}
