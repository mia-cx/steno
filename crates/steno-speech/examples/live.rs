//! Plays a WAV file as if it were live, and prints words with their Speakers, the delay and what it costs.
//!
//! ```sh
//! scripts/cargo run --release -p steno-speech --example live -- meeting.wav <folder with models> [settings]
//! ```
//!
//! Settings: `short` for 0.56 seconds of delay instead of 1.12, a language such as `nl`, `alone` for one person, `two`
//! for a second stream with the same sound, `fast` to not wait for the sound, and `json` to print the turns for a script
//! instead of for people. The path of a `.gguf` file takes another model for the words. It gets the models it misses first.

use std::{
    ops::ControlFlow,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

use serde_json::json;
use steno_core::{
    SAMPLE_RATE,
    transcript::{SourceId, Transcript, Turn},
    turns::Turns,
};
use steno_speech::{Beginning, Company, Delay, Listener, ModelFile, Settings, download};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Samples that arrive at a time, 0.1 seconds.
const ARRIVING: usize = SAMPLE_RATE as usize / 10;

fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [sound, folder, settings @ ..] = &arguments[..] else { return Err("live <wav> <models> [settings]".into()) };
    let has = |name: &str| settings.iter().any(|setting| setting == name);
    let language = settings.iter().find(|setting| setting.len() == 2).map(String::as_str);
    let delay = if has("short") { Delay::Short } else { Delay::Long };
    let samples = read(Path::new(sound))?;
    let get = |file: ModelFile| {
        let percent = |bytes| {
            eprint!("\r{} {}%", file.name(), bytes * 100 / file.bytes);
            ControlFlow::Continue(())
        };
        download(&file, Path::new(folder), percent)
    };

    let other = settings.iter().find(|setting| setting.ends_with(".gguf"));
    let words = other.map_or_else(|| get(ModelFile::WORDS), |other| Ok(other.into()))?;
    let (company, mut turns) = if has("alone") {
        (Company::Alone { voice: get(ModelFile::VOICE)? }, Turns::one_person(SourceId(0)))
    } else {
        (Company::Several { speakers: get(ModelFile::SPEAKERS)? }, Turns::new(SourceId(0)))
    };
    let settings =
        Settings { words, delay, spoken: language.into_iter().map(Into::into).collect(), terms: Vec::new(), company };

    let start = Instant::now();
    let start_of_sound = Beginning { audio: 0, words_heard: 0, words: 0 };
    let mut listener = Listener::start(SourceId(0), &settings, start_of_sound)?;
    let loaded = start.elapsed();
    let mut second = has("two").then(|| Listener::start(SourceId(1), &settings, start_of_sound)).transpose()?;

    let before = Cost::now()?;
    let mut transcript = Transcript::default();
    let mut delays = Vec::new();
    let mut heard = 0;
    let start = Instant::now();
    for part in samples.chunks(ARRIVING) {
        heard += part.len();
        let now = Duration::from_secs_f64(heard as f64 / f64::from(SAMPLE_RATE));
        if !has("fast") {
            std::thread::sleep(now.saturating_sub(start.elapsed()));
        }
        let new = listener.hear(part)?;
        let arrived = if has("fast") { now } else { start.elapsed() }.as_secs_f64();
        delays.extend(new.tokens().map(|token| arrived - seconds(token.end)));
        if let Some(second) = &mut second {
            second.hear(part)?;
        }
        if !has("json") {
            print!("{}", new.tokens().map(|token| token.text.as_str()).collect::<String>());
            std::io::Write::flush(&mut std::io::stdout())?;
        }
        new.tell(&mut turns).into_iter().for_each(|update| transcript.apply(update));
    }
    let (took, cost) = (start.elapsed().as_secs_f64(), Cost::now()?);
    listener.finish()?.tell(&mut turns).into_iter().for_each(|update| transcript.apply(update));
    transcript.apply(turns.finish());

    delays.sort_by(f64::total_cmp);
    let at = |part: f64| delays.get((delays.len() as f64 * part) as usize).copied().unwrap_or(0.0);
    let length = samples.len() as f64 / f64::from(SAMPLE_RATE);
    let numbers = json!({
        "loaded": loaded.as_secs_f64(),
        "timesRealTime": length / took,
        "delay": at(0.5),
        "delay95": at(0.95),
        "processorPercent": (cost.processor - before.processor) / took * 100.0,
        "graphicsPercent": (cost.graphics - before.graphics) / took * 100.0,
        "memoryMB": cost.memory,
        "mostMemoryMB": cost.most_memory,
        "withWeightsMB": cost.with_weights,
    });
    if has("json") {
        let line =
            |turn: &Turn| json!({"speaker": turn.speaker.number, "start": seconds(turn.start), "text": turn.text});
        println!("{}", json!({"numbers": numbers, "lines": transcript.turns.iter().map(line).collect::<Vec<_>>()}));
        return Ok(());
    }
    println!("\n");
    for turn in transcript.turns {
        println!("{:7.2} Speaker {}: {}", seconds(turn.start), turn.speaker.number + 1, turn.text);
    }
    println!("\n{numbers:#}");
    Ok(())
}

fn read(path: &Path) -> Result<Vec<f32>> {
    let mut sound = hound::WavReader::open(path)?;
    let wanted = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    if sound.spec() != wanted {
        return Err("the sound has to be 16 kHz mono with 16 bits".into());
    }
    Ok(sound
        .samples::<i16>()
        .map(|sample| sample.map(|sample| f32::from(sample) / 32768.0))
        .collect::<std::result::Result<_, _>>()?)
}

fn seconds(samples: u64) -> f64 {
    samples as f64 / f64::from(SAMPLE_RATE)
}

/// What this program used up to now.
struct Cost {
    /// Seconds.
    processor: f64,
    graphics: f64,
    /// What it holds for itself. The weights are not in here, because the system can drop them and read them again.
    memory: u64,
    most_memory: u64,
    with_weights: u64,
}

impl Cost {
    fn now() -> Result<Self> {
        // SAFETY: both calls fill the zeroed struct they are given, of the size that goes with its version.
        let (usage, times) = unsafe {
            let mut usage: libc::rusage_info_v4 = std::mem::zeroed();
            libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut usage).cast());
            let mut times: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_SELF, &mut times);
            (usage, times)
        };
        let seconds = |time: libc::timeval| time.tv_sec as f64 + f64::from(time.tv_usec) / 1e6;
        Ok(Self {
            processor: seconds(times.ru_utime) + seconds(times.ru_stime),
            graphics: graphics_seconds()?,
            memory: usage.ri_phys_footprint / 1_000_000,
            most_memory: usage.ri_lifetime_max_phys_footprint / 1_000_000,
            with_weights: usage.ri_resident_size / 1_000_000,
        })
    }
}

/// The graphics driver lists the time of every program that uses it.
fn graphics_seconds() -> Result<f64> {
    let list = Command::new("ioreg").args(["-r", "-c", "AGXDeviceUserClient", "-w", "0"]).output()?;
    let mine = format!("\"pid {},", std::process::id());
    let nanoseconds: f64 = String::from_utf8_lossy(&list.stdout)
        .split("+-o ")
        .filter(|client| client.contains(&mine))
        .flat_map(|client| client.split("\"accumulatedGPUTime\"=").skip(1))
        .filter_map(|time| time.split(|sign: char| !sign.is_ascii_digit()).next()?.parse::<f64>().ok())
        .sum();
    Ok(nanoseconds / 1e9)
}
