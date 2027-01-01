//! What the app gets when the helper crashes, hangs, sends half a message or answers from an old run.
//!
//! This program is also the simulated helper: the client starts it once more, with a seed for its accidents. It has its
//! own `main`, because the usual one writes to the stdout that the helper talks over.

use std::{
    collections::{BTreeSet, HashMap},
    io::Write,
    ops::Range,
    path::PathBuf,
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

use steno_core::{
    transcript::{Activity, Checkpoint, SourceId, Token, Transcript, Turn},
    turns::Turns,
};
use steno_speech::{
    Beginning, Client, Company, Delay, Event, Heard, Helper, JobId, Settings, Words,
    message::{self, FromHelper, ToHelper, VERSION},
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
            // Alone, because it looks at the memory of the whole program.
            run("a_client_that_is_far_behind_keeps_little_sound", a_client_that_is_far_behind_keeps_little_sound);
            let tests = TESTS.map(|(name, test)| thread::spawn(move || run(name, test)));
            tests.into_iter().for_each(|test| test.join().unwrap());
        }
    }
}

fn run(name: &str, test: fn()) {
    let start = Instant::now();
    test();
    println!("test {name} ... ok in {:.1?}", start.elapsed());
}

const TESTS: [(&str, fn()); 10] = [
    ("accidents_lose_no_words", accidents_lose_no_words),
    ("a_restarted_app_goes_on_where_it_stopped", a_restarted_app_goes_on_where_it_stopped),
    ("the_next_stream_of_a_source_waits_for_the_last_words", the_next_stream_of_a_source_waits_for_the_last_words),
    ("audio_that_is_too_old_to_keep_comes_from_the_caller", audio_that_is_too_old_to_keep_comes_from_the_caller),
    ("a_cancelled_source_says_nothing_more", a_cancelled_source_says_nothing_more),
    ("a_hung_stream_fails_while_another_goes_on", a_hung_stream_fails_while_another_goes_on),
    ("recordings_arrive_whole_and_in_order", recordings_arrive_whole_and_in_order),
    ("a_recording_that_always_crashes_the_helper_fails", a_recording_that_always_crashes_the_helper_fails),
    ("a_model_stays_until_nobody_wants_it", a_model_stays_until_nobody_wants_it),
    ("another_version_is_a_clear_error", another_version_is_a_clear_error),
];

/// Seed 0 has no accidents. The words, their times and their Speakers are the same with every other seed.
fn accidents_lose_no_words() {
    let undisturbed = listen_to_everything(0);
    assert_eq!(words(&undisturbed[0]), spoken(0..LENGTH / TOKEN));
    assert_eq!(undisturbed[0].turns.iter().map(|turn| turn.speaker.number).max(), Some(2));
    // Every seed waits for its hangs, so they run side by side.
    let runs: Vec<_> = (1..=12).map(|seed| (seed, thread::spawn(move || listen_to_everything(seed)))).collect();
    for (seed, run) in runs {
        assert_eq!(run.join().unwrap(), undisturbed, "seed {seed}");
    }
}

fn a_restarted_app_goes_on_where_it_stopped() {
    let (client, events) = client(0);
    let job = client.listen(SOURCES[0], settings(), 0, 0);
    client.hear(job, &sound(SOURCES[0], 0..LENGTH / 2));
    let mut turns = Turns::new(SOURCES[0]);
    let mut stored = Transcript::default();
    let mut resume_from = Checkpoint::default();
    // It stops where some words since the last fresh start are in a turn already.
    while resume_from.moment < TOKEN as u64 * 90 || resume_from.words < 2 {
        let Event::Heard { heard, .. } = next(&events) else { continue };
        for update in heard.tell(&mut turns) {
            resume_from = update.resume_from;
            stored.apply(update);
        }
    }
    drop(client);
    stored.turns.extend(stored.growing.take());

    let (client, events) = self::client(0);
    let job = client.listen(SOURCES[0], settings(), resume_from.moment, 0);
    client.hear(job, &sound(SOURCES[0], resume_from.moment as usize..LENGTH));
    client.finish(job);
    let resumed = Turns::new(SOURCES[0]).resume(&stored.turns, resume_from);
    let after = collect(&events, HashMap::from([(job, resumed)])).remove(&job).unwrap();
    stored.turns.extend(after.turns);
    let who_said_what = |turns: &[Turn]| -> Vec<(u32, String)> {
        let words =
            |turn: &Turn| turn.text.split(' ').map(|word| (turn.speaker.number, word.into())).collect::<Vec<_>>();
        turns.iter().flat_map(words).collect()
    };
    assert_eq!(who_said_what(&stored.turns), who_said_what(&listen_to_everything(0)[0].turns));
}

fn the_next_stream_of_a_source_waits_for_the_last_words() {
    let (client, events) = client(0);
    let lengths = [40, 30, 20];
    let jobs = lengths.map(|tokens| {
        let job = client.listen(SOURCES[0], settings(), 0, 0);
        client.hear(job, &sound(SOURCES[0], 0..TOKEN * tokens));
        client.finish(job);
        job
    });
    let heard = collect(&events, jobs.map(|job| (job, Turns::new(SOURCES[0]))).into());
    for (job, tokens) in jobs.iter().zip(lengths) {
        assert_eq!(words(&heard[job]), spoken(0..tokens));
    }
}

/// The client keeps 5 minutes. This source is 15 minutes ahead before the helper hears anything.
fn audio_that_is_too_old_to_keep_comes_from_the_caller() {
    const QUARTER: usize = 900 * 16_000;
    let (client, events) = client(0);
    let job = client.listen(SOURCES[0], settings(), 0, 0);
    client.hear(job, &sound(SOURCES[0], 0..QUARTER));
    client.finish(job);
    let heard = collect(&events, HashMap::from([(job, Turns::new(SOURCES[0]))]));
    assert_eq!(words(&heard[&job]), spoken(0..QUARTER / TOKEN));
}

/// The disk is so slow here that the client is stuck in reading from it, while an hour of new sound comes in.
fn a_client_that_is_far_behind_keeps_little_sound() {
    let before = most_memory();
    let older = |_, _, _| {
        thread::sleep(Duration::from_secs(3600));
        Ok(Vec::new())
    };
    let client = Client::start(helper(0), older, |_| {});
    let job = client.listen(SOURCES[0], settings(), 60 * 16_000, 0);
    let second = vec![0.0; 16_000];
    (0..3600).for_each(|_| client.hear(job, &second));
    let more = most_memory() - before;
    assert!(more < 80, "an hour of sound took {more} MB");
}

/// In megabytes, for this program.
fn most_memory() -> u64 {
    // SAFETY: it fills the zeroed struct that it is given, of the size that goes with its version.
    let usage = unsafe {
        let mut usage: libc::rusage_info_v4 = std::mem::zeroed();
        libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut usage).cast());
        usage
    };
    usage.ri_lifetime_max_phys_footprint / 1_000_000
}

fn a_cancelled_source_says_nothing_more() {
    let (client, events) = client(0);
    let first = client.listen(SOURCES[0], settings(), 0, 0);
    client.hear(first, &sound(SOURCES[0], 0..LENGTH));
    // Something of it is under way when it is cancelled.
    next(&events);
    client.cancel(first);
    let second = client.listen(SOURCES[0], settings(), 0, 0);
    client.hear(second, &sound(SOURCES[0], 0..TOKEN));
    client.finish(second);
    let jobs = std::iter::from_fn(|| match next(&events) {
        Event::Heard { job, .. } => Some(job),
        Event::Finished { job, .. } => {
            assert_eq!(job, second);
            None
        }
        other => panic!("unexpected: {other:?}"),
    });
    assert!(jobs.skip_while(|job| *job == first).all(|job| job == second));
}

fn a_hung_stream_fails_while_another_goes_on() {
    let (client, events) = client(0);
    let lively = client.listen(SOURCES[0], settings(), 0, 0);
    let hung = client.listen(SOURCES[1], Settings { words: HANGS.into(), ..settings() }, 0, 0);
    client.hear(hung, &sound(SOURCES[1], 0..TOKEN));
    client.finish(hung);
    let start = Instant::now();
    for part in 0.. {
        assert!(start.elapsed() < Duration::from_secs(50), "nobody noticed");
        client.hear(lively, &sound(SOURCES[0], part * 1_600..(part + 1) * 1_600));
        thread::sleep(Duration::from_millis(5));
        if events.try_iter().any(|event| matches!(event, Event::Failed { job, .. } if job == hung)) {
            break;
        }
    }
}

/// The simulated helper checks that it gets one at a time, in small pieces.
fn recordings_arrive_whole_and_in_order() {
    let (client, events) = client(0);
    let lengths = [3_000_000, 1, 0, 160_000];
    let jobs = lengths.map(|length| {
        let sound = sound(SOURCES[1], 0..length);
        (client.transcribe(SOURCES[1], "harmless".into(), Vec::new(), Vec::new(), None, sound), length)
    });
    for (expected, length) in jobs {
        let Event::Transcribed { job, tokens, .. } = next(&events) else { panic!("it wasn't transcribed") };
        assert_eq!((job, tokens[0].end), (expected, length as u64));
    }
}

fn a_recording_that_always_crashes_the_helper_fails() {
    let (client, events) = client(0);
    let deadly =
        client.transcribe(SOURCES[1], "deadly".into(), Vec::new(), Vec::new(), None, sound(SOURCES[1], 0..100));
    let harmless =
        client.transcribe(SOURCES[1], "harmless".into(), Vec::new(), Vec::new(), None, sound(SOURCES[1], 0..100));
    assert!(matches!(next(&events), Event::Failed { job, .. } if job == deadly));
    assert!(matches!(next(&events), Event::Transcribed { job, .. } if job == harmless));
}

/// Talk and a Call each get their model ready, and it can be the same one.
fn a_model_stays_until_nobody_wants_it() {
    let (client, events) = client(0);
    let transcribe = |model: &str| {
        client.transcribe(SOURCES[1], model.into(), Vec::new(), Vec::new(), None, sound(SOURCES[1], 0..100));
        loop {
            match next(&events) {
                Event::Transcribed { tokens, .. } => return tokens[0].text.clone(),
                Event::Failed { .. } => return "failed".into(),
                _ => {}
            }
        }
    };
    let ready = || transcribe(LISTS);

    for talk_leaves_first in [true, false] {
        let talk = client.load("same".into());
        assert_eq!(ready(), "same");
        let call = client.load("same".into());
        assert_eq!(next(&events), Event::Loaded("same".into()), "it is ready already, and says so");
        let (first, last) = if talk_leaves_first { (talk, call) } else { (call, talk) };
        drop(first);
        assert_eq!(ready(), "same");
        drop(last);
        assert_eq!(ready(), "");
    }

    let talk = client.load("talk".into());
    let call = client.load("call".into());
    assert_eq!(ready(), "call talk");
    drop(call);
    assert_eq!(ready(), "talk");
    assert_eq!(transcribe("deadly"), "failed");
    assert_eq!(ready(), "talk", "only this one comes back after a crash");
    drop(talk);
    assert_eq!(ready(), "");

    // It is only there when nobody wants it any more, and the client hears that before the second answer.
    drop(client.load(LATE.into()));
    ready();
    assert_eq!(ready(), "");
}

fn another_version_is_a_clear_error() {
    let (client, events) = client(WRONG_VERSION);
    let first =
        client.transcribe(SOURCES[1], "harmless".into(), Vec::new(), Vec::new(), None, sound(SOURCES[1], 0..100));
    assert_eq!(next(&events), Event::WrongHelper);
    // Nobody waits forever, also not for what comes later.
    assert!(matches!(next(&events), Event::Failed { job, .. } if job == first));
    let stream = client.listen(SOURCES[0], settings(), 0, 0);
    client.hear(stream, &sound(SOURCES[0], 0..100));
    assert!(matches!(next(&events), Event::Failed { job, .. } if job == stream));
}

fn listen_to_everything(seed: u64) -> Vec<Transcript> {
    let (client, events) = client(seed);
    let jobs = SOURCES.map(|source| (client.listen(source, settings(), 0, 0), source));
    // In pieces that match nothing else.
    for from in (0..LENGTH).step_by(7_001) {
        for (job, source) in jobs {
            client.hear(job, &sound(source, from..(from + 7_001).min(LENGTH)));
        }
        if from == 7_001 * 50 {
            client.start_afresh(jobs[1].0);
        }
    }
    jobs.iter().for_each(|(job, _)| client.finish(*job));
    let mut heard = collect(&events, jobs.map(|(job, source)| (job, Turns::new(source))).into());
    jobs.iter().map(|(job, _)| heard.remove(job).unwrap()).collect()
}

fn helper(seed: u64) -> Helper {
    Helper {
        program: std::env::current_exe().unwrap(),
        arguments: vec!["--helper".into(), seed.to_string()],
        patience: Duration::from_millis(500),
        loading_patience: Duration::from_millis(1000),
    }
}

fn client(seed: u64) -> (Client, Receiver<Event>) {
    let (sender, events) = channel();
    let older = |_, source, range: Range<u64>| Ok(sound(source, range.start as usize..range.end as usize));
    (Client::start(helper(seed), older, move |event| drop(sender.send(event))), events)
}

fn settings() -> Settings {
    Settings {
        words: "words".into(),
        delay: Delay::Long,
        spoken: Vec::new(),
        terms: Vec::new(),
        company: Company::Several { speakers: "speakers".into() },
    }
}

fn next(events: &Receiver<Event>) -> Event {
    events.recv_timeout(Duration::from_secs(60)).expect("the client went silent")
}

/// The transcripts of these jobs when they are finished. Checks on the way that time only goes forward.
fn collect(events: &Receiver<Event>, mut turns: HashMap<JobId, Turns>) -> HashMap<JobId, Transcript> {
    let mut transcripts: HashMap<JobId, Transcript> = HashMap::new();
    let mut until: HashMap<JobId, u64> = HashMap::new();
    while !turns.is_empty() {
        match next(events) {
            Event::Heard { job, heard } => {
                let until = until.entry(job).or_default();
                assert!(heard.heard_until >= *until, "it went back in time");
                *until = heard.heard_until;
                let transcript = transcripts.entry(job).or_default();
                let updates = heard.tell(turns.get_mut(&job).unwrap());
                updates.into_iter().for_each(|update| transcript.apply(update));
            }
            Event::Finished { job, .. } => {
                transcripts.entry(job).or_default().apply(turns.remove(&job).unwrap().finish());
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
    transcripts
}

/// What the first source says in these tokens.
fn spoken(tokens: Range<usize>) -> String {
    tokens.map(|number| text(SOURCES[0], number)).collect()
}

fn words(transcript: &Transcript) -> String {
    transcript.turns.iter().map(|turn| format!(" {}", turn.text)).collect()
}

/// Every sample tells where it is and to which source it belongs, so the simulated model can check what it hears.
fn sound(source: SourceId, range: Range<usize>) -> Vec<f32> {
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
/// The words model of a stream that never answers.
const HANGS: &str = "hangs";
/// This model gives the names of those that are ready.
const LISTS: &str = "lists";
/// This one still loads when the client lets it go.
const LATE: &str = "late";

fn simulated_helper(seed: u64) {
    let (mut input, mut output) = (std::io::stdin().lock(), std::io::stdout().lock());
    let version = if seed == WRONG_VERSION { VERSION + 1 } else { VERSION };
    output.write_all(&version.to_le_bytes()).unwrap();
    output.flush().unwrap();
    assert_eq!(message::read_number(&mut input).unwrap(), VERSION);
    let mut chance = None;
    let mut models: HashMap<u64, Model> = HashMap::new();
    let mut recording = None;
    let mut ready: BTreeSet<PathBuf> = BTreeSet::new();
    while let Ok(message) = message::read::<ToHelper>(&mut input) {
        if seed != 0 && chance.as_mut().is_some_and(|chance: &mut Chance| chance.below(300) == 0) {
            accident(chance.as_mut().unwrap(), &mut output, &models);
        }
        let mut answer = |message: FromHelper| message::write(&mut output, &message).unwrap();
        match message {
            ToHelper::Start { settings, .. } if settings.words.ends_with(HANGS) => {}
            ToHelper::Start { run, source, from, .. } => {
                assert_eq!(from.words_heard, heard_before(from.words), "the model would hear other sound than before");
                // The run differs for every helper, or they would all have the same accident at the same place.
                chance.get_or_insert_with(|| Chance::new(seed, run));
                models.insert(run, Model::new(run, source, from));
            }
            ToHelper::Transcribe { run, model, length, .. } => {
                assert!(recording.is_none(), "one at a time");
                recording = Some((run, model, length, 0));
            }
            ToHelper::Audio { run, first, samples } => match (&mut recording, models.get_mut(&run)) {
                (Some((recording, _, _, received)), _) if *recording == run => {
                    assert!(first == *received && samples.len() <= 160_000);
                    assert_eq!(samples[0], sample(SOURCES[1], first as usize));
                    *received += samples.len() as u64;
                    answer(FromHelper::Received { run, until: *received });
                }
                (_, Some(model)) => {
                    assert_eq!(model.end, first as usize);
                    answer(model.hear(&samples));
                }
                _ => {}
            },
            ToHelper::StartAfresh(run) => answer(models.get_mut(&run).unwrap().start_afresh()),
            ToHelper::Finish(run) => {
                if models.remove(&run).is_some() {
                    answer(FromHelper::Finished(run));
                } else if let Some((run, model, length, received)) = recording.take_if(|recording| recording.0 == run) {
                    if model.ends_with("deadly") {
                        std::process::exit(1);
                    }
                    assert_eq!(received, length);
                    let names: Vec<_> = ready.iter().map(|model| model.to_str().unwrap()).collect();
                    let text = if model.ends_with(LISTS) { names.join(" ") } else { " all".into() };
                    let tokens = vec![Token { text, start: 0, end: received }];
                    answer(FromHelper::Transcribed { run, tokens });
                }
            }
            ToHelper::Cancel(run) => drop(models.remove(&run)),
            ToHelper::Load(model) if model.ends_with(LATE) => {}
            ToHelper::Unload(model) if ready.remove(&model) || !model.ends_with(LATE) => {}
            ToHelper::Load(model) | ToHelper::Unload(model) => {
                ready.insert(model.clone());
                answer(FromHelper::Loaded(model));
            }
        }
    }
}

fn accident(chance: &mut Chance, output: &mut impl Write, models: &HashMap<u64, Model>) {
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
                // From before this helper started.
                let run = models.keys().min().unwrap() - 1;
                let old = Token { text: " old".into(), start: u64::MAX - 1, end: u64::MAX };
                message::write(
                    output,
                    &FromHelper::Heard { run, heard: model.report(vec![Words::Heard(vec![old])], Vec::new()) },
                )
                .unwrap();
                message::write(output, &FromHelper::Finished(run)).unwrap();
            }
        }
    }
}

/// From where the simulated model heard the sound when it started afresh at this moment: from 12 seconds before that when
/// it did so by itself, which is always between two tokens, and from the moment itself when it was told to.
fn heard_before(at: u64) -> u64 {
    if at.is_multiple_of(TOKEN as u64) { at.saturating_sub(12 * 16_000) } else { at }
}

/// Writes one token per [`TOKEN`] samples, and numbers voices in the order it hears them.
struct Model {
    run: u64,
    source: SourceId,
    end: usize,
    /// How many tokens and voices it has worked through, counted from the start of the recording.
    written: usize,
    listened: usize,
    /// Where the voices and the words began, until that is told.
    began: Option<Beginning>,
    voices: Vec<usize>,
}

impl Model {
    fn new(run: u64, source: SourceId, from: Beginning) -> Self {
        // A token that started before the last fresh start was written down then.
        let (end, written) = (from.audio as usize, (from.words as usize).div_ceil(TOKEN));
        Self { run, source, end, written, listened: end / TOKEN, began: Some(from), voices: Vec::new() }
    }

    fn hear(&mut self, samples: &[f32]) -> FromHelper {
        for (index, heard) in samples.iter().enumerate().step_by(997) {
            assert_eq!(*heard, sample(self.source, self.end + index), "this is other audio");
        }
        self.end += samples.len();
        let mut words = Vec::new();
        while (self.written + 1) * TOKEN <= self.end {
            words.push(Words::Heard(vec![self.write()]));
            if self.written.is_multiple_of(REFRESH) {
                let at = (self.written * TOKEN) as u64;
                words.push(Words::StartedAfresh { at, heard_from: heard_before(at) });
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
        let at = self.end as u64;
        let started = Words::StartedAfresh { at, heard_from: heard_before(at) };
        self.answer(vec![Words::Heard(tokens), started], Vec::new())
    }

    fn write(&mut self) -> Token {
        let start = (self.written * TOKEN) as u64;
        self.written += 1;
        Token { text: text(self.source, self.written - 1), start, end: start + TOKEN as u64 }
    }

    fn answer(&mut self, mut words: Vec<Words>, activity: Vec<Activity>) -> FromHelper {
        let began = self.began.take();
        let started = |from: Beginning| Words::StartedAfresh { at: from.words, heard_from: from.words_heard };
        words.splice(0..0, began.map(started));
        let heard = Heard { voices_from: began.map(|from| from.audio), ..self.report(words, activity) };
        FromHelper::Heard { run: self.run, heard }
    }

    fn report(&self, words: Vec<Words>, activity: Vec<Activity>) -> Heard {
        Heard {
            source: self.source,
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
