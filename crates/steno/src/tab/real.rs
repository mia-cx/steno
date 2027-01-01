//! How long a suggestion takes, through the whole Engine with the real model, made-up fields and a real clock.
//!
//! ```sh
//! STENO_MODELS=<folder> scripts/cargo test -p steno -- --ignored --nocapture tab::real
//! ```
//!
//! `STENO_TAB=<model>` takes another one of the table, and shows what it suggests. `STENO_TEST_SERVER=<address>` takes it from
//! a llama server that already runs, here or behind a tunnel.
use super::{made_up::*, *};
use crate::{
    models::{self, Job},
    state::{Action, Mode, Switch},
    texts::Texts,
};
use core::prelude::v1::test;
use std::sync::{Arc, mpsc::channel};

/// Different apps and texts, as during a day. The model has read none of them before.
const TEXTS: [(&str, &str); 8] = [
    ("Notes", "Things to bring to the garden on Saturday: gloves, the small spade and"),
    ("Mail", "Hi Noor, thanks for the photos. The one with the red boat is"),
    ("Messages", "are you still coming over tonight or shall we"),
    ("Slack", "I looked at the build that failed. It runs out of"),
    ("Pages", "The old library stands at the end of the street, where the tram used to"),
    ("Discord", "nee joh, dat was gisteren. Ik ben morgen pas"),
    ("TextEdit", "Beste buren, volgende week wordt de stoep voor ons huis"),
    ("Linear", "The window closes when somebody presses Escape twice. It should"),
];

struct Real {
    desk: Desk,
    inbox: Receiver<Input>,
    began: Instant,
    /// When the picture of the window comes that somebody asked for.
    picture_at: Option<Instant>,
    /// Whether the model said everything it had to say.
    has_answered: bool,
}

/// About what macOS takes for a picture of a window and its text.
const PICTURE: Duration = Duration::from_millis(500);

/// The lines around the field in a made-up window, from `docs/research/tab-window/windows.json`. The ones in `near` are right
/// above it, the older ones above those, and the sidebar stands beside.
fn lines(window: &serde_json::Value) -> Vec<Line> {
    let part = |name: &str| window[name].as_array().unwrap().iter().map(|line| line.as_str().unwrap().to_owned());
    let column: Vec<_> = part("old").chain(part("near")).collect();
    let count = column.len();
    let beside = part("side").map(|text| Line { text, distance: 100_100. });
    let column = column.into_iter().enumerate().map(|(at, text)| Line { text, distance: 20. * (count - at) as f64 });
    beside.chain(column).collect()
}

fn windows() -> Vec<serde_json::Value> {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/research/tab-window/windows.json");
    let all: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    all["windows"].as_array().unwrap().clone()
}

impl Real {
    fn new(examples: usize) -> Self {
        let mut desk = Desk::new();
        if let Ok(model) = std::env::var("STENO_TAB") {
            desk.state.chosen.insert(Job::Tab, model);
            desk.state.downloaded = models::Package::all().collect();
        }
        let (tell, inbox) = channel();
        desk.models = std::env::var_os("STENO_MODELS").expect("STENO_MODELS").into();
        let texts = Arc::new(Texts::new(desk.models.clone()).unwrap());
        let servers = std::env::var("STENO_TEST_SERVER").into_iter().collect();
        let log = Log::to(desk.folder.path().join("model.log"));
        desk.fake().model = Model::Real(mac::Thinker::new(texts, servers, log, tell));
        // As many examples as fit in the prompt, because the model reads those before the first suggestion in a field. No word
        // comes twice, or the word model would answer.
        let words = std::fs::read_to_string("/usr/share/dict/words").unwrap();
        let mut words = words.lines().filter(|word| word.len() > 3).step_by(311);
        let wrote = (0..examples).map(|number| {
            let text = words.by_ref().take(16).collect::<Vec<_>>().join(" ");
            let place = Place { app: Some("com.apple.Notes".into()), ..Place::default() };
            let at = 1_779_000_000. + number as f64;
            (moment(at), Learned::from_before(true, vec![(String::new(), text, at)], place).unwrap())
        });
        desk.tabs.store.add_all_learned(wrote).unwrap();
        // What it types here comes back in the second round, and would be an example then.
        desk.set(Action::Set(Switch::LearnTyping, false));
        // The same as a click in the window, so that Tab opens the file.
        for is_on in [false, true] {
            desk.set(Action::Set(Switch::Mode(Mode::Tab), is_on));
        }
        assert_eq!(desk.tabs.passages.len(), examples);
        Self { desk, inbox, began: Instant::now(), picture_at: None, has_answered: false }
    }

    /// Lets everything happen for this long, or until the grey text shows. Says whether it does.
    fn wait(&mut self, time: Duration, until_shown: bool) -> bool {
        let until = Instant::now() + time;
        loop {
            self.desk.now = Duration::from_secs(1) + self.began.elapsed();
            self.desk.fake().time = 1_780_000_000. + self.began.elapsed().as_secs_f64();
            self.desk.settle();
            if self.desk.fake().wants_window {
                let at = *self.picture_at.get_or_insert_with(|| Instant::now() + PICTURE);
                if at <= Instant::now() {
                    self.picture_at = None;
                    self.desk.fake().see_window();
                    self.desk.settle();
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            if until_shown && self.desk.fake().shown.is_some() || left.is_zero() {
                return self.desk.fake().shown.is_some();
            }
            let wake_at = self.desk.tabs.wake_at().map_or(left, |at| at.saturating_sub(self.desk.now));
            // Only the model is real, so nothing else comes from there.
            let picture = self.picture_at.map_or(left, |at| at.saturating_duration_since(Instant::now()));
            let input = match self.inbox.recv_timeout(wake_at.min(left).min(picture)) {
                Ok(Input::Answer { ask, piece }) => {
                    self.has_answered |= piece.is_none() && ask != READY;
                    Input::Answer { ask, piece }
                }
                _ => Input::Tick,
            };
            self.desk.fake().answers.push_back(input);
        }
    }

    fn opens(&mut self, name: &str, before: &str) {
        self.desk.screen().app = Some(app(&format!("com.example.{name}"), name));
        self.desk.goes_to(Paper { id: name.into(), before: before.into(), ..Paper::default() });
    }

    /// Types one letter, and says whether the grey text shows a moment later.
    fn steps(&mut self, letter: char) -> bool {
        self.desk.screen().paper.as_mut().unwrap().before.push(letter);
        self.desk.notice();
        self.wait(Duration::from_millis(150), true)
    }

    /// Types this quickly, stops, and says how many milliseconds later the grey text is there.
    fn types(&mut self, text: &str) -> Option<f64> {
        let mut typed = Instant::now();
        for letter in text.chars() {
            self.wait(Duration::from_millis(100), false);
            typed = Instant::now();
            self.desk.screen().paper.as_mut().unwrap().before.push(letter);
            self.desk.notice();
        }
        let is_shown = self.wait(Duration::from_secs(3), true);
        let time = typed.elapsed().as_secs_f64() * 1_000.;
        if std::env::var_os("STENO_TAB").is_some() {
            println!(
                "{:?} goes on with {:?}",
                self.desk.screen().paper.as_ref().unwrap().before,
                self.desk.tabs.tab.suggestion()
            );
        }
        is_shown.then_some(time)
    }
}

fn say(name: &str, mut times: Vec<Option<f64>>) {
    let count = times.len();
    times.retain(Option::is_some);
    let mut times: Vec<f64> = times.into_iter().flatten().collect();
    times.sort_by(f64::total_cmp);
    let at = |part: f64| times.get((times.len() as f64 * part) as usize).copied().unwrap_or(f64::NAN);
    println!(
        "{name}: half within {:.0} ms, 9 of 10 within {:.0} ms, {} of {count} shown",
        at(0.5),
        at(0.9),
        times.len()
    );
}

#[test]
#[ignore = "needs the model"]
fn suggestions_come_quickly() {
    let mut real = Real::new(20);
    // The owner types on while the model loads.
    real.opens("Warm", "");
    let start = Instant::now();
    while real.desk.fake().shown.is_none() && start.elapsed() < Duration::from_secs(20) {
        for (_, text) in TEXTS {
            text.chars().take(20).take_while(|letter| !real.steps(*letter)).count();
        }
    }
    println!("while the model loads: the first after {:.0} ms", start.elapsed().as_secs_f64() * 1_000.);

    for rests in [true, false] {
        let (mut first, mut next) = (Vec::new(), Vec::new());
        for (name, text) in TEXTS {
            real.opens(&format!("{name}{rests}"), "");
            if rests {
                real.wait(Duration::from_secs(1), false);
            }
            // At least one whole word.
            let start = text.char_indices().filter(|(_, letter)| *letter == ' ').nth(1).unwrap().0 + 2;
            first.push(real.types(&text[..start]));
            for letter in text[start..].chars().take(12) {
                let asked = real.desk.fake().asked.len();
                let time = real.types(&letter.to_string());
                // Without a question, the letter was the one that the grey text began with.
                if real.desk.fake().asked.len() > asked {
                    next.push(time);
                }
            }
        }
        let how = if rests { "a second after the cursor came" } else { "at once" };
        say(&format!("the first in a field, typing {how}"), first);
        say("the next ones", next);
    }

    let paragraph =
        |(n, (_, text)): (usize, &(&str, &str))| format!("{text} again. That was number {n}, and we go on.\n");
    let long: String = TEXTS.iter().cycle().take(40).enumerate().map(paragraph).collect();
    real.opens("Long", &long);
    real.wait(Duration::from_secs(2), false);
    let times = "After all of this, we decided to go home and".chars().map(|letter| real.types(&letter.to_string()));
    say("in a long text", times.collect());
}

/// The same with a window around the field, and without. It also says what the model makes of a message in the window.
#[test]
#[ignore = "needs the model"]
fn the_window_costs_no_time_and_is_used() {
    let mut real = Real::new(20);
    real.opens("Warm", "");
    let start = Instant::now();
    while real.desk.fake().shown.is_none() && start.elapsed() < Duration::from_secs(20) {
        TEXTS[0].1.chars().take(20).take_while(|letter| !real.steps(*letter)).count();
    }
    let windows = windows();
    for (rests, thinks, has_window) in
        [(1_000, 1_000, false), (1_000, 1_000, true), (0, 1_000, false), (0, 1_000, true), (0, 750, true)]
    {
        let (mut first, mut next, mut longest) = (Vec::new(), Vec::new(), Vec::new());
        for (number, window) in windows.iter().enumerate().step_by(3) {
            real.desk.screen().window = if has_window { lines(window) } else { Vec::new() };
            real.opens(&format!("{number} {rests} {thinks} {has_window}"), "");
            real.wait(Duration::from_millis(rests), false);
            let text = window["text"].as_str().unwrap();
            let start = text.char_indices().filter(|(_, letter)| *letter == ' ').nth(1).unwrap().0 + 2;
            first.push(real.types(&text[..start]));
            // They think for a moment, and that is when the model reads the window. The last round goes on just then.
            real.wait(Duration::from_millis(thinks), false);
            let times: Vec<_> = text[start..].chars().take(12).map(|letter| real.types(&letter.to_string())).collect();
            longest.push(times.iter().flatten().copied().max_by(f64::total_cmp));
            next.extend(times);
        }
        println!(
            "\n{rests} ms after the cursor came, {thinks} ms of thought, {}",
            if has_window { "with a window" } else { "without one" }
        );
        say("the first", first);
        say("the next ones", next);
        say("the slowest of each field", longest);
    }

    // A made-up window with a message in it leads to a suggestion that uses that message.
    let mut suggests = |has_window: bool| {
        real.desk.screen().window = if has_window { lines(&windows[0]) } else { Vec::new() };
        real.opens(&format!("Message {has_window}"), "");
        real.wait(Duration::from_millis(2_000), false);
        real.types("The July invoices for");
        real.wait(Duration::from_millis(1_000), false);
        real.desk.tabs.tab.suggestion().unwrap_or_default().to_owned()
    };
    let (without, with) = (suggests(false), suggests(true));
    println!("\n\"The July invoices for\" goes on with {without:?}, and in the window with {with:?}");
    assert!(with.contains("Vandersteen") && !without.contains("Vandersteen"));
}

/// Whether a model can do the job at all. What it writes is for a person to read.
#[test]
#[ignore = "needs the model"]
fn it_goes_on_with_a_text() {
    let mut real = Real::new(0);
    for (name, text) in TEXTS {
        // Somebody who stops in the middle of a word, and after it.
        for before in [&text[..text.len() - 1], text] {
            let last = before.char_indices().next_back().unwrap().0;
            real.opens(&format!("{name}{last}"), &before[..last]);
            real.wait(Duration::from_millis(500), false);
            let asked = real.desk.fake().asked.len();
            real.has_answered = false;
            real.desk.screen().paper.as_mut().unwrap().before = before.into();
            real.desk.notice();
            real.wait(Duration::from_millis(300), false);
            // Without a question, the letter was the one that the grey text began with. Tab can also take a question back.
            let start = Instant::now();
            while real.desk.fake().asked.len() > asked && !real.has_answered && start.elapsed().as_secs() < 60 {
                real.wait(Duration::from_millis(50), false);
            }
            println!("{before:?} goes on with {:?}", real.desk.tabs.tab.suggestion());
        }
    }
}
