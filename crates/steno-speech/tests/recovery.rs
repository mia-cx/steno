//! What the app gets when the helper crashes, hangs, sends half a message or answers from an old run.
//!
//! This program is also the simulated helper: the client starts it once more, with a seed for its accidents. It has its
//! own `main`, because the usual one writes to the stdout that the helper talks over.

use std::{
    collections::HashMap,
    io::Write,
    sync::mpsc::{Receiver, channel},
    thread,
    time::Duration,
};

use steno_core::{
    transcript::{Activity, Checkpoint, SourceId, Token, Transcript, Turn},
    turns::Turns,
};
use steno_speech::{
    Client, Company, Delay, Event, Heard, Helper, Settings, Words,
    message::{self, FromHelper, Stream, ToHelper, VERSION},
};

const SOURCES: [SourceId; 2] = [SourceId(0), SourceId(1)];
/// The simulated model writes a token for every so many samples.
const TOKEN: usize = 4_000;
/// It starts afresh after so many tokens, which is always between two words.
const REFRESH: usize = 9;
const LENGTH: usize = TOKEN * 400;

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    match arguments.iter().position(|argument| argument == "--helper") {
        Some(place) => simulated_helper(arguments[place + 1].parse().unwrap()),
        None => {
            for (name, test) in TESTS {
                let start = std::time::Instant::now();
                test();
                println!("test {name} ... ok in {:.1?}", start.elapsed());
            }
        }
    }
}

const TESTS: [(&str, fn()); 6] = [
    ("accidents_lose_no_words", accidents_lose_no_words),
    ("a_restarted_app_goes_on_where_it_stopped", a_restarted_app_goes_on_where_it_stopped),
    ("audio_that_is_too_old_to_keep_comes_from_the_caller", audio_that_is_too_old_to_keep_comes_from_the_caller),
    ("a_cancelled_source_says_nothing_more", a_cancelled_source_says_nothing_more),
    ("a_recording_that_always_crashes_the_helper_fails", a_recording_that_always_crashes_the_helper_fails),
    ("another_version_is_a_clear_error", another_version_is_a_clear_error),
];

/// Seed 0 has no accidents. The words, their times and their Speakers are the same with every other seed.
fn accidents_lose_no_words() {
    let undisturbed = listen_to_everything(0);
    assert_eq!(words(&undisturbed[0]), (0..LENGTH / TOKEN).map(|number| text(SOURCES[0], number)).collect::<String>());
    assert_eq!(undisturbed[0].turns.iter().map(|turn| turn.speaker.number).max(), Some(2));
    // Every seed waits for its hangs, so they run side by side.
    let runs: Vec<_> = (1..=12).map(|seed| (seed, thread::spawn(move || listen_to_everything(seed)))).collect();
    for (seed, run) in runs {
        assert_eq!(run.join().unwrap(), undisturbed, "seed {seed}");
    }
}

fn a_restarted_app_goes_on_where_it_stopped() {
    let (client, events) = client(0);
    client.listen(SOURCES[0], settings(), 0, 0);
    client.hear(SOURCES[0], sound(SOURCES[0], 0..LENGTH / 2));
    let mut turns = Turns::new(SOURCES[0]);
    let mut stored = Transcript::default();
    let mut resume_from = Checkpoint::default();
    // It stops where some words since the last fresh start are in a turn already.
    while resume_from.moment < TOKEN as u64 * 90 || resume_from.words < 2 {
        let Event::Heard(heard) = next(&events) else { continue };
        for update in heard.tell(&mut turns) {
            resume_from = update.resume_from;
            stored.apply(update);
        }
    }
    drop(client);
    stored.turns.extend(stored.growing.take());

    let (client, events) = self::client(0);
    client.listen(SOURCES[0], settings(), resume_from.moment, 0);
    client.hear(SOURCES[0], sound(SOURCES[0], resume_from.moment as usize..LENGTH));
    client.finish(SOURCES[0]);
    let resumed = Turns::new(SOURCES[0]).resume(&stored.turns, resume_from);
    let after = collect(&events, HashMap::from([(SOURCES[0], resumed)])).remove(&SOURCES[0]).unwrap();
    stored.turns.extend(after.turns);
    let who_said_what = |turns: &[Turn]| -> Vec<(u32, String)> {
        let words =
            |turn: &Turn| turn.text.split(' ').map(|word| (turn.speaker.number, word.into())).collect::<Vec<_>>();
        turns.iter().flat_map(words).collect()
    };
    assert_eq!(who_said_what(&stored.turns), who_said_what(&listen_to_everything(0)[0].turns));
}

/// The client keeps 10 minutes. This source is 15 minutes ahead before the helper hears anything.
fn audio_that_is_too_old_to_keep_comes_from_the_caller() {
    const QUARTER: usize = 900 * 16_000;
    let (client, events) = client(0);
    client.listen(SOURCES[0], settings(), 0, 0);
    client.hear(SOURCES[0], sound(SOURCES[0], 0..QUARTER));
    client.finish(SOURCES[0]);
    let heard = words(&collect(&events, new_turns(1))[&SOURCES[0]]);
    assert_eq!(heard, (0..QUARTER / TOKEN).map(|number| text(SOURCES[0], number)).collect::<String>());
}

fn a_cancelled_source_says_nothing_more() {
    let (client, events) = client(0);
    client.listen(SOURCES[0], settings(), 0, 0);
    client.hear(SOURCES[0], sound(SOURCES[0], 0..LENGTH));
    // Something of the first run is under way when it is cancelled.
    next(&events);
    client.cancel(SOURCES[0]);
    client.listen(SOURCES[0], settings(), TOKEN as u64 * 1_000, TOKEN as u64 * 1_000);
    client.hear(SOURCES[0], sound(SOURCES[0], TOKEN * 1_000..TOKEN * 1_001));
    client.finish(SOURCES[0]);
    let second = |event| match event {
        Event::Heard(heard) => heard.heard_until > LENGTH as u64,
        _ => true,
    };
    let after: Vec<_> =
        std::iter::from_fn(|| Some(second(next(&events)))).skip_while(|second| !second).take(2).collect();
    assert_eq!(after, [true, true]);
}

fn a_recording_that_always_crashes_the_helper_fails() {
    let (client, events) = client(0);
    client.transcribe(SOURCES[1], "deadly".into(), None, Vec::new(), vec![0.0; 100]);
    assert!(matches!(next(&events), Event::Failed { source: SourceId(1), .. }));
    client.transcribe(SOURCES[1], "harmless".into(), None, Vec::new(), vec![0.0; 100]);
    assert_eq!(next(&events), Event::Transcribed { source: SOURCES[1], tokens: Vec::new() });
}

fn another_version_is_a_clear_error() {
    let (_client, events) = client(WRONG_VERSION);
    assert_eq!(next(&events), Event::WrongHelper);
}

fn listen_to_everything(seed: u64) -> Vec<Transcript> {
    let (client, events) = client(seed);
    for source in SOURCES {
        client.listen(source, settings(), 0, 0);
    }
    // In pieces that match nothing else.
    for from in (0..LENGTH).step_by(7_001) {
        for source in SOURCES {
            client.hear(source, sound(source, from..(from + 7_001).min(LENGTH)));
        }
        if from == 7_001 * 50 {
            client.start_afresh(SOURCES[1]);
        }
    }
    SOURCES.iter().for_each(|source| client.finish(*source));
    let mut heard = collect(&events, new_turns(SOURCES.len()));
    SOURCES.iter().map(|source| heard.remove(source).unwrap()).collect()
}

fn client(seed: u64) -> (Client, Receiver<Event>) {
    let helper = Helper {
        program: std::env::current_exe().unwrap(),
        arguments: vec!["--helper".into(), seed.to_string()],
        patience: Duration::from_millis(500),
        loading_patience: Duration::from_millis(1000),
    };
    let (sender, events) = channel();
    let older = |source, range: std::ops::Range<u64>| Ok(sound(source, range.start as usize..range.end as usize));
    (Client::start(helper, older, move |event| drop(sender.send(event))), events)
}

fn settings() -> Settings {
    Settings {
        words: "words".into(),
        delay: Delay::Long,
        language: None,
        terms: Vec::new(),
        company: Company::Several { speakers: "speakers".into() },
    }
}

fn next(events: &Receiver<Event>) -> Event {
    events.recv_timeout(Duration::from_secs(60)).expect("the client went silent")
}

fn new_turns(sources: usize) -> HashMap<SourceId, Turns> {
    SOURCES.into_iter().take(sources).map(|source| (source, Turns::new(source))).collect()
}

/// The transcripts of these sources when they are finished. Checks on the way that time only goes forward.
fn collect(events: &Receiver<Event>, mut turns: HashMap<SourceId, Turns>) -> HashMap<SourceId, Transcript> {
    let mut transcripts: HashMap<SourceId, Transcript> = HashMap::new();
    let mut until: HashMap<SourceId, u64> = HashMap::new();
    while !turns.is_empty() {
        match next(events) {
            Event::Heard(heard) => {
                let until = until.entry(heard.source).or_default();
                assert!(heard.heard_until >= *until, "it went back in time");
                *until = heard.heard_until;
                let transcript = transcripts.entry(heard.source).or_default();
                let updates = heard.tell(turns.get_mut(&heard.source).unwrap());
                updates.into_iter().for_each(|update| transcript.apply(update));
            }
            Event::Finished(source) => {
                transcripts.entry(source).or_default().apply(turns.remove(&source).unwrap().finish());
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
    transcripts
}

fn words(transcript: &Transcript) -> String {
    transcript.turns.iter().map(|turn| format!(" {}", turn.text)).collect()
}

/// Every sample tells where it is and to which source it belongs, so the simulated model can check what it hears.
fn sound(source: SourceId, range: std::ops::Range<usize>) -> Vec<f32> {
    range.map(|place| sample(source, place)).collect()
}

fn sample(source: SourceId, place: usize) -> f32 {
    ((place / TOKEN) * 2 + source.0 as usize) as f32
}

/// The text of a token. Every third one is the second part of a word.
fn text(source: SourceId, number: usize) -> String {
    let space = if number % 3 == 2 { "" } else { " " };
    format!("{space}{}", sample(source, number * TOKEN))
}

/// Who talks during a token. Speakers 0, 1 and 2 take turns, and 2 is only heard late.
fn talks(number: usize) -> usize {
    if number < 250 { number / 3 % 2 } else { number / 3 % 3 }
}

const WRONG_VERSION: u64 = u64::MAX;

fn simulated_helper(seed: u64) {
    let (mut input, mut output) = (std::io::stdin().lock(), std::io::stdout().lock());
    let version = if seed == WRONG_VERSION { VERSION + 1 } else { VERSION };
    output.write_all(&version.to_le_bytes()).unwrap();
    output.flush().unwrap();
    assert_eq!(message::read_number(&mut input).unwrap(), VERSION);
    let mut chance = None;
    let mut models: HashMap<SourceId, Model> = HashMap::new();
    while let Ok(message) = message::read::<ToHelper>(&mut input) {
        if seed != 0 && chance.as_mut().is_some_and(|chance: &mut Chance| chance.below(300) == 0) {
            accident(chance.as_mut().unwrap(), &mut output, &models);
        }
        match message {
            ToHelper::Start { stream, from, words_from, .. } => {
                // The run differs for every helper, or they would all have the same accident at the same place.
                chance.get_or_insert_with(|| Chance::new(seed, stream.run));
                models.insert(stream.source, Model::new(stream, from as usize, words_from as usize));
            }
            ToHelper::Audio { stream, first, samples } => {
                let model = models.get_mut(&stream.source).unwrap();
                assert_eq!((model.stream, model.end), (stream, first as usize));
                message::write(&mut output, &model.hear(&samples)).unwrap();
            }
            ToHelper::StartAfresh(stream) => {
                let model = models.get_mut(&stream.source).unwrap();
                message::write(&mut output, &model.start_afresh()).unwrap();
            }
            ToHelper::Finish(stream) => {
                models.remove(&stream.source);
                message::write(&mut output, &FromHelper::Finished(stream)).unwrap();
            }
            ToHelper::Cancel(stream) => drop(models.remove(&stream.source)),
            ToHelper::Transcribe { stream, model, .. } => {
                if model.ends_with("deadly") {
                    std::process::exit(1);
                }
                message::write(&mut output, &FromHelper::Transcribed { stream, tokens: Vec::new() }).unwrap();
            }
            ToHelper::Load(_) | ToHelper::Unload(_) => {}
        }
    }
}

fn accident(chance: &mut Chance, output: &mut impl Write, models: &HashMap<SourceId, Model>) {
    match chance.below(4) {
        0 => std::process::exit(1),
        // It hangs, and doesn't even read any more. When the client fails to end it, the test fails before this is over.
        1 => {
            thread::sleep(Duration::from_secs(90));
            std::process::exit(1);
        }
        2 => {
            output.write_all(&[200, 0, 0, 0, 1, 2, 3]).unwrap();
            output.flush().unwrap();
            std::process::exit(1);
        }
        _ => {
            for model in models.values() {
                let run = model.stream.run - 1;
                let old = Token { text: " old".into(), start: u64::MAX - 1, end: u64::MAX };
                message::write(
                    output,
                    &FromHelper::Heard { run, heard: model.report(vec![Words::Heard(vec![old])], Vec::new()) },
                )
                .unwrap();
                message::write(output, &FromHelper::Finished(Stream { run, ..model.stream })).unwrap();
            }
        }
    }
}

/// Writes one token per [`TOKEN`] samples, and numbers voices in the order it hears them.
struct Model {
    stream: Stream,
    end: usize,
    /// How many tokens and voices it has worked through, counted from the start of the recording.
    written: usize,
    listened: usize,
    /// Where the voices and the words began, until that is told.
    began: Option<(u64, u64)>,
    voices: Vec<usize>,
}

impl Model {
    fn new(stream: Stream, from: usize, words_from: usize) -> Self {
        // A token that started before the last fresh start was written down then.
        let written = words_from.div_ceil(TOKEN);
        let began = Some((from as u64, words_from as u64));
        Self { stream, end: from, written, listened: from / TOKEN, began, voices: Vec::new() }
    }

    fn hear(&mut self, samples: &[f32]) -> FromHelper {
        for (index, heard) in samples.iter().enumerate().step_by(997) {
            assert_eq!(*heard, sample(self.stream.source, self.end + index), "this is other audio");
        }
        self.end += samples.len();
        let mut words = Vec::new();
        while (self.written + 1) * TOKEN <= self.end {
            words.push(Words::Heard(vec![self.write()]));
            if self.written.is_multiple_of(REFRESH) {
                words.push(Words::StartedAfresh((self.written * TOKEN) as u64));
            }
        }
        let mut activity = Vec::new();
        while (self.listened + 1) * TOKEN <= self.end {
            let who = talks(self.listened);
            let voice = self.voices.iter().position(|known| *known == who).unwrap_or_else(|| {
                self.voices.push(who);
                self.voices.len() - 1
            });
            let start = (self.listened * TOKEN) as u64;
            activity.push(Activity { voice: voice as u32, start, end: start + TOKEN as u64, level: 1.0 });
            self.listened += 1;
        }
        self.answer(words, activity)
    }

    /// Writes the token that this cuts in two, and goes on with the one after it.
    fn start_afresh(&mut self) -> FromHelper {
        let cut = self.written * TOKEN < self.end;
        let tokens = if cut { vec![self.write()] } else { Vec::new() };
        self.answer(vec![Words::Heard(tokens), Words::StartedAfresh(self.end as u64)], Vec::new())
    }

    fn write(&mut self) -> Token {
        let start = (self.written * TOKEN) as u64;
        self.written += 1;
        Token { text: text(self.stream.source, self.written - 1), start, end: start + TOKEN as u64 }
    }

    fn answer(&mut self, mut words: Vec<Words>, activity: Vec<Activity>) -> FromHelper {
        let began = self.began.take();
        words.splice(0..0, began.map(|(_, words_from)| Words::StartedAfresh(words_from)));
        let heard = Heard { voices_from: began.map(|(from, _)| from), ..self.report(words, activity) };
        FromHelper::Heard { run: self.stream.run, heard }
    }

    fn report(&self, words: Vec<Words>, activity: Vec<Activity>) -> Heard {
        Heard {
            source: self.stream.source,
            words,
            words_until: (self.written * TOKEN) as u64,
            voices_from: None,
            activity,
            voices_until: (self.listened * TOKEN) as u64,
            heard_until: self.end as u64,
        }
    }
}

/// Random numbers that are the same every time.
struct Chance(u64);

impl Chance {
    fn new(seed: u64, run: u64) -> Self {
        Self((seed << 32 | run).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) % limit
    }
}
