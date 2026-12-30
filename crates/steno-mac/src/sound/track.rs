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

/// Which sample since `began` belongs to a moment.
pub fn place(began: u64, time: u64) -> u64 {
    exact_place(began, time) as u64
}

fn exact_place(began: u64, time: u64) -> f64 {
    time.saturating_sub(began) as f64 * RATE / 1e9
}

/// Places every packet by the time it was heard. Devices run on clocks of their own, so a small difference is taken
/// away by playing a tiny bit faster or slower. A real gap shows as a jump in [`Chunk::at`].
pub struct Track<F = Sinc> {
    began: u64,
    /// The place of the next sample that comes out.
    next: u64,
    stretch: Option<Stretch<F>>,
}

impl<F: Filter> Track<F> {
    pub fn new(began: u64) -> Self {
        Self { began, next: 0, stretch: None }
    }

    pub fn has_reached(&self, time: u64) -> bool {
        self.next >= place(self.began, time)
    }

    pub fn push(&mut self, packet: &Packet, on_audio: &mut impl FnMut(Chunk)) {
        /// Shorter differences are the clocks, and longer ones are missing audio. In samples: 5 milliseconds.
        const GAP: f64 = 80.;
        let place = exact_place(self.began, packet.time);
        let next = self.next as f64;
        let late = self.stretch.as_ref().map(|stretch| place - (next + stretch.waiting()));
        let is_same = self.stretch.as_ref().is_some_and(|stretch| stretch.rate == packet.rate);
        if !is_same || late.is_some_and(|late| late > GAP) {
            self.finish(on_audio);
            self.next = self.next.max(place.round() as u64);
        }
        let stretch = self.stretch.get_or_insert_with(|| Stretch::new(packet.rate));
        stretch.catch_up(late.filter(|_| is_same).unwrap_or(0.));
        let (count, samples) = stretch.push(packet);
        self.send(count, samples, on_audio);
    }

    /// Lets out the last samples, which wait for more audio to be worked out.
    pub fn finish(&mut self, on_audio: &mut impl FnMut(Chunk)) {
        if let Some(stretch) = self.stretch.take() {
            let (count, samples) = stretch.finish();
            self.send(count, samples, on_audio);
        }
    }

    fn send(&mut self, count: usize, samples: Vec<f32>, on_audio: &mut impl FnMut(Chunk)) {
        let at = self.next;
        self.next += count as u64;
        if !samples.is_empty() {
            on_audio(Chunk { at, samples });
        }
    }
}

/// Audio of one rate without a gap in it. This is the arithmetic, and the filter does the sound.
struct Stretch<F> {
    rate: f64,
    /// How far the input moves for one output sample.
    step: f64,
    /// How many input samples the filter keeps, with silence before the first one.
    length: usize,
    /// Where in those the next output sample is.
    position: f64,
    filter: F,
}

impl<F: Filter> Stretch<F> {
    fn new(rate: f64) -> Self {
        let step = rate / RATE;
        let filter = F::new(step);
        Self { rate, step, length: filter.reach(), position: filter.reach() as f64, filter }
    }

    /// How much output the input so far still gives.
    fn waiting(&self) -> f64 {
        (self.length as f64 - self.position) / self.step
    }

    /// Runs a little slower or faster, so that the difference is gone in some seconds.
    fn catch_up(&mut self, late: f64) {
        const SECONDS: f64 = 5.;
        /// Half a percent is too little to hear.
        const MOST: f64 = 0.005;
        self.step = self.rate / RATE / (1. + (late / (SECONDS * RATE)).clamp(-MOST, MOST));
    }

    fn push(&mut self, packet: &Packet) -> (usize, Vec<f32>) {
        self.length += packet.samples.len() / packet.channels;
        self.filter.push(packet);
        let ready = self.waiting() - self.filter.reach() as f64 / self.step;
        self.run(ready.ceil().max(0.) as usize)
    }

    fn finish(mut self) -> (usize, Vec<f32>) {
        let left = self.waiting().ceil().max(0.) as usize;
        self.filter.end();
        self.run(left)
    }

    fn run(&mut self, count: usize) -> (usize, Vec<f32>) {
        let samples = self.filter.run(self.position, self.step, count);
        self.position += count as f64 * self.step;
        let done = ((self.position - self.filter.reach() as f64).max(0.) as usize).min(self.length);
        self.filter.forget(done);
        self.length -= done;
        self.position -= done as f64;
        (count, samples)
    }
}

/// Makes the sound between the samples of a device.
pub trait Filter {
    /// `step` is how many input samples one output sample stands for.
    fn new(step: f64) -> Self;
    /// How many input samples on each side count for one output sample.
    fn reach(&self) -> usize;
    fn push(&mut self, packet: &Packet);
    /// Adds the silence that the last samples need.
    fn end(&mut self);
    /// The sound at `position` and every `step` after it.
    fn run(&self, position: f64, step: f64, count: usize) -> Vec<f32>;
    /// Drops the first input samples.
    fn forget(&mut self, count: usize);
}

/// How many waves of the filter count on each side of a sample. More gives a sharper cut at 8 kHz.
const WAVES: f64 = 24.;
/// The part of the new rate's range that stays. The rest is where the filter fades out.
const KEPT: f64 = 0.94;

/// A windowed sinc, which also takes away what 16 kHz can't hold.
pub struct Sinc {
    /// Mono input that is still needed.
    input: Vec<f32>,
    reach: usize,
    /// Half of the filter, in small steps.
    table: Vec<f32>,
}

impl Sinc {
    /// Steps of the table per input sample. Between two of them a straight line is close enough.
    const FINE: f64 = 128.;
}

impl Filter for Sinc {
    fn new(step: f64) -> Self {
        // Up to which part of the input's range sound stays.
        let cut = KEPT * (1. / step).min(1.);
        let reach = (WAVES / cut).ceil();
        let table = (0..=(reach * Self::FINE) as usize + 1).map(|n| {
            let x = n as f64 / Self::FINE;
            let sinc = if n == 0 { 1. } else { (PI * cut * x).sin() / (PI * cut * x) };
            let inside = (x / reach).min(1.);
            let window = 0.42 + 0.5 * (PI * inside).cos() + 0.08 * (2. * PI * inside).cos();
            (cut * sinc * window) as f32
        });
        Self { input: vec![0.; reach as usize], reach: reach as usize, table: table.collect() }
    }

    fn reach(&self) -> usize {
        self.reach
    }

    fn push(&mut self, packet: &Packet) {
        // With three or more, the rest are raw or empty, and mixing them can cancel the voice. A call app that uses
        // Apple's voice processing makes the built-in microphone look like that.
        let mixed = if packet.channels == 2 { 2 } else { 1 };
        let mono = |frame: &[f32]| frame[..mixed].iter().sum::<f32>() / mixed as f32;
        self.input.extend(packet.samples.chunks_exact(packet.channels).map(mono));
    }

    fn end(&mut self) {
        self.input.extend(std::iter::repeat_n(0., self.reach + 1));
    }

    fn run(&self, position: f64, step: f64, count: usize) -> Vec<f32> {
        let sample = |n: usize| {
            let position = position + n as f64 * step;
            let first = (position - self.reach as f64).ceil().max(0.) as usize;
            let last = ((position + self.reach as f64) as usize).min(self.input.len() - 1);
            let sum = self.input[first..=last].iter().enumerate().map(|(n, sample)| {
                let place = ((first + n) as f64 - position).abs() * Self::FINE;
                let (whole, part) = (place as usize, place.fract() as f32);
                sample * (self.table[whole] + (self.table[whole + 1] - self.table[whole]) * part)
            });
            sum.sum()
        };
        (0..count).map(sample).collect()
    }

    fn forget(&mut self, count: usize) {
        self.input.drain(..count.min(self.input.len()));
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
            let (mut track, mut chunks) = (Track::<Sinc>::new(0), Vec::new());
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
        let (mut track, mut chunks) = (Track::<Sinc>::new(0), Vec::new());
        Tone { rate: 48_000., channels: 1, clock: 1., hertz: 9_000. }.play(&mut track, 0., 1., &mut chunks);
        let level = chunks[3..].iter().map(Chunk::level).fold(0., f32::max);
        assert!(level < 0.35 / 1_000., "{level}");
    }

    #[test]
    fn a_clock_that_runs_differently_stays_in_time() {
        for clock in [0.9996, 1.0004] {
            let (mut track, mut chunks) = (Track::<Sinc>::new(0), Vec::new());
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
        let (mut track, mut chunks) = (Track::<Sinc>::new(0), Vec::new());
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
        let (mut track, mut chunks) = (Track::<Sinc>::new(5 * SECOND), Vec::new());
        Tone { rate: 44_100., channels: 1, clock: 1., hertz: 500. }.play(&mut track, 5.12, 0.3, &mut chunks);
        assert_eq!(chunks[0].at, 1_920);
        assert!(track.has_reached(5 * SECOND + SECOND / 4) && !track.has_reached(6 * SECOND));
    }

    /// Does the arithmetic without the sound, so that two hours take a second.
    struct Silent(usize);

    impl Filter for Silent {
        fn new(step: f64) -> Self {
            Self(Sinc::new(step).reach())
        }
        fn reach(&self) -> usize {
            self.0
        }
        fn push(&mut self, _: &Packet) {}
        fn end(&mut self) {}
        fn run(&self, _: f64, _: f64, _: usize) -> Vec<f32> {
            Vec::new()
        }
        fn forget(&mut self, _: usize) {}
    }

    /// Two hours of one Source. Its clock is off, its timestamps shake, it loses packets, sleeps for ten minutes and
    /// gets another rate halfway. Returns how far its line of time is from the truth at the end, and the most ever,
    /// in milliseconds.
    fn two_hours(clock: f64, rates: [f64; 2], channels: usize) -> (f64, f64) {
        const FRAMES: usize = 512;
        const HOURS: f64 = 7_200.;
        const SLEEP: f64 = 600.;
        let samples = vec![0.; FRAMES * channels];
        let mut track = Track::<Silent>::new(0);
        let (mut now, mut worst, mut last, mut number) = (0.03, 0f64, 0., 0u64);
        while now < HOURS {
            let rate = rates[usize::from(now > HOURS / 2.)];
            number += 1;
            // Half a millisecond early or late, never the same twice in a row.
            let shake = ((number * 7_919) % 1_000) as f64 / 1e6 - 0.0005;
            // A packet is lost about once in a minute.
            if number % 5_600 != 0 {
                let time = ((now + shake) * SECOND as f64) as u64;
                track.push(&Packet { time, rate, channels, samples: &samples }, &mut |_| {});
                now += FRAMES as f64 / (rate * clock);
                let end = track.next as f64 + track.stretch.as_ref().unwrap().waiting();
                last = (end / RATE - now) * 1e3;
                worst = worst.max(last.abs());
            } else {
                now += FRAMES as f64 / (rate * clock);
            }
            if number == 200_000 {
                now += SLEEP;
            }
        }
        (last, worst)
    }

    #[test]
    fn two_sources_stay_together_for_two_hours() {
        // As far off as cheap USB devices get, each in its own direction.
        let microphone = two_hours(1.0002, [48_000., 24_000.], 1);
        let app = two_hours(0.9998, [44_100., 48_000.], 2);
        println!("off at the end and at most, in ms: microphone {microphone:?}, app {app:?}");
        for (last, worst) in [microphone, app] {
            assert!(last.abs() < 5. && worst < 12., "{last} {worst}");
        }
    }
}
