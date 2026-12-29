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
    /// The name of the microphone or the app that is heard from now on. `None` when it isn't there. Steno then keeps
    /// looking.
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

/// A Source that is being heard. It ends when dropped, once everything until that moment has come out. That takes up to
/// 0.2 seconds.
pub struct Hearing {
    /// The moment to stop at, on [`now`]'s clock. 0 while it goes on.
    stop_at: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

impl Hearing {
    /// Time counts from `began`, on [`now`]'s clock.
    pub fn start(began: u64, source: impl Source, on_event: impl FnMut(Event) + Send + 'static) -> Self {
        let stop_at = Arc::new(AtomicU64::new(0));
        let stop = stop_at.clone();
        let thread = std::thread::spawn(move || hear(began, &stop, source, on_event));
        Self { stop_at, thread: Some(thread) }
    }
}

impl Drop for Hearing {
    fn drop(&mut self) {
        self.stop_at.store(now(), Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // It only panics when the callback does, and that is not a reason to panic here as well.
            let _ = thread.join();
        }
    }
}

/// How often the samples are picked up.
const TICK: Duration = Duration::from_millis(20);
/// How often it looks whether the device is the same still. Asking is simpler than following Core Audio's notices, and
/// it also works after Core Audio itself starts again.
const LOOK: Duration = Duration::from_millis(200);
/// A working device delivers in a silent room too, so after this long without any, it is opened again.
const STALLED: Duration = Duration::from_secs(3);
/// A device can also break in a way that gives nothing but zeros. Real silence looks the same, so each time it doesn't
/// help, it waits twice as long before the next try, up to this.
const LONGEST: Duration = Duration::from_secs(60);
/// How long the last samples may take to arrive, in nanoseconds.
const LAST: u64 = 200_000_000;

fn hear(began: u64, stop_at: &AtomicU64, mut source: impl Source, mut on_event: impl FnMut(Event)) {
    let mut track: Track = Track::new(began);
    let mut open: Option<Outlet> = None;
    let mut name = None;
    let mut looked: Option<Instant> = None;
    let (mut delivered, mut sounded, mut patience) = (Instant::now(), Instant::now(), STALLED);
    loop {
        if looked.is_none_or(|looked| looked.elapsed() >= LOOK) {
            looked = Some(Instant::now());
            let look = source.look();
            if !source.should_sound() {
                (delivered, sounded) = (Instant::now(), Instant::now());
            }
            let is_mute = sounded.elapsed() > patience;
            if is_mute {
                patience = (patience * 2).min(LONGEST);
            }
            let is_broken = open.is_none() || delivered.elapsed() > STALLED || is_mute;
            if look != Look::Same || is_broken {
                source.close();
                if let Some(mut outlet) = open.take() {
                    outlet.empty(|packet| track.push(packet, &mut |chunk| on_event(Event::Audio(chunk))));
                }
                if look != Look::Gone {
                    // It tries again at the next look.
                    open = source.open().ok();
                }
                (delivered, sounded) = (Instant::now(), Instant::now());
                let now = open.is_some().then(|| source.name());
                if name.as_ref() != Some(&now) {
                    on_event(Event::Device(now.clone()));
                    name = Some(now);
                }
            }
        }
        if let Some(outlet) = &mut open {
            outlet.empty(|packet| {
                delivered = Instant::now();
                if packet.samples.iter().any(|sample| *sample != 0.) {
                    (sounded, patience) = (delivered, STALLED);
                }
                track.push(packet, &mut |chunk| on_event(Event::Audio(chunk)));
            });
        }
        let stop = stop_at.load(Ordering::Relaxed);
        if stop != 0 && (track.has_reached(stop) || open.is_none() || now() > stop + LAST) {
            break;
        }
        std::thread::sleep(TICK);
    }
    source.close();
    track.finish(&mut |chunk| on_event(Event::Audio(chunk)));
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
                    if let Some(samples) = (0..frames).map(of_frame).collect::<Option<Vec<_>>>() {
                        deliver(&mut inlet, when(played), channels, &mut samples.concat());
                    }
                    played += frames;
                    std::thread::sleep(Duration::from_nanos(when(played).saturating_sub(now())));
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
        (Hearing::start(now(), fake, move |event| seen.lock().unwrap().push(event)), events)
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
        drop(hearing);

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
        drop(hearing);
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
}
