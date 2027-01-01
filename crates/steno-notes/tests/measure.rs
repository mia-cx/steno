//! Measures how good the Notes of a real local model are, on the made-up conversations in `calls/`:
//!
//! ```sh
//! STENO_TEST_MODEL=model.gguf STENO_TEST_FOLDER=/tmp/llama \
//!     scripts/cargo test -p steno-notes --test measure -- --ignored --nocapture
//! ```
//!
//! - `STENO_TEST_CALLS=nl,mixed` takes only the conversations with one of these in their name. The prompts were written
//!   with the `practice` ones in view, so those say less, and they don't count.
//! - `STENO_TEST_MEETINGS=folder` adds the public meetings that `meetings/ami.py` made there. What isn't in their notes can
//!   still be true, so read those lines yourself.
//! - `STENO_TEST_KEEP=folder` keeps the Notes from before the last pass there, and starts with them the next time.
//! - `STENO_TEST_DRAFT="a mail to the team"` also writes this document, and prints it before and after the last pass.
//! - `STENO_TEST_SERVER=http://127.0.0.1:9941` takes a llama server that already runs with this model, here or behind a
//!   tunnel. Then only the name of `STENO_TEST_MODEL` counts.
//! - `STENO_TEST_SHOW=1` prints every request and answer.
//!
//! Tokens are counted as bytes divided by four. That is close enough to compare two versions.
//!
//! A conversation starts with what its Notes should hold, as `kind turns: words`. A line of the Notes is right when it is
//! of that kind and has one of the words from each group, and its place is right when it links to one of those turns.
//! `maybe` lines are fine to have and fine to miss. Everything else is made up.

use std::{
    env,
    fmt::Write as _,
    fs,
    ops::AddAssign,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};

use steno_core::{
    SAMPLE_RATE,
    transcript::{SourceId, TurnId},
    word_lists::WordLists,
};
use steno_notes::{Call, Draft, Kind, Line, Notes, Request, Said};
use steno_text::{Llama, Message, Model, Prompt, Role, Tools};

/// How fast people talk, in letters per second.
const SPEED: u64 = 15;
const ROOM: usize = 4096;

struct Conversation {
    name: String,
    expected: Vec<Expected>,
    /// The Speaker, the text and the mark of each turn.
    turns: Vec<(String, String, String)>,
}

struct Expected {
    /// `None` for `maybe`.
    kind: Option<Kind>,
    /// The mark of the turns where it was said.
    mark: String,
    words: Vec<Vec<String>>,
}

#[derive(Default, Clone, Copy)]
struct Score {
    right: usize,
    right_place: usize,
    wrong_kind: usize,
    missing: usize,
    doubles: usize,
    made_up: usize,
    requests: usize,
    /// What went in and what came out.
    tokens: [usize; 2],
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a model"]
async fn measure() {
    let file = env::var("STENO_TEST_MODEL").expect("STENO_TEST_MODEL");
    let folder = env::var("STENO_TEST_FOLDER").expect("STENO_TEST_FOLDER").into();
    let only = env::var("STENO_TEST_CALLS").unwrap_or_default();
    let running: Vec<_> = env::var("STENO_TEST_SERVER").into_iter().collect();
    let start = running.is_empty();
    let llama = Llama { model: file.into(), adapter: None, context: 8192, running, start, folder };
    let model = llama.open(&Tools::new(env::var_os("PATH").unwrap_or_default())).await.unwrap();

    let folders = [Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/calls").into()];
    let folders = folders.into_iter().chain(env::var_os("STENO_TEST_MEETINGS"));
    let mut files: Vec<_> = folders.flat_map(|folder| fs::read_dir(folder).unwrap()).collect();
    files.sort_by_key(|file| file.as_ref().unwrap().file_name());
    let calls = files.into_iter().map(|file| Conversation::read(&file.unwrap().path()));
    let calls: Vec<_> = calls.filter(|call| only.split(',').any(|name| call.name.contains(name))).collect();
    let next = AtomicUsize::new(0);
    let work = async || {
        let (mut live, mut last) = (Score::default(), Score::default());
        while let Some(call) = calls.get(next.fetch_add(1, Relaxed)) {
            let (log, before, after) = call.run(&model).await;
            println!("{log}");
            if !call.name.starts_with("practice") {
                live += before;
                last += after;
            }
        }
        (live, last)
    };
    // The server answers two requests at a time.
    let ((mut live, mut last), (live_too, last_too)) = tokio::join!(work(), work());
    live += live_too;
    last += last_too;
    println!("\nwithout practice, during the Call: {live}\nwithout practice, after the Call:  {last}");
}

impl Conversation {
    fn read(path: &Path) -> Self {
        let text = fs::read_to_string(path).unwrap();
        let (expected, turns) = text.split_once("---\n").unwrap();
        let turn = |line: &str| {
            let (speaker, text) = line.split_once(": ").unwrap();
            let (speaker, mark) = speaker.split_once(" [").unwrap_or((speaker, ""));
            (speaker.into(), text.into(), mark.trim_end_matches(']').into())
        };
        Self {
            name: path.file_stem().unwrap().to_string_lossy().into(),
            expected: expected.lines().map(Expected::read).collect(),
            turns: turns.lines().map(turn).collect(),
        }
    }

    async fn run(&self, model: &Model) -> (String, Score, Score) {
        let mut log = String::new();
        let start = Instant::now();
        let (mut turns, mut ends, mut moment) = (Vec::new(), Vec::new(), 0);
        for (number, (speaker, text, _)) in self.turns.iter().enumerate() {
            turns.push(Said {
                turn: TurnId { source: SourceId(0), number: number as u32 },
                start: moment,
                speaker,
                text,
            });
            moment += text.len() as u64 * u64::from(SAMPLE_RATE) / SPEED;
            ends.push(moment);
        }
        let lists = WordLists::default();
        let call = |count: usize| Call { turns: &turns[..count], lists: &lists, language: None, room: ROOM };

        let (mut notes, mut used) = (Notes::default(), Score::default());
        let kept = env::var("STENO_TEST_KEEP").ok().map(|folder| Path::new(&folder).join(&self.name));
        let before = kept.as_ref().and_then(|kept| fs::read_to_string(kept).ok());
        if let Some(before) = &before {
            notes = serde_json::from_str(before).unwrap();
            ends.clear();
        }
        for (index, end) in ends.iter().enumerate() {
            if let Some(request) = notes.during(&call(index + 1), *end) {
                let (answer, _) = ask(model, &request).await;
                notes.take(&request, &answer).unwrap_or_else(|error| writeln!(log, "{error}: {answer}").unwrap());
                used.count(&request, &answer);
            }
        }
        _ = writeln!(log, "== {}, during: {:.0?}", self.name, start.elapsed());
        let live = self.score(&notes, used, &mut log);
        if let (Some(kept), None) = (kept, before) {
            fs::write(kept, serde_json::to_string(&notes).unwrap()).unwrap();
        }
        let (start, mut used) = (Instant::now(), Score::default());
        while let Some(request) = notes.after(&call(turns.len())) {
            let (answer, _) = ask(model, &request).await;
            notes.take(&request, &answer).unwrap_or_else(|error| writeln!(log, "{error}: {answer}").unwrap());
            used.count(&request, &answer);
        }
        _ = writeln!(log, "== {}, after: {:.0?}\n{}\n{}", self.name, start.elapsed(), notes.title, notes.summary);
        let last = self.score(&notes, used, &mut log);

        if let Ok(asked) = env::var("STENO_TEST_DRAFT") {
            let mut draft = Draft::new(&asked);
            for _ in 0..2 {
                while let Some(request) = draft.next(&call(turns.len()), &notes) {
                    let (answer, is_cut_off) = ask(model, &request).await;
                    draft
                        .take(&request, &answer, is_cut_off)
                        .unwrap_or_else(|error| writeln!(log, "{error}: {answer}").unwrap());
                }
                _ = writeln!(log, "-- draft\n{}", draft.text());
                draft.read_again();
            }
        }
        (log, live, last)
    }

    fn score(&self, notes: &Notes, mut score: Score, log: &mut String) -> Score {
        let mut found = vec![false; self.expected.len()];
        for line in notes.lines() {
            let is_here = |expected: &Expected| {
                line.turns.iter().any(|turn| {
                    let mark = &self.turns[turn.number as usize].2;
                    !mark.is_empty() && *mark == expected.mark
                })
            };
            let fits = |same_kind: bool| {
                let fits = |expected: &Expected| {
                    expected.kind.is_some() && (expected.kind == Some(line.kind)) == same_kind && expected.fits(line)
                };
                let all = || (0..self.expected.len()).filter(|index| fits(&self.expected[*index]));
                all().find(|index| is_here(&self.expected[*index])).or_else(|| all().next())
            };
            let verdict = if let Some(index) = fits(true) {
                if found[index] {
                    score.doubles += 1;
                    "double"
                } else {
                    found[index] = true;
                    score.right += 1;
                    score.right_place += usize::from(is_here(&self.expected[index]));
                    if is_here(&self.expected[index]) { "right" } else { "right, wrong place" }
                }
            } else if fits(false).is_some() {
                score.wrong_kind += 1;
                "wrong kind"
            } else if self.expected.iter().any(|expected| expected.kind.is_none() && expected.fits(line)) {
                "maybe"
            } else {
                score.made_up += 1;
                "MADE UP"
            };
            let turns: Vec<_> = line.turns.iter().map(|turn| turn.number + 1).collect();
            _ = writeln!(log, "{:20}{}: {line} {turns:?}", verdict, line.kind);
        }
        for (expected, _) in
            self.expected.iter().zip(&found).filter(|(expected, found)| expected.kind.is_some() && !**found)
        {
            score.missing += 1;
            _ = writeln!(log, "{:20}{:?} {}: {:?}", "MISSING", expected.kind.unwrap(), expected.mark, expected.words);
        }
        _ = writeln!(log, "{score}");
        score
    }
}

impl Expected {
    fn read(line: &str) -> Self {
        let (kind, words) = line.split_once(": ").unwrap();
        let (kind, mark) = kind.split_once(' ').unwrap_or((kind, ""));
        let kind = match kind {
            "decision" => Some(Kind::Decision),
            "todo" => Some(Kind::ToDo),
            "question" => Some(Kind::Question),
            _ => None,
        };
        let group = |words: &str| words.split('|').map(Into::into).collect();
        Self { kind, mark: mark.into(), words: words.split(' ').map(group).collect() }
    }

    fn fits(&self, line: &Line) -> bool {
        let line = line.to_string().to_lowercase();
        let words: Vec<_> = line.split(|char: char| !char.is_alphanumeric()).collect();
        // Long words count inside others too, because Dutch glues them together.
        let has =
            |word: &String| if word.len() < 4 { words.contains(&word.as_str()) } else { line.contains(word.as_str()) };
        self.words.iter().all(|group| group.iter().any(has))
    }
}

impl Score {
    fn count(&mut self, request: &Request, answer: &str) {
        self.requests += 1;
        self.tokens[0] += (request.system.len() + request.text.len()) / 4;
        self.tokens[1] += answer.len() / 4;
    }
}

impl AddAssign for Score {
    fn add_assign(&mut self, other: Self) {
        self.right += other.right;
        self.right_place += other.right_place;
        self.wrong_kind += other.wrong_kind;
        self.missing += other.missing;
        self.doubles += other.doubles;
        self.made_up += other.made_up;
        self.requests += other.requests;
        self.tokens = [self.tokens[0] + other.tokens[0], self.tokens[1] + other.tokens[1]];
    }
}

impl std::fmt::Display for Score {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let Self { right, right_place, wrong_kind, missing, doubles, made_up, requests, tokens: [sent, received] } =
            self;
        write!(
            f,
            "{right} right ({right_place} with the right place), {missing} missing, {made_up} made up, {wrong_kind} of the wrong kind, {doubles} double, {requests} requests, {sent} tokens in, {received} out"
        )
    }
}

async fn ask(model: &Model, request: &Request) -> (String, bool) {
    if env::var_os("STENO_TEST_SHOW").is_some() {
        println!("----\n{}\n", request.text);
    }
    let request = steno_text::Request {
        prompt: Prompt::Chat {
            system: request.system.clone(),
            messages: vec![Message { role: Role::User, text: request.text.clone() }],
            schema: request.schema.clone(),
        },
        max_tokens: request.max_tokens,
    };
    let answer = model.ask(request).finish().await.unwrap();
    if env::var_os("STENO_TEST_SHOW").is_some() {
        println!("> {}\n", answer.text);
    }
    (answer.text, answer.cut_off)
}
