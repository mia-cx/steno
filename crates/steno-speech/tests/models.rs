//! The real helper with the real models, on sound that the Mac's own voices make. Skipped where either is missing.
//!
//! The models are looked for in the folder `STENO_MODELS`, or else where the Mac this is made on keeps them.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

use steno_core::{
    transcript::{SourceId, Transcript},
    turns::Turns,
};
use steno_speech::{Beginning, Client, Company, Delay, Event, Helper, Listener, ModelFile, RecordingModel, Settings};

const SOURCE: SourceId = SourceId(0);
/// A model that can't listen live, from the table of the app. Tests use it when it lies beside the others.
const NOT_LIVE: &str = "cohere-transcribe-2.0-nano-Q4_K_M.gguf";

/// Two languages with a pause between them, so that the words start afresh. The kill comes in the middle.
#[test]
fn killing_the_helper_loses_no_words_in_either_language() {
    let Some(models) = models(&[ModelFile::WORDS, ModelFile::VOICE]) else { return };
    let mut sound = speak("Samantha", "Good morning, we are going to talk about the new project.");
    sound.extend(speak("Xander", "Wij hebben gisteren vastgesteld dat de planning niet meer klopt."));
    sound.extend(speak("Samantha", "That means we have to move the deadline by two weeks."));
    let company = Company::Alone { voice: models.join(ModelFile::VOICE.name()) };

    let words = models.join(ModelFile::WORDS.name());
    let undisturbed = listen(words.clone(), company.clone(), &sound, None);
    for word in ["morning", "project", "hebben", "gisteren", "planning", "That means", "deadline"] {
        assert!(undisturbed.contains(word), "{word} is missing");
    }
    assert_eq!(listen(words, company, &sound, Some(sound.len() / 2)), undisturbed);
}

/// Ends on a whole step of 0.1 seconds, where nothing is left to hear.
#[test]
fn several_people_are_heard_to_the_end() {
    let Some(models) = models(&[ModelFile::WORDS, ModelFile::SPEAKERS]) else { return };
    let mut sound = speak("Samantha", "Shall we start with the garden?");
    sound.extend(speak("Daniel", "Yes, I looked at the budget yesterday."));
    sound.truncate(sound.len() / 1_600 * 1_600);
    for words in words_of(&models) {
        let company = Company::Several { speakers: models.join(ModelFile::SPEAKERS.name()) };
        let text = listen(words, company, &sound, None);
        assert!(text.contains("garden") && text.contains("yesterday"), "{text}");
    }
}

/// The client starts a helper again without a word, so only counting the starts shows that it crashed.
#[test]
fn the_pauses_of_one_person_never_crash_the_helper() {
    let Some(models) = models(&[ModelFile::WORDS, ModelFile::VOICE]) else { return };
    let sentences = ["Good morning.", "Shall we start?", "I looked at the budget.", "That is fine."];
    let sound: Vec<f32> = sentences.into_iter().flat_map(|text| speak("Samantha", text)).collect();
    for words in words_of(&models) {
        let company = Company::Alone { voice: models.join(ModelFile::VOICE.name()) };
        let text = listen(words, company, &sound, None);
        assert!(text.contains("morning") && text.contains("fine"), "{text}");
    }
}

/// Longer than what goes over at once, with the model that is ready already.
#[test]
fn a_whole_recording_becomes_words() {
    let Some(models) = models(&[ModelFile::WORDS]) else { return };
    let mut sound = speak("Samantha", "Good morning, we are going to talk about the new project.");
    sound.extend(vec![0.0; 10 * 16_000]);
    sound.extend(speak("Samantha", "That means we have to move the deadline."));
    let (sender, events) = channel();
    let helper = Helper::new(env!("CARGO_BIN_EXE_steno-speech-helper").into());
    let client = Client::start(helper, |_, _, _| unreachable!(), move |event| drop(sender.send(event)));
    let words = models.join(ModelFile::WORDS.name());
    let _ready = client.load(words.clone());
    let recording = client.transcribe(SOURCE, words, Vec::new(), Vec::new(), None, sound);
    let tokens = events.iter().find_map(|event| match event {
        Event::Transcribed { job, tokens, .. } => Some((job, tokens)),
        Event::Failed { reason, .. } => panic!("{reason}"),
        _ => None,
    });
    let (job, tokens) = tokens.unwrap();
    assert_eq!(job, recording);
    let text: String = tokens.into_iter().map(|token| token.text).collect();
    assert!(text.contains(" morning") && text.contains(" deadline"));
}

/// Talk also gives the silence after a sentence. Some models write "Okay." for it, and a word that nobody said is worse
/// than none.
#[test]
fn silence_gives_no_words() {
    let Some(models) = models(&[ModelFile::WORDS, ModelFile::VOICE]) else { return };
    for words in words_of(&models) {
        let mut model = RecordingModel::load(&words).unwrap();
        for tenths in [3, 5, 10, 15] {
            let heard =
                model.transcribe(&vec![0.; tenths * 1_600], &[], &[], Some(&models.join(ModelFile::VOICE.name())));
            assert_eq!(heard.unwrap(), [], "{} in {tenths} tenths of a second", words.display());
        }
    }
}

/// One person's pauses restart the models in the middle of a piece. The client sends pieces of half a second, and what
/// comes after a pause has to keep its own moment in those too.
#[test]
fn moments_are_the_same_in_pieces_of_any_size() {
    let Some(models) = models(&[ModelFile::WORDS, ModelFile::VOICE]) else { return };
    words_of(&models).into_iter().for_each(|words| moments_are_the_same(&models, words));
}

/// The default model, and one that can't listen live when it is there.
fn words_of(models: &Path) -> Vec<PathBuf> {
    let (live, not_live) = (models.join(ModelFile::WORDS.name()), models.join(NOT_LIVE));
    if !not_live.exists() {
        eprintln!("SKIP a model that can't listen live, because {NOT_LIVE} isn't there");
    }
    [live, not_live].into_iter().filter(|model| model.exists()).collect()
}

fn moments_are_the_same(models: &Path, words: PathBuf) {
    let sentences = ["Good morning.", "Shall we start?", "I looked at the budget.", "That is fine."];
    let sound: Vec<f32> = sentences.into_iter().flat_map(|text| speak("Samantha", text)).collect();
    let settings = Settings {
        words,
        delay: Delay::Long,
        spoken: Vec::new(),
        terms: Vec::new(),
        company: Company::Alone { voice: models.join(ModelFile::VOICE.name()) },
    };
    // The words, and after every half second up to where they are certain. A voice that waits for its words holds that.
    let hear = |piece: usize| {
        let start = Beginning { audio: 0, words_heard: 0, words: 0 };
        let mut listener = Listener::start(SOURCE, &settings, start).unwrap();
        let mut words = Vec::new();
        let mut certain = Vec::new();
        for half_second in sound.as_chunks::<8_000>().0 {
            let heard: Vec<_> = half_second.chunks(piece).map(|piece| listener.hear(piece).unwrap()).collect();
            certain.push(heard.last().unwrap().words_until);
            words.extend(heard.iter().flat_map(|heard| heard.tokens().cloned()));
        }
        (words, certain)
    };
    let expected = hear(1_600);
    assert!(!expected.0.is_empty());
    for piece in [700, 8_000] {
        assert_eq!(hear(piece), expected, "in pieces of {piece}");
    }
}

/// What is heard in this sound, with the helper killed once everything up to `kill_at` was heard. It may not stop otherwise.
fn listen(words: PathBuf, company: Company, sound: &[f32], kill_at: Option<usize>) -> String {
    let (sender, events) = channel();
    let folder = tempfile::tempdir().unwrap();
    let starts = folder.path().join("starts");
    let mut helper = Helper::new("/bin/sh".into());
    // Every start leaves its process number.
    let start = format!("echo $$ >> '{}'; exec '{}'", starts.display(), env!("CARGO_BIN_EXE_steno-speech-helper"));
    helper.arguments = vec!["-c".into(), start];
    let started = || std::fs::read_to_string(&starts).unwrap().lines().map(str::to_owned).collect::<Vec<_>>();
    let client = Client::start(helper, |_, _, _| unreachable!(), move |event| drop(sender.send(event)));
    let settings = Settings { words, delay: Delay::Long, spoken: Vec::new(), terms: Vec::new(), company };
    let job = client.listen(SOURCE, settings, 0, 0);
    let (before, after) = sound.split_at(kill_at.unwrap_or(0));
    client.hear(job, before);
    let mut turns = Turns::one_person(SOURCE);
    let mut transcript = Transcript::default();
    if kill_at.is_some() {
        while hear(&events, &mut turns, &mut transcript).is_some_and(|heard_until| heard_until < before.len() as u64) {}
        let killed = Command::new("kill").args(["-9", &started()[0]]).status().unwrap();
        assert!(killed.success(), "there was no helper to kill");
    }
    client.hear(job, after);
    client.finish(job);
    while hear(&events, &mut turns, &mut transcript).is_some() {}
    assert_eq!(started().len(), 1 + usize::from(kill_at.is_some()), "the helper stopped by itself");
    transcript.apply(turns.finish());
    transcript.turns.into_iter().map(|turn| turn.text + "\n").collect()
}

/// How far the helper has listened, or nothing when it is finished.
fn hear(events: &Receiver<Event>, turns: &mut Turns, transcript: &mut Transcript) -> Option<u64> {
    match events.recv_timeout(Duration::from_secs(90)).expect("the client went silent") {
        Event::Heard { heard, .. } => {
            heard.tell(turns).into_iter().for_each(|update| transcript.apply(update));
            Some(heard.heard_until)
        }
        Event::Finished { .. } => None,
        other => panic!("unexpected: {other:?}"),
    }
}

fn models(needed: &[ModelFile]) -> Option<PathBuf> {
    let folder = std::env::var_os("STENO_MODELS").unwrap_or("/Volumes/Daedalus/steno-scratch/models/gguf".into());
    let folder = PathBuf::from(folder);
    let missing = needed.iter().find(|file| !folder.join(file.name()).exists());
    if let Some(file) = missing {
        eprintln!("SKIPPED: {} isn't in {}", file.name(), folder.display());
        return None;
    }
    if !Path::new("/usr/bin/say").exists() {
        eprintln!("SKIPPED: only a Mac has the voices for this test");
        return None;
    }
    Some(folder)
}

/// A sentence in one of the Mac's voices, and a second of silence. Nothing is played.
fn speak(voice: &str, text: &str) -> Vec<f32> {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("voice.wav");
    let spoken =
        Command::new("say").args(["-v", voice, "--data-format=LEI16@16000", "-o"]).arg(&file).arg(text).status();
    assert!(spoken.unwrap().success());
    let samples = hound::WavReader::open(file).unwrap().into_samples::<i16>();
    samples.map(|sample| f32::from(sample.unwrap()) / 32768.0).chain(std::iter::repeat_n(0.0, 16_000)).collect()
}
