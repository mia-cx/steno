//! Hears one Source, whatever its device does: the microphone, or the sound of an app.
use crate::Error;
use pipe::{Outlet, now};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use track::Track;

pub mod core_audio;
pub mod loudness;
pub mod pipe;
pub mod track;

/// Some audio, as mono samples from -1 to 1 at 16 kHz.
#[derive(Clone, Debug, PartialEq)]
pub struct Chunk {
    /// The place of the first sample, counted from the moment that the recording started. It follows the last chunk,
    /// unless audio is missing: before the device got going, while it was gone, or while the Mac slept.
    pub at: u64,
    pub samples: Vec<f32>,
}

impl Chunk {
    /// The place right after the last sample.
    pub fn end(&self) -> u64 {
        self.at + self.samples.len() as u64
    }

    /// How loud it is, from 0 to 1, for the meter. This is the root mean square.
    pub fn level(&self) -> f32 {
        (self.samples.iter().map(|sample| sample * sample).sum::<f32>() / self.samples.len().max(1) as f32).sqrt()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Audio(Chunk),
    /// The name of the microphone or the app that is heard from now on. `None` when nothing comes: it isn't there, or it
    /// is open and delivers nothing. Steno then keeps trying. A device that delivers silence is heard.
    Device(Option<String>),
}

/// What a Source finds when it looks at its device.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// What is open is right still.
    Same,
    /// Something else has to be opened.
    Changed,
    Gone,
}

/// Something that can be heard. One thread uses it.
pub trait Source: Send + 'static {
    fn look(&mut self) -> Look;
    /// Opens what the last look found, after closing what was open.
    fn open(&mut self) -> Result<Outlet, Error>;
    /// Nothing more goes into the pipe after this.
    fn close(&mut self);
    /// The name of what is open.
    fn name(&self) -> String;
    /// Whether there should be sound now. If there is none for a while, it is opened again.
    fn should_sound(&self) -> bool;
}

/// Sources that are being heard together, on one line of time and with one end. When this is dropped, that end is now.
/// What was said until then comes out a moment later, and the callbacks go away after the last of it. Nothing waits for
/// that, except [`stop`](Self::stop).
pub struct Hearing {
    began: u64,
    /// The moment to stop at, on [`now`]'s clock. 0 while it goes on.
    stop_at: Arc<AtomicU64>,
    threads: Vec<JoinHandle<()>>,
}

impl Hearing {
    /// Time counts from `began`, on [`now`]'s clock.
    pub fn new(began: u64) -> Self {
        Self { began, stop_at: Arc::default(), threads: Vec::new() }
    }

    pub fn add(&mut self, source: impl Source, on_event: impl FnMut(Event) + Send + 'static) {
        let (began, stop_at) = (self.began, self.stop_at.clone());
        self.threads.push(std::thread::spawn(move || hear(began, &stop_at, source, on_event)));
    }

    /// Ends it at this moment, now or a little earlier, and waits until everything has come out. That takes up to 0.2
    /// seconds, or as long as the callbacks need for what they still get.
    pub fn stop(mut self, at: u64) {
        self.end(at);
        for thread in std::mem::take(&mut self.threads) {
            // It only panics when a callback does, and that is not a reason to panic here as well.
            let _ = thread.join();
        }
    }

    fn end(&self, at: u64) {
        // Only the first time counts.
        let _ = self.stop_at.compare_exchange(0, at, Ordering::Relaxed, Ordering::Relaxed);
    }
}

impl Drop for Hearing {
    fn drop(&mut self) {
        self.end(now());
    }
}

/// How often the samples are picked up.
const TICK: Duration = Duration::from_millis(20);
/// How often it looks whether the device is the same still. Asking is simpler than following Core Audio's notices, and
/// it also works after Core Audio itself starts again.
const LOOK: Duration = Duration::from_millis(200);
/// A working device delivers in a silent room too, so after this long without any, it is opened again.
const STALLED: Duration = Duration::from_secs(3);
/// After this long without any, nobody can say that the device is heard. Some Bluetooth microphones need a second to
/// start.
const LATE: Duration = Duration::from_secs(2);
/// A device can also break in a way that gives nothing but zeros. Real silence looks the same, so each time it doesn't
/// help, it waits twice as long before the next try, up to this.
const LONGEST: Duration = Duration::from_secs(60);
/// How long the last samples may take to arrive, in nanoseconds.
const LAST: u64 = 200_000_000;

fn hear(began: u64, stop_at: &AtomicU64, mut source: impl Source, mut on_event: impl FnMut(Event)) {
    let mut track: Track = Track::new(began);
    let mut open: Option<Outlet> = None;
    let mut looked: Option<Instant> = None;
    // The last packet, the last time that a device was opened, and the last sound.
    let (mut arrived, mut opened, mut sounded) = (Instant::now(), Instant::now(), Instant::now());
    let mut patience = STALLED;
    let stop = || Some(stop_at.load(Ordering::Relaxed)).filter(|stop| *stop != 0);

    // Nothing passes the end, also when a device delivers more in one go.
    let mut last_name = None;
    let mut tell = |event| match event {
        Event::Audio(mut chunk) => {
            let left = stop().map_or(u64::MAX, |stop| track::place(began, stop).saturating_sub(chunk.at));
            chunk.samples.truncate(left as usize);
            if !chunk.samples.is_empty() {
                on_event(Event::Audio(chunk));
            }
        }
        Event::Device(name) => {
            if last_name.as_ref() != Some(&name) {
                last_name = Some(name.clone());
                on_event(Event::Device(name));
            }
        }
    };

    loop {
        if stop().is_none() && looked.is_none_or(|looked| looked.elapsed() >= LOOK) {
            looked = Some(Instant::now());
            let look = source.look();
            let should_sound = source.should_sound();
            if !should_sound {
                (arrived, sounded) = (Instant::now(), Instant::now());
            }
            let is_mute = sounded.elapsed() > patience;
            if is_mute {
                patience = (patience * 2).min(LONGEST);
            }
            let is_stalled = arrived.max(opened).elapsed() > STALLED;
            if look != Look::Same || open.is_none() || is_stalled || is_mute {
                source.close();
                if let Some(mut outlet) = open.take() {
                    outlet.empty(|packet| {
                        track.push(packet, &mut |chunk| tell(Event::Audio(chunk)));
                        stop().is_none()
                    });
                }
                if look != Look::Gone {
                    // It tries again at the next look.
                    open = source.open().ok();
                }
                (opened, sounded) = (Instant::now(), Instant::now());
            }
            if open.is_none() || arrived.elapsed() > LATE {
                tell(Event::Device(None));
            } else if !should_sound {
                // An app that plays nothing is heard just as well.
                tell(Event::Device(Some(source.name())));
            }
        }
        let is_done = |track: &Track| stop().is_some_and(|stop| track.has_reached(stop));
        let mut is_empty = true;
        if let Some(outlet) = &mut open {
            let (started, name) = (Instant::now(), source.name());
            is_empty = outlet.empty(|packet| {
                arrived = Instant::now();
                tell(Event::Device(Some(name.clone())));
                if packet.samples.iter().any(|sample| *sample != 0.) {
                    (sounded, patience) = (arrived, STALLED);
                }
                track.push(packet, &mut |chunk| tell(Event::Audio(chunk)));
                // A slow callback may not keep this from looking at the device and at the end.
                !is_done(&track) && started.elapsed() < LOOK
            });
        }
        if let Some(stop) = stop()
            && (is_done(&track) || open.is_none() || (is_empty && now() > stop + LAST))
        {
            break;
        }
        if is_empty {
            std::thread::sleep(TICK);
        }
    }
    source.close();
    track.finish(&mut |chunk| tell(Event::Audio(chunk)));
}

#[cfg(test)]
pub mod tests {
    use super::{pipe::tests::deliver, *};
    use std::sync::{Mutex, atomic::AtomicBool};

    /// A made-up device: its number, its rate and its channels.
    pub type Setup = (u32, f64, u32);

    /// Plays made-up devices in real time, 10 milliseconds at a time. The test changes what is there meanwhile.
    pub struct Fake {
        pub there: Arc<Mutex<Option<Setup>>>,
        pub opened: Arc<AtomicU64>,
        /// What a device plays at a moment of [`now`]'s clock. `None` when it delivers nothing.
        pub sound: Arc<dyn Fn(Setup, u64) -> Option<f32> + Send + Sync>,
        pub should_sound: bool,
        open: Option<(Setup, Arc<AtomicBool>, JoinHandle<()>)>,
    }

    impl Fake {
        pub fn new(there: Setup, sound: impl Fn(Setup, u64) -> Option<f32> + Send + Sync + 'static) -> Self {
            let (there, sound) = (Arc::new(Mutex::new(Some(there))), Arc::new(sound));
            Self { there, opened: Arc::default(), sound, should_sound: true, open: None }
        }
    }

    impl Source for Fake {
        fn look(&mut self) -> Look {
            match (*self.there.lock().unwrap(), &self.open) {
                (None, _) => Look::Gone,
                (Some(there), Some((open, ..))) if there == *open => Look::Same,
                _ => Look::Changed,
            }
        }

        fn open(&mut self) -> Result<Outlet, Error> {
            self.opened.fetch_add(1, Ordering::Relaxed);
            let setup = self.there.lock().unwrap().expect("something there");
            let (_, rate, channels) = setup;
            let (mut inlet, outlet) = pipe::pipe(rate);
            let is_on = Arc::new(AtomicBool::new(true));
            let (goes_on, sound) = (is_on.clone(), self.sound.clone());
            let thread = std::thread::spawn(move || {
                let frames = rate as u64 / 100;
                let (start, mut played) = (now(), 0);
                while goes_on.load(Ordering::Relaxed) {
                    let when = |frame: u64| start + (frame as f64 * 1e9 / rate) as u64;
                    let of_frame = |n| sound(setup, when(played + n)).map(|sample| vec![sample; channels as usize]);
                    // Like a real device, it can only deliver what has already sounded.
                    std::thread::sleep(Duration::from_nanos(when(played + frames).saturating_sub(now())));
                    if let Some(samples) = (0..frames).map(of_frame).collect::<Option<Vec<_>>>() {
                        deliver(&mut inlet, when(played), channels, &mut samples.concat());
                    }
                    played += frames;
                }
            });
            self.open = Some((setup, is_on, thread));
            Ok(outlet)
        }

        fn close(&mut self) {
            if let Some((_, is_on, thread)) = self.open.take() {
                is_on.store(false, Ordering::Relaxed);
                thread.join().unwrap();
            }
        }

        fn name(&self) -> String {
            format!("device {}", self.open.as_ref().expect("open").0.0)
        }

        fn should_sound(&self) -> bool {
            self.should_sound
        }
    }

    pub fn wait(milliseconds: u64) {
        std::thread::sleep(Duration::from_millis(milliseconds));
    }

    /// Every device plays its number, so that the test hears which one it was.
    fn number(setup: Setup, _: u64) -> Option<f32> {
        Some(setup.0 as f32 / 10.)
    }

    fn hear(fake: Fake) -> (Hearing, Arc<Mutex<Vec<Event>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let mut hearing = Hearing::new(now());
        hearing.add(fake, move |event| seen.lock().unwrap().push(event));
        (hearing, events)
    }

    pub fn chunks(events: &[Event]) -> Vec<&Chunk> {
        events.iter().filter_map(|event| if let Event::Audio(chunk) = event { Some(chunk) } else { None }).collect()
    }

    /// The last place of the audio that a device gave.
    fn end_of(events: &[Event], device: u32) -> u64 {
        let is_from = |chunk: &&&Chunk| (chunk.level() - device as f32 / 10.).abs() < 0.01;
        chunks(events).iter().filter(is_from).map(|chunk| chunk.end()).max().expect("some audio")
    }

    #[test]
    fn a_device_that_changes_disappears_and_returns_never_ends_the_recording() {
        let fake = Fake::new((1, 44_100., 2), number);
        let there = fake.there.clone();
        let change = |to| *there.lock().unwrap() = to;
        let (hearing, events) = hear(fake);
        wait(500);
        change(Some((2, 24_000., 1)));
        wait(500);
        change(None);
        wait(600);
        change(Some((3, 48_000., 3)));
        wait(500);
        hearing.stop(now());

        let events = events.lock().unwrap();
        let name = |event: &Event| if let Event::Device(name) = event { Some(name.clone()) } else { None };
        let device = |n: u32| Some(format!("device {n}"));
        assert_eq!(events.iter().filter_map(name).collect::<Vec<_>>(), [device(1), device(2), None, device(3)]);
        let chunks = chunks(&events);
        assert!(chunks.windows(2).all(|pair| pair[0].end() <= pair[1].at), "in order");
        // Without a device there is a real gap of at least 0.4 seconds, and time goes on.
        let gap = chunks.windows(2).map(|pair| pair[1].at - pair[0].end()).max().unwrap();
        assert!((6_400..14_400).contains(&gap), "{gap}");
        assert!(end_of(&events, 1) < end_of(&events, 2) && end_of(&events, 2) < end_of(&events, 3));
        assert!((32_000..44_800).contains(&end_of(&events, 3)), "{}", end_of(&events, 3));
    }

    #[test]
    fn the_first_and_the_last_sound_are_heard() {
        let began = now();
        let (hearing, events) = hear(Fake::new((5, 48_000., 1), number));
        wait(300);
        let stopped = now();
        hearing.stop(now());
        let events = events.lock().unwrap();
        let first = chunks(&events)[0];
        // The device started within a few milliseconds, and its very first sample is there.
        assert!(first.at < 1_600 && first.samples[0] > 0.2, "{} {}", first.at, first.samples[0]);
        let end = end_of(&events, 5) as f64 / 16_000.;
        assert!(end >= (stopped - began) as f64 / 1e9 - 0.001, "{end}");
    }

    #[test]
    fn a_broken_device_is_opened_again_and_a_quiet_app_is_left_alone() {
        let started = |sound: fn(Setup, u64) -> Option<f32>, should_sound| {
            let fake = Fake { should_sound, ..Fake::new((1, 48_000., 1), sound) };
            (fake.opened.clone(), hear(fake))
        };
        let nothing = started(|_, _| None, true);
        let zeros = started(|_, _| Some(0.), true);
        let quiet_app = started(|_, _| None, false);
        let working = started(number, true);
        wait(3_600);
        let opened = |(opened, _): &(Arc<AtomicU64>, _)| opened.load(Ordering::Relaxed);
        assert_eq!([opened(&nothing), opened(&zeros), opened(&quiet_app), opened(&working)], [2, 2, 1, 1]);
    }

    #[test]
    fn a_device_that_stops_delivering_is_reported_until_it_really_delivers() {
        let delivers = Arc::new(AtomicBool::new(false));
        let is_on = delivers.clone();
        let sound = move |_, _| is_on.load(Ordering::Relaxed).then_some(0.5);
        let (hearing, events) = hear(Fake::new((1, 48_000., 1), sound));
        let names = || {
            let name = |event: &Event| if let Event::Device(name) = event { Some(name.clone()) } else { None };
            events.lock().unwrap().iter().filter_map(name).collect::<Vec<_>>()
        };
        // It opens, and is opened again after three seconds, and still nothing comes.
        wait(3_500);
        assert_eq!(names(), [None]);
        delivers.store(true, Ordering::Relaxed);
        wait(300);
        let device = Some("device 1".to_string());
        assert_eq!(names(), [None, device.clone()]);
        delivers.store(false, Ordering::Relaxed);
        wait(2_500);
        assert_eq!(names(), [None, device, None]);
        drop(hearing);
    }

    #[test]
    fn a_silent_device_is_not_a_broken_one() {
        let (_hearing, events) = hear(Fake::new((1, 48_000., 1), |_, _| Some(0.)));
        wait(3_500);
        let events = events.lock().unwrap();
        assert_eq!(events.iter().filter(|event| matches!(event, Event::Device(_))).count(), 1);
    }

    #[test]
    fn a_slow_reader_neither_blocks_the_stop_nor_records_past_it() {
        let began = now();
        let (end, slow_end) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let (still_there, ended) = std::sync::mpsc::channel::<()>();
        let seen = slow_end.clone();
        let mut hearing = Hearing::new(began);
        hearing.add(Fake::new((1, 48_000., 1), number), move |event| {
            let _ = &still_there;
            if let Event::Audio(chunk) = event {
                seen.store(chunk.end(), Ordering::Relaxed);
                wait(25);
            }
        });
        wait(500);
        end.store(now(), Ordering::Relaxed);
        let (dropped, is_dropped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(hearing);
            let _ = dropped.send(());
        });
        assert!(is_dropped.recv_timeout(Duration::from_millis(100)).is_ok(), "dropping it waits for the reader");
        // Half a second of sound takes this reader more than one.
        assert_eq!(ended.recv_timeout(Duration::from_secs(4)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
        let place = (end.load(Ordering::Relaxed) - began) as f64 * 16_000. / 1e9;
        let off = slow_end.load(Ordering::Relaxed) as f64 - place;
        // The stop came a moment after `end` was noted.
        assert!((-1. ..80.).contains(&off), "{off} samples past the stop");
    }
}
