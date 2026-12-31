//! Turns many short recordings into text, to count wrong words. Prints one line of JSON for each.
//!
//! ```sh
//! ls sentences/*.wav | scripts/cargo run --release -p steno-speech --example sentences -- <words model> <how> <language>
//! ```
//!
//! `how` is `whole` for each recording at once, or `long` or `short` for live with that [`Delay`].

use std::{io::stdin, path::Path, time::Instant};

use serde_json::json;
use steno_core::SAMPLE_RATE;
use steno_speech::{Delay, LiveWords, RecordingModel, Words};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [model, how, language] = &arguments[..] else { return Err("sentences <model> <how> <language>".into()) };
    let model = Path::new(model);
    let spoken = [language.clone()];
    let live = |delay| LiveWords::load(model, delay, &spoken, &[], 0, 0, 0);
    let mut whole = (how == "whole").then(|| RecordingModel::load(model)).transpose()?;
    let mut live = match how.as_str() {
        "long" => Some(live(Delay::Long)?),
        "short" => Some(live(Delay::Short)?),
        _ => None,
    };
    for path in stdin().lines() {
        let path = path?;
        let sound: Result<Vec<_>, _> = hound::WavReader::open(&path)?.samples::<i16>().collect();
        let samples: Vec<f32> = sound?.into_iter().map(|sample| f32::from(sample) / 32768.0).collect();
        let start = Instant::now();
        let mut words = Vec::new();
        if let Some(live) = &mut live {
            for part in samples.chunks(SAMPLE_RATE as usize / 10) {
                words.extend(live.hear(part)?);
            }
            words.extend(live.start_afresh()?);
        } else if let Some(whole) = &mut whole {
            words.push(Words::Heard(whole.transcribe(&samples, &spoken, &[], None)?));
        }
        let tokens = words.into_iter().flat_map(|words| match words {
            Words::Heard(tokens) => tokens,
            Words::StartedAfresh { .. } => Vec::new(),
        });
        let text: String = tokens.map(|token| token.text).collect();
        let (seconds, took) = (samples.len() as f64 / f64::from(SAMPLE_RATE), start.elapsed().as_secs_f64());
        println!("{}", json!({"path": path, "text": text.trim(), "seconds": seconds, "took": took}));
    }
    Ok(())
}
