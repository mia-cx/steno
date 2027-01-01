//! Tries one model on everything that Steno asks of it: what the library says about it, short recordings, silence, noise,
//! long recordings, and live sound for the files with "long" in their name. Prints one line of JSON for each.
//!
//! ```sh
//! scripts/cargo run --release -p steno-speech --example families -- <model> < list
//! ```
//!
//! With `cpu` after the model, the graphics chip has nothing to do. Every line of `list` has a WAV file and its language, or `-` to let the model find out.
use serde_json::{Value, json};
use std::{io::stdin, path::Path, time::Instant};
use steno_speech::{Delay, LiveWords, RecordingModel, Words};
use transcribe_cpp::{Backend, Feature, Model, ModelOptions, RunOptions, Session};

const SECOND: usize = 16_000;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("families <model>")?;
    let model_path = std::path::PathBuf::from(&path);
    transcribe_cpp::disable_logging();
    let start = Instant::now();
    let backend = if std::env::args().nth(2).is_some() { Backend::Cpu } else { Backend::Auto };
    let options = ModelOptions { backend, ..Default::default() };
    let model = Model::load_with(Path::new(&path), &options)?;
    let can = model.capabilities()?;
    println!(
        "{}",
        json!({"model": path, "arch": model.arch(), "variant": model.variant(), "backend": model.backend(),
            "languages": can.languages, "finds_language": can.supports_language_detect, "streams": can.supports_streaming,
            "times": format!("{:?}", can.max_timestamp_kind), "longest_ms": can.max_audio_ms,
            "terms": model.supports(Feature::Vocabulary), "long_form": model.supports(Feature::LongForm),
            "load": start.elapsed().as_secs_f64()})
    );
    let mut session = model.session()?;
    let mut all: Vec<(String, Vec<f32>, Option<String>)> = Vec::new();
    for line in stdin().lines() {
        let line = line?;
        let (path, language) = line.split_once('\t').ok_or("a file, a tab and a language")?;
        let sound = hound::WavReader::open(path)?.samples::<i16>().collect::<Result<Vec<_>, _>>()?;
        let sound: Vec<f32> = sound.into_iter().map(|sample| f32::from(sample) / 32768.0).collect();
        let language = Some(language.to_owned()).filter(|language| language != "-");
        println!("{}", whole(&mut session, path, &sound, language.as_deref()));
        all.push((path.to_owned(), sound, language));
    }
    let language = all.first().and_then(|(_, _, language)| language.clone());
    let language = language.as_deref();
    let mut seed = 1u32;
    let noise = (0..3 * SECOND).map(|_| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as f32 / 65536.0 * 0.01 - 0.005
    });
    let noise: Vec<f32> = noise.collect();
    println!("{}", whole(&mut session, "silence", &vec![0.0; 3 * SECOND], language));
    println!("{}", whole(&mut session, "noise", &noise, language));
    println!("{}", whole(&mut session, "short", &all[0].1[..all[0].1.len().min(SECOND * 3 / 10)], language));
    // The long ones are one person, who goes on without many pauses.
    for (path, sound, language) in all.iter().filter(|(path, ..)| path.contains("long")) {
        let name = Path::new(path).file_stem().unwrap_or_default().display();
        let twice = [&sound[..], sound].concat();
        println!("{}", whole(&mut session, &format!("twice {name}"), &twice, language.as_deref()));
        if can.supports_streaming {
            for (how, delay) in [("steno", Delay::Long), ("steno-short", Delay::Short)] {
                println!(
                    "{}",
                    through_steno(&model_path, &format!("{how} {name}"), sound, language.as_deref(), delay)?
                );
            }
            println!("{}", live(&mut session, &format!("live {name}"), sound, language.as_deref())?);
        }
    }
    // The same through Steno, with the languages of somebody who speaks Dutch and English, and a voice file beside the model.
    let voice = Path::new("silero.gguf");
    let mut steno = RecordingModel::load(&model_path)?;
    let spoken = ["nl-NL".to_owned(), "en-US".to_owned()];
    let silence = vec![0.0; 3 * SECOND];
    let mut sounds = vec![("silence".to_owned(), silence), ("noise".to_owned(), noise)];
    for (path, sound, _) in all.iter().filter(|(path, ..)| path.contains("long")) {
        let name = Path::new(path).file_stem().unwrap_or_default().display();
        sounds.push((name.to_string(), [&sound[..], sound].concat()));
    }
    for (name, sound) in sounds {
        for terms in [vec![], vec!["Daedalus".to_owned(), "deadline".to_owned()]] {
            let name = format!("through {name} {}", terms.len());
            println!(
                "{}",
                match steno.transcribe(&sound, &spoken, &terms, Some(voice)) {
                    Ok(words) =>
                        json!({"name": name, "text": words.iter().map(|word| word.text.as_str()).collect::<String>(),
                        "first": words.first().map(|word| (word.start, word.end)), "last": words.last().map(|word| (word.start, word.end)),
                        "ordered": words.is_sorted_by_key(|word| word.start)}),
                    Err(error) => json!({"name": name, "error": error.to_string()}),
                }
            );
        }
    }
    // SAFETY: `usage` has the type that the call asks for.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage.ru_maxrss
    };
    let unit = if cfg!(target_os = "macos") { 1 } else { 1024 };
    println!("{}", json!({"peak_mb": usage * unit / 1_000_000}));
    Ok(())
}

fn whole(session: &mut Session, name: &str, sound: &[f32], language: Option<&str>) -> Value {
    let options = RunOptions { language: language.map(Into::into), ..Default::default() };
    let start = Instant::now();
    let heard = session.run(sound, &options);
    let (took, seconds) = (start.elapsed().as_secs_f64(), sound.len() as f64 / SECOND as f64);
    match heard {
        Ok(heard) => {
            let times = |parts: Vec<(i64, i64)>| json!([parts.len(), parts.first(), parts.last()]);
            json!({"name": name, "text": heard.text.trim(), "language": heard.language, "seconds": seconds, "took": took,
                "segments": times(heard.segments.iter().map(|part| (part.t0_ms, part.t1_ms)).collect()),
                "words": times(heard.words.iter().map(|part| (part.t0_ms, part.t1_ms)).collect())})
        }
        Err(error) => json!({"name": name, "error": error.to_string(), "seconds": seconds}),
    }
}

/// As fast as it goes, in the pieces that Steno sends.
fn live(
    session: &mut Session,
    name: &str,
    sound: &[f32],
    language: Option<&str>,
) -> Result<Value, transcribe_cpp::Error> {
    let options = RunOptions { language: language.map(Into::into), ..Default::default() };
    let start = Instant::now();
    let mut stream = session.stream(&options, &Default::default())?;
    let mut first = None;
    for (index, part) in sound.chunks(SECOND / 10).enumerate() {
        stream.feed(part)?;
        if first.is_none() && !stream.text().committed.trim().is_empty() {
            first = Some(index as f64 / 10.0);
        }
    }
    stream.finalize()?;
    let heard = stream.snapshot();
    let tokens: Vec<_> = heard.tokens.iter().map(|token| (token.t0_ms, token.t1_ms)).collect();
    Ok(json!({"name": name, "text": heard.text.trim(), "seconds": sound.len() as f64 / SECOND as f64,
        "took": start.elapsed().as_secs_f64(), "first": first, "tokens": json!([tokens.len(), tokens.first(), tokens.last()])}))
}

/// The way that a Call hears it. Counts the words that came before a moment that was final already.
fn through_steno(
    model: &Path,
    name: &str,
    sound: &[f32],
    language: Option<&str>,
    delay: Delay,
) -> Result<Value, Box<dyn std::error::Error>> {
    let spoken: Vec<String> = language.into_iter().map(Into::into).collect();
    let mut live = match LiveWords::load(model, delay, &spoken, &[], 0, 0, 0) {
        Ok(live) => live,
        Err(error) => return Ok(json!({"name": name, "error": error.to_string()})),
    };
    let start = Instant::now();
    let (mut text, mut late, mut known, mut lags) = (String::new(), 0, 0, Vec::new());
    let mut take = |words: Vec<Words>, known: u64, now: usize| {
        for token in words.into_iter().flat_map(|words| match words {
            Words::Heard(tokens) => tokens,
            Words::StartedAfresh { .. } => Vec::new(),
        }) {
            late += usize::from(token.start < known);
            lags.push(now as f64 / SECOND as f64 - token.end as f64 / SECOND as f64);
            text += &token.text;
        }
    };
    for (index, part) in sound.chunks(SECOND / 10).enumerate() {
        take(live.hear(part)?, known, (index + 1) * SECOND / 10);
        known = live.known_until();
    }
    take(live.start_afresh()?, known, sound.len());
    lags.sort_by(f64::total_cmp);
    Ok(json!({"name": name, "text": text.trim(), "seconds": sound.len() as f64 / SECOND as f64,
        "took": start.elapsed().as_secs_f64(), "late": late, "lag": lags.get(lags.len() / 2), "most_lag": lags.last()}))
}
