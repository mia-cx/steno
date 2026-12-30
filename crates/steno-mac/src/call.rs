//! Both sides of a call: the microphone, and the sound of one app such as Teams or a browser. Hearing an app needs
//! macOS 15.
use crate::{
    Error, microphone, permissions,
    sound::{Chunk, Event as Heard, Hearing, loudness::Loudness},
};
use echo::Echo;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_foundation::{NSActivityOptions, NSObjectProtocol, NSProcessInfo, NSString};
use std::sync::{Arc, Mutex, PoisonError};

mod apps;
pub(crate) mod echo;
mod tap;

/// Hears one process, for a test with a program of our own.
#[doc(hidden)]
pub fn hear_process(pid: i32, on_event: impl FnMut(Heard) + Send + 'static) -> Result<impl Sized, Error> {
    permissions::check_app_sound()?;
    let find = move || apps::processes().into_iter().filter(|process| process.pid == pid).collect();
    let mut hearing = Hearing::new(now());
    hearing.add(tap::AppSound::from(Box::new(|| "a test".into()), Box::new(find)), on_event);
    Ok(hearing)
}
/// Now, on the clock of every recording, in nanoseconds. A click has to be timed on this one as well, so that it falls
/// between the right two samples.
pub use crate::sound::pipe::now;
/// The place of a moment in a recording that began at the first one.
pub use crate::sound::track::place;
pub use apps::{App, Sound, apps};
pub(crate) use tap::make_macos_ask;

/// What a Call hears. Every place in it counts from the same moment, so the same place in two Sources was heard at the
/// same time.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The microphone as it is. This is what gets recorded.
    Microphone(Heard),
    /// What the app plays.
    App(Heard),
    /// The microphone for speech models: without the app's sound in it, and louder when it was too quiet. It has the
    /// same places as the microphone and comes a moment later.
    Voice(Chunk),
    /// Whether the call app made the microphone almost silent for everybody else.
    IsTooQuiet(bool),
}

/// A Call that is being recorded. The Mac doesn't go to sleep by itself meanwhile. When this is dropped, both sides end
/// at that moment. Nothing waits for the last of it: the callback goes away after that.
pub struct Recording {
    began: u64,
    hearing: Option<Hearing>,
    awake: Awake,
}

/// Keeps the Mac awake until it is given back.
struct Awake(Retained<ProtocolObject<dyn NSObjectProtocol>>);

// SAFETY: it is only a receipt, and macOS takes it back on any thread.
unsafe impl Send for Awake {}

impl Recording {
    /// Hears the microphone with this ID, or the Mac's default input, and the app with this bundle ID. Without an app
    /// it is a call in one room. The app may start, quit and return at any time, and no trouble ends the recording.
    ///
    /// The callback runs on other threads, one call at a time. It fails when a permission is missing, so that macOS
    /// never asks in the middle of a call. Ask with [`permissions`](crate::permissions) before.
    pub fn start(
        microphone: Option<String>,
        app: Option<String>,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> Result<Self, Error> {
        let began = now();
        if permissions::microphone() != permissions::Microphone::Allowed {
            return Err(Error::NoMicrophonePermission);
        }
        if app.is_some() {
            permissions::check_app_sound()?;
        }
        let microphone = microphone::Microphone::new(microphone);
        Ok(Self::hear(began, microphone, app.map(tap::AppSound::new), on_event))
    }

    fn hear(
        began: u64,
        microphone: impl crate::sound::Source,
        app: Option<impl crate::sound::Source>,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> Self {
        let echo = app.is_some().then(Echo::new);
        let voice = Voice { loudness: Loudness::default(), echo, on_event: Box::new(on_event) };
        let voice = Arc::new(Mutex::new(voice));
        let lock = |voice: &Arc<Mutex<Voice>>| {
            let voice = voice.clone();
            move |event, hear: fn(&mut Voice, Heard)| {
                hear(&mut voice.lock().unwrap_or_else(PoisonError::into_inner), event);
            }
        };
        let (of_microphone, of_app) = (lock(&voice), lock(&voice));
        let mut hearing = Hearing::new(began);
        hearing.add(microphone, move |event| of_microphone(event, Voice::microphone));
        if let Some(app) = app {
            hearing.add(app, move |event| of_app(event, Voice::app));
        }
        let reason = NSString::from_str("recording a call");
        let awake =
            NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiated, &reason);
        Self { began, hearing: Some(hearing), awake: Awake(awake) }
    }

    /// The moment that every place counts from, on the clock of [`now`].
    pub fn began(&self) -> u64 {
        self.began
    }

    /// Ends both sides at this moment, and waits until everything has come out. That takes up to 0.2 seconds, or as long
    /// as the callback needs for what it still gets, so don't call this on the main thread. Sound from after a moment that
    /// has passed can be out already.
    pub fn stop(mut self, at: u64) {
        if let Some(hearing) = self.hearing.take() {
            hearing.stop(at);
        }
    }
}

/// How much sound [`clear_again`] needs from before the part that counts, to learn the room and the volume: 10 seconds.
pub const LEARNS: u64 = 160_000;

/// The microphone as [`Event::Voice`] has it, made once more from what was recorded. Both sides start at the same moment.
pub fn clear_again(microphone: &[f32], app: &[f32]) -> Vec<f32> {
    /// 0.1 seconds, about as the sound comes in.
    const STEP: usize = 1_600;
    let (mut loudness, mut echo) = (Loudness::default(), Echo::new());
    let mut clear = Vec::with_capacity(microphone.len());
    for start in (0..microphone.len()).step_by(STEP) {
        let piece = |side: &[f32]| Chunk {
            at: start as u64,
            samples: side.get(start..).unwrap_or_default().iter().take(STEP).copied().collect(),
        };
        let was_quiet = loudness.is_quiet();
        let louder = loudness.raise(&piece(microphone));
        // The canceller looks a little ahead in the app's sound, so that goes first.
        let first = echo.hear_app(&piece(app));
        let then = echo.hear_microphone(&louder, loudness.is_quiet() != was_quiet);
        clear.extend(first.into_iter().chain(then.into_iter().flatten()).flat_map(|chunk| chunk.samples));
    }
    clear.extend(echo.finish().into_iter().flat_map(|chunk| chunk.samples));
    clear
}

impl Drop for Recording {
    fn drop(&mut self) {
        // SAFETY: it comes from `beginActivityWithOptions_reason`, and this is the only place that gives it back.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.awake.0) };
    }
}

/// Makes the copy for the models while both Sources pass through. Each has a share in it, so it goes away after the last
/// of both.
struct Voice {
    loudness: Loudness,
    /// `None` without an app, because then nothing plays.
    echo: Option<Echo>,
    on_event: Box<dyn FnMut(Event) + Send>,
}

impl Drop for Voice {
    fn drop(&mut self) {
        // After a panic in the callback, it isn't called again.
        if !std::thread::panicking() {
            let voice = self.echo.as_mut().and_then(Echo::finish);
            self.speak(voice);
        }
    }
}

impl Voice {
    fn microphone(&mut self, heard: Heard) {
        let chunk = if let Heard::Audio(chunk) = &heard { Some(chunk.clone()) } else { None };
        (self.on_event)(Event::Microphone(heard));
        let Some(chunk) = chunk else { return };
        let was_quiet = self.loudness.is_quiet();
        // Louder first, because the echo canceller doesn't follow such soft sound.
        let louder = self.loudness.raise(&chunk);
        let has_changed = self.loudness.is_quiet() != was_quiet;
        if has_changed {
            (self.on_event)(Event::IsTooQuiet(!was_quiet));
        }
        let voices = match &mut self.echo {
            Some(echo) => echo.hear_microphone(&louder, has_changed),
            None => [Some(louder), None],
        };
        voices.into_iter().for_each(|voice| self.speak(voice));
    }

    fn app(&mut self, heard: Heard) {
        let voice = match (&heard, &mut self.echo) {
            (Heard::Audio(chunk), Some(echo)) => echo.hear_app(chunk),
            _ => None,
        };
        (self.on_event)(Event::App(heard));
        self.speak(voice);
    }

    fn speak(&mut self, voice: Option<Chunk>) {
        if let Some(voice) = voice {
            (self.on_event)(Event::Voice(voice));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        echo::tests::{decibels, energy, room, share, speech},
        *,
    };
    use crate::sound::tests::{Fake, chunks, wait};

    /// A device in a room of its own that plays these 16 kHz samples from `began` on.
    fn plays(samples: Vec<f32>, began: u64, device: (u32, f64, u32)) -> Fake {
        Fake::new(device, move |_, time| {
            let place = time.saturating_sub(began) as f64 * 16_000. / 1e9;
            let (whole, part) = (place as usize, place.fract() as f32);
            let at = |n: usize| samples.get(n).copied().unwrap_or(0.);
            Some(at(whole) + (at(whole + 1) - at(whole)) * part)
        })
    }

    /// One line of samples from the start, with silence where nothing was heard.
    fn line(chunks: &[&Chunk]) -> Vec<f32> {
        let mut line = vec![0.; chunks.last().map_or(0, |chunk| chunk.end() as usize)];
        chunks.iter().for_each(|chunk| line[chunk.at as usize..chunk.end() as usize].copy_from_slice(&chunk.samples));
        line
    }

    #[test]
    fn both_sides_share_one_line_of_time_and_the_echo_goes() {
        const SECOND: usize = 16_000;
        const DELAY: usize = 100 * 16;
        let app = speech(1, 9);
        // A call app made the microphone 40 dB quieter, and its speakers are heard in it.
        let mut person = speech(2, 9);
        person[..6 * SECOND].fill(0.);
        let quiet = |sample: f32| sample * 0.01;
        let echo = room(&app, DELAY);
        let heard: Vec<f32> = echo.iter().zip(&person).map(|(echo, person)| quiet(echo + person) + 1e-6).collect();

        let began = now();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let microphone = plays(heard.clone(), began, (1, 48_000., 3));
        let of_app = plays(app.clone(), began, (2, 44_100., 2));
        let app_there = of_app.there.clone();
        let recording = Recording::hear(began, microphone, Some(of_app), move |event| seen.lock().unwrap().push(event));
        wait(7_500);
        // The app quits, and the microphone goes on.
        *app_there.lock().unwrap() = None;
        wait(700);
        recording.stop(now());

        let events = std::mem::take(&mut *events.lock().unwrap());
        let (mut of_microphone, mut of_app, mut voice, mut quiets) = (vec![], vec![], vec![], vec![]);
        for event in events {
            match event {
                Event::Microphone(heard) => of_microphone.push(heard),
                Event::App(heard) => of_app.push(heard),
                Event::Voice(chunk) => voice.push(chunk),
                Event::IsTooQuiet(is_quiet) => quiets.push(is_quiet),
            }
        }
        assert_eq!(quiets, [true]);
        assert!(of_app.contains(&Heard::Device(None)));

        // What was played at some place is found at that place, in both Sources.
        let (raw, played) = (line(&chunks(&of_microphone)), line(&chunks(&of_app)));
        let middle = 3 * SECOND..5 * SECOND;
        for (heard, truth) in [(&raw, &heard), (&played, &app)] {
            assert!((share(&heard[middle.clone()], &truth[middle.clone()]) - 1.).abs() < 0.1);
            let off: Vec<f32> = middle.clone().map(|n| heard[n] - truth[n]).collect();
            assert!(decibels(energy(&off) / energy(&truth[middle.clone()])) < -10.);
        }

        // The copy for the models is whole, and as long as the microphone.
        assert!(voice.windows(2).all(|pair| pair[0].end() == pair[1].at));
        assert_eq!(voice.last().unwrap().end(), raw.len() as u64);
        let voice = line(&voice.iter().collect::<Vec<_>>());
        // Next to how loud the person comes out, the echo is far away, though it was as loud in the room.
        let (alone, both) = (4 * SECOND..6 * SECOND, 6 * SECOND + SECOND / 2..7 * SECOND + SECOND / 4);
        let was = energy(&echo[alone.clone()]) / energy(&person[both.clone()]);
        let is = energy(&voice[alone]) / energy(&voice[both]);
        println!("the echo is {:.0} dB softer next to the person", decibels(was / is));
        assert!(decibels(was / is) > 20.);
    }

    #[test]
    fn without_an_app_the_voice_is_the_microphone() {
        let began = now();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let microphone = plays(speech(2, 1), began, (1, 16_000., 1));
        let recording = Recording::hear(began, microphone, None::<Fake>, move |event| seen.lock().unwrap().push(event));
        wait(600);
        recording.stop(now());
        let events = events.lock().unwrap();
        let heard =
            |event: &Event| if let Event::Microphone(Heard::Audio(chunk)) = event { Some(chunk.clone()) } else { None };
        let voice = |event: &Event| if let Event::Voice(chunk) = event { Some(chunk.clone()) } else { None };
        let (heard, voice): (Vec<_>, Vec<_>) =
            (events.iter().filter_map(heard).collect(), events.iter().filter_map(voice).collect());
        assert!(!heard.is_empty() && heard == voice);
    }

    #[test]
    fn both_sides_end_at_the_same_moment() {
        let began = now();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let of_app = plays(vec![0.3; 32_000], began, (2, 44_100., 2));
        let microphone = plays(vec![0.2; 32_000], began, (1, 48_000., 1));
        let recording = Recording::hear(began, microphone, Some(of_app), move |event| seen.lock().unwrap().push(event));
        wait(600);
        recording.stop(now());
        let events = events.lock().unwrap();
        let end = |of: fn(&Event) -> Option<&Chunk>| events.iter().filter_map(of).map(Chunk::end).max();
        let microphone =
            end(|event| if let Event::Microphone(Heard::Audio(chunk)) = event { Some(chunk) } else { None });
        let app = end(|event| if let Event::App(Heard::Audio(chunk)) = event { Some(chunk) } else { None });
        let voice = end(|event| if let Event::Voice(chunk) = event { Some(chunk) } else { None });
        assert!(microphone.is_some() && microphone == app && voice == microphone, "{microphone:?} {app:?} {voice:?}");
    }

    #[test]
    fn the_echo_goes_from_a_recording_too() {
        const SECOND: usize = 16_000;
        let (app, mut person) = (speech(1, 16), speech(2, 16));
        person[..14 * SECOND].fill(0.);
        let echo = room(&app, 100 * 16);
        let heard: Vec<f32> = echo.iter().zip(&person).map(|(echo, person)| echo + person + 1e-4).collect();
        let clear = clear_again(&heard, &app);
        assert_eq!(clear.len(), heard.len());
        let (alone, both) = (10 * SECOND..14 * SECOND, 14 * SECOND + SECOND / 2..16 * SECOND);
        assert!(decibels(energy(&echo[alone.clone()]) / energy(&clear[alone])) > 20.);
        assert!(share(&clear[both.clone()], &person[both]) > 0.8);
    }
}
