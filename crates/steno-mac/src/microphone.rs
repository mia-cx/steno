//! The microphone as 16 kHz mono, whatever the device does.
use crate::{Error, permissions};
use device::{Inlet, Outlet, Setup, Stream};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use track::Track;

mod device;
mod track;

pub use device::{Device, devices};

/// Some audio, as mono samples from -1 to 1 at 16 kHz.
#[derive(Clone, Debug, PartialEq)]
pub struct Chunk {
    /// The place of the first sample, counted from the moment that the recording started. It follows the last chunk,
    /// unless audio is missing: before the device got going, while it was gone, or while the Mac slept.
    pub at: u64,
    pub samples: Vec<f32>,
}

impl Chunk {
    /// How loud it is, from 0 to 1, for the meter. This is the root mean square.
    pub fn level(&self) -> f32 {
        (self.samples.iter().map(|sample| sample * sample).sum::<f32>() / self.samples.len().max(1) as f32).sqrt()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Audio(Chunk),
    /// The name of the device that is heard from now on. `None` when there is no microphone. Steno then keeps looking.
    Device(Option<String>),
}

/// The microphone while it is open. macOS shows its orange dot for exactly this long.
pub struct Recording {
    /// The moment to stop at, on [`device::now`]'s clock. 0 while it goes on.
    stop_at: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

impl Recording {
    /// Starts to hear the device with this ID, or the Mac's default input. When the chosen one is gone, the default
    /// takes over until it is back. No change of device ever ends the recording.
    ///
    /// Call this at the key press itself, because time counts from here. The callback runs on a thread of its own.
    pub fn start(device: Option<String>, on_event: impl FnMut(Event) + Send + 'static) -> Result<Self, Error> {
        let began = device::now();
        if permissions::microphone() != permissions::Microphone::Allowed {
            return Err(Error::NoMicrophonePermission);
        }
        Ok(Self::run(began, move || device::find(device.as_deref()), Stream::open, on_event))
    }

    fn run<S>(
        began: u64,
        find: impl FnMut() -> Option<Setup> + Send + 'static,
        open: impl FnMut(&Setup, Inlet) -> Result<S, Error> + Send + 'static,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> Self {
        let stop_at = Arc::new(AtomicU64::new(0));
        let stop = stop_at.clone();
        let thread = std::thread::spawn(move || record(began, &stop, find, open, on_event));
        Self { stop_at, thread: Some(thread) }
    }

    /// Stops, once everything that was said until now has come out. Takes up to 0.2 seconds.
    pub fn stop(self) {}
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop_at.store(device::now(), Ordering::Relaxed);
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
/// A working microphone delivers in a silent room too, so after this long without any, it is opened again.
const STALLED: Duration = Duration::from_secs(3);
/// How long the last samples may take to arrive, in nanoseconds.
const LAST: u64 = 200_000_000;

fn record<S>(
    began: u64,
    stop_at: &AtomicU64,
    mut find: impl FnMut() -> Option<Setup>,
    mut open: impl FnMut(&Setup, Inlet) -> Result<S, Error>,
    mut on_event: impl FnMut(Event),
) {
    let mut track = Track::new(began);
    let mut using: Option<(Setup, S, Outlet)> = None;
    let mut name = None;
    let mut looked: Option<Instant> = None;
    let mut heard = Instant::now();
    loop {
        if looked.is_none_or(|looked| looked.elapsed() >= LOOK) {
            looked = Some(Instant::now());
            let found = find();
            let is_same = using.as_ref().is_some_and(|(setup, ..)| Some(setup) == found.as_ref());
            if !is_same || heard.elapsed() > STALLED {
                if let Some((_, stream, mut outlet)) = using.take() {
                    drop(stream);
                    let mut on_audio = |chunk| on_event(Event::Audio(chunk));
                    outlet.empty(|packet| track.push(packet, &mut on_audio));
                }
                using = found.and_then(|setup| {
                    let (inlet, outlet) = device::pipe(setup.rate);
                    // It tries again at the next look.
                    open(&setup, inlet).ok().map(|stream| (setup, stream, outlet))
                });
                heard = Instant::now();
                let now = using.as_ref().map(|(setup, ..)| setup.name.clone());
                if name.as_ref() != Some(&now) {
                    on_event(Event::Device(now.clone()));
                    name = Some(now);
                }
            }
        }
        if let Some((.., outlet)) = &mut using {
            outlet.empty(|packet| {
                heard = Instant::now();
                track.push(packet, &mut |chunk| on_event(Event::Audio(chunk)));
            });
        }
        let stop = stop_at.load(Ordering::Relaxed);
        if stop != 0 && (track.has_reached(stop) || using.is_none() || device::now() > stop + LAST) {
            break;
        }
        std::thread::sleep(TICK);
    }
    track.finish(&mut |chunk| on_event(Event::Audio(chunk)));
}

#[cfg(test)]
mod tests {
    use super::{device::tests::deliver, *};
    use std::sync::{Mutex, atomic::AtomicBool};

    /// A made-up device that delivers one steady value in real time, 10 milliseconds at a time.
    struct Fake {
        is_on: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Fake {
        fn open(setup: &Setup, mut inlet: Inlet) -> Result<Self, Error> {
            let is_on = Arc::new(AtomicBool::new(true));
            let (goes_on, channels, rate) = (is_on.clone(), setup.channels, setup.rate);
            // Its number is the value it plays, so that the test hears which device it was.
            let value = setup.device as f32 / 10.;
            let thread = std::thread::spawn(move || {
                let frames = rate as usize / 100;
                let mut time = device::now();
                while goes_on.load(Ordering::Relaxed) {
                    deliver(&mut inlet, time, channels, &mut vec![value; frames * channels as usize]);
                    time += frames as u64 * 1_000_000_000 / rate as u64;
                    std::thread::sleep(Duration::from_nanos(time.saturating_sub(device::now())));
                }
            });
            Ok(Self { is_on, thread: Some(thread) })
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.is_on.store(false, Ordering::Relaxed);
            self.thread.take().unwrap().join().unwrap();
        }
    }

    fn setup(device: u32, rate: f64, channels: u32) -> Option<Setup> {
        Some(Setup { device, name: format!("device {device}"), rate, channels })
    }

    fn wait(milliseconds: u64) {
        std::thread::sleep(Duration::from_millis(milliseconds));
    }

    /// The loudest and the last place of the audio that a device gave.
    fn end_of(events: &[Event], device: u32) -> u64 {
        let is_from = |chunk: &&Chunk| (chunk.level() - device as f32 / 10.).abs() < 0.01;
        let chunks = events.iter().filter_map(|event| if let Event::Audio(chunk) = event { Some(chunk) } else { None });
        chunks.filter(is_from).map(|chunk| chunk.at + chunk.samples.len() as u64).max().expect("some audio")
    }

    #[test]
    fn a_device_that_changes_disappears_and_returns_never_ends_the_recording() {
        let now_there = Arc::new(Mutex::new(setup(1, 44_100., 2)));
        let events = Arc::new(Mutex::new(Vec::new()));
        let (there, seen) = (now_there.clone(), events.clone());
        let find = move || there.lock().unwrap().clone();
        let recording = Recording::run(device::now(), find, Fake::open, move |event| seen.lock().unwrap().push(event));
        let change = |to| *now_there.lock().unwrap() = to;
        wait(500);
        change(setup(2, 24_000., 1));
        wait(500);
        change(None);
        wait(600);
        change(setup(3, 48_000., 3));
        wait(500);
        recording.stop();

        let events = events.lock().unwrap();
        let name = |event: &Event| if let Event::Device(name) = event { Some(name.clone()) } else { None };
        let device = |n: u32| Some(format!("device {n}"));
        assert_eq!(events.iter().filter_map(name).collect::<Vec<_>>(), [device(1), device(2), None, device(3)]);
        let chunks: Vec<_> = events
            .iter()
            .filter_map(|event| if let Event::Audio(chunk) = event { Some(chunk) } else { None })
            .collect();
        assert!(chunks.windows(2).all(|pair| pair[0].at + pair[0].samples.len() as u64 <= pair[1].at), "in order");
        // Without a device there is a real gap of at least 0.4 seconds, and time goes on.
        let gap = chunks.windows(2).map(|pair| pair[1].at - pair[0].at - pair[0].samples.len() as u64).max().unwrap();
        assert!((6_400..14_400).contains(&gap), "{gap}");
        assert!(end_of(&events, 1) < end_of(&events, 2) && end_of(&events, 2) < end_of(&events, 3));
        assert!((32_000..44_800).contains(&end_of(&events, 3)), "{}", end_of(&events, 3));
    }

    #[test]
    fn the_first_and_the_last_sound_are_heard() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let began = device::now();
        let recording =
            Recording::run(began, || setup(5, 48_000., 1), Fake::open, move |event| seen.lock().unwrap().push(event));
        wait(300);
        let stopped = device::now();
        recording.stop();
        let events = events.lock().unwrap();
        let Event::Audio(first) = &events[1] else { panic!("audio after the device's name") };
        // The device started within a few milliseconds, and its very first sample is there.
        assert!(first.at < 1_600 && first.samples[0] > 0.2, "{} {}", first.at, first.samples[0]);
        let end = end_of(&events, 5) as f64 / 16_000.;
        assert!(end >= (stopped - began) as f64 / 1e9 - 0.001, "{end}");
    }

    #[test]
    fn a_device_that_falls_silent_is_opened_again() {
        let opened = Arc::new(AtomicU64::new(0));
        let count = opened.clone();
        // It holds the pipe open and never delivers.
        let open = move |_: &Setup, inlet| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(Mutex::new(inlet))
        };
        let recording = Recording::run(device::now(), || setup(1, 48_000., 1), open, |_| {});
        wait(3_600);
        recording.stop();
        assert_eq!(opened.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn looking_at_the_microphones_opens_none() {
        // It depends on the Mac which ones there are, but each has a name and an ID.
        assert!(devices().iter().all(|device| !device.id.is_empty() && !device.name.is_empty()));
    }
}
