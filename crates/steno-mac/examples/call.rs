//! Records a real call, which no test may do:
//!
//! scripts/cargo run -p steno-mac --example call                      lists the apps, the likeliest first
//! scripts/cargo run -p steno-mac --example call com.hnc.Discord 60   records the microphone and Discord for a minute
//!
//! It asks for the permissions that are missing, and macOS counts it as part of the terminal. Once a second it prints how
//! loud everything is, and what changed. Afterwards a temporary folder, which it names, holds `microphone.wav`,
//! `app.wav` and `voice.wav`, which start at the same moment. The last one is what a speech model would hear.
use std::{
    io::Write,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use steno_mac::{
    call::{Event, Recording, apps},
    microphone::{Chunk, Event as Heard},
    permissions::{self, AppSound, Microphone, Permissions},
};

/// Everything that one of the three said, with silence in its gaps.
#[derive(Default)]
struct Line {
    samples: Vec<f32>,
    /// How much of it was printed.
    printed: usize,
}

impl Line {
    fn add(&mut self, name: &str, chunk: &Chunk) {
        let gap = chunk.at as usize - self.samples.len();
        if gap > 0 {
            println!("{name}: nothing for {} ms", gap / 16);
        }
        self.samples.resize(chunk.at as usize, 0.);
        self.samples.extend(&chunk.samples);
    }

    /// The loudness since the last time, in decibels.
    fn loudness(&mut self) -> f32 {
        let new = Chunk { at: 0, samples: self.samples[self.printed..].to_vec() };
        self.printed = self.samples.len();
        20. * new.level().max(1e-6).log10()
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        let size = self.samples.len() as u32 * 4;
        let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
        file.write_all(b"RIFF")?;
        file.write_all(&(36 + size).to_le_bytes())?;
        file.write_all(b"WAVEfmt \x10\0\0\0\x03\0\x01\0")?;
        file.write_all(&16_000u32.to_le_bytes())?;
        file.write_all(&64_000u32.to_le_bytes())?;
        file.write_all(b"\x04\0\x20\0data")?;
        file.write_all(&size.to_le_bytes())?;
        self.samples.iter().try_for_each(|sample| file.write_all(&sample.to_le_bytes()))
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let Some(app) = arguments.next() else {
        apps().iter().for_each(|app| println!("{:?}\t{}\t{}", app.sound, app.id, app.name));
        return Ok(());
    };
    let seconds: u64 = arguments.next().map_or(Ok(60), |seconds| seconds.parse())?;

    let now = Permissions::now();
    println!("{now:?}");
    if now.microphone == Microphone::NotAsked {
        permissions::ask_for_microphone();
    }
    if now.app_sound == AppSound::NotAsked {
        permissions::ask_for_app_sound();
    }
    while Permissions::now().microphone == Microphone::NotAsked || Permissions::now().app_sound == AppSound::NotAsked {
        std::thread::sleep(Duration::from_secs(1));
    }

    let lines = Arc::new(Mutex::new([Line::default(), Line::default(), Line::default()]));
    let heard = lines.clone();
    let recording = Recording::start(None, Some(app), move |event| {
        let [microphone, app, voice] = &mut *heard.lock().unwrap();
        match event {
            Event::Microphone(Heard::Audio(chunk)) => microphone.add("microphone", &chunk),
            Event::App(Heard::Audio(chunk)) => app.add("app", &chunk),
            Event::Voice(chunk) => voice.add("voice", &chunk),
            Event::Microphone(Heard::Device(name)) => println!("microphone: {}", name.as_deref().unwrap_or("gone")),
            Event::App(Heard::Device(name)) => println!("app: {}", name.as_deref().unwrap_or("not playing")),
            Event::IsTooQuiet(true) => println!("the call app made the microphone almost silent"),
            Event::IsTooQuiet(false) => println!("the microphone is as loud as it should be again"),
        }
    })?;
    for second in 1..=seconds {
        std::thread::sleep(Duration::from_secs(1));
        let [microphone, app, voice] = &mut *lines.lock().unwrap();
        let [microphone, app, voice] = [microphone, app, voice].map(Line::loudness);
        println!("{second:4} s   microphone {microphone:4.0} dB   app {app:4.0} dB   voice {voice:4.0} dB");
    }
    recording.stop(steno_mac::call::now());

    // Not in the project, where somebody could commit a private call.
    let folder = std::env::temp_dir().join("steno-call");
    std::fs::create_dir_all(&folder)?;
    let lines = lines.lock().unwrap();
    for (line, name) in lines.iter().zip(["microphone.wav", "app.wav", "voice.wav"]) {
        line.save(&folder.join(name))?;
    }
    println!("saved in {}", folder.canonicalize()?.display());
    Ok(())
}
