//! Writes held-out texts letter by letter and counts what Tab would have saved, with Steno's own prompt, examples, word
//! model and llama server.
//!
//! evaluate <gguf> <adapter or -> <texts.json> <how many texts to know> <what Tab uses> <how many texts to write>
//!
//! What Tab uses, as letters: `s` the starter examples of the first day, `e` examples from earlier writing, `w` the word
//! model, and `-` nothing but the text itself. It takes more than one way, with commas in between, and prints one line of
//! JSON for each.
//!
//! evaluate windows <gguf> <windows.json>: the same for the answers in made-up windows, first without the text around the field
//! and then with it, as Tab has it.
//! evaluate header: what stands before the text when Tab uses nothing else. Training needs the same.
//! evaluate say <gguf> <adapter or -> <file with one prompt a line>: what the server writes after each of them.

use std::{collections::HashMap, time::Instant};

use serde_json::{Value, json};
use steno_tab::{
    Context, How, Kind, MAX_TOKENS, Passage, Place, PromptSettings, Style, WordModel, around, clean, names, prompt,
    recent,
};
use steno_text::{Event, Llama, Model, Prompt, Request, Tools};

/// One text every ten minutes.
const APART: f64 = 600.0;
/// Tab doesn't suggest anything before this many letters.
const LEAST_LETTERS: usize = 3;

fn place() -> Place {
    Place { app: Some("com.example.writer".into()), app_name: Some("Writer".into()), website: None, kind: Kind::Text }
}

fn bare() -> PromptSettings {
    PromptSettings { recent: false, ..PromptSettings::default() }
}

async fn open(model: &str, adapter: &str) -> Model {
    let adapter = (adapter != "-").then(|| adapter.into());
    let folder = std::env::temp_dir();
    let llama = Llama { model: model.into(), adapter, context: 4096, running: vec![], start: true, folder };
    llama.open(&Tools::new("/opt/homebrew/bin")).await.expect("a server")
}

/// How the text goes on. It stops the model once `is_enough`.
async fn go_on(model: &Model, prompt: String, max_tokens: u32, is_enough: impl Fn(&str) -> bool) -> (String, f64) {
    let started = Instant::now();
    let mut reply = model.ask(Request { prompt: Prompt::Continue(prompt), max_tokens });
    let (mut text, mut first) = (String::new(), 0.0);
    while let Some(event) = reply.next().await {
        match event {
            Event::Text(piece) => {
                if text.is_empty() {
                    first = started.elapsed().as_secs_f64();
                }
                text += &piece;
                if is_enough(&text) {
                    let _ = reply.stop().await;
                    break;
                }
            }
            Event::End(result) => {
                result.expect("an answer");
                break;
            }
            _ => {}
        }
    }
    (text, first)
}

/// What Tab knows about the writer.
struct Known {
    uses: String,
    passages: Vec<Passage>,
    words: WordModel,
    now: f64,
    /// What stands around the field.
    window: String,
}

impl Known {
    fn new(texts: &[&str], uses: &str) -> Self {
        let passage = |(index, text): (usize, &&str)| Passage {
            how: How::Typed,
            before: String::new(),
            text: (*text).into(),
            place: place(),
            at: index as f64 * APART,
        };
        let passages: Vec<_> = texts.iter().enumerate().map(passage).collect();
        let mut words = WordModel::default();
        if uses.contains('w') {
            passages.iter().for_each(|passage| words.learn(passage));
        }
        Self { uses: uses.into(), passages, words, now: texts.len() as f64 * APART, window: String::new() }
    }

    fn prompt(&self, before: &str) -> String {
        let place = place();
        let settings = if self.uses.contains(['s', 'e']) { PromptSettings::default() } else { bare() };
        let recent = if self.uses.contains('e') { recent(&self.passages, &place, self.now) } else { Vec::new() };
        let settings = PromptSettings { screen: true, ..settings };
        prompt(&settings, &Context { recent, place, screen: &self.window, ..Context::default() }, before, "")
    }

    /// What comes without the model.
    fn finish(&self, before: &str) -> Option<String> {
        let own = self.words.complete(before, &place(), self.now);
        own.or_else(|| self.words.finish_name(before, names(&self.window).iter().map(String::as_str)))
    }
}

/// The end of the first word in a suggestion.
fn first_word(text: &str) -> &str {
    let start = text.len() - text.trim_start().len();
    let end = text[start..].find(char::is_whitespace).map_or(text.len(), |end| start + end);
    &text[..end]
}

#[tokio::main]
async fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let [model, adapter, file, count, uses, tests] = arguments[..] else {
        match arguments[..] {
            ["header"] => print!("{}", prompt(&bare(), &Context { place: place(), ..Context::default() }, "", "")),
            ["windows", model, file] => windows(&open(model, "-").await, file).await,
            ["say", model, adapter, file] => say(&open(model, adapter).await, file).await,
            _ => panic!("see the top of main.rs"),
        }
        return;
    };
    let texts: Value = serde_json::from_str(&std::fs::read_to_string(file).expect("texts")).expect("JSON");
    let part = |name: &str| -> Vec<&str> {
        texts[name].as_array().expect("a list").iter().map(|text| text.as_str().expect("a text")).collect()
    };
    let (learn, test) = (part("learn"), part("test"));
    let count: usize = count.parse().expect("a number");
    // The latest ones, as after a shorter time.
    let model = open(model, adapter).await;
    // The same question gets the same answer, so ways that ask the same don't need the model twice.
    let mut answers = HashMap::<String, (String, f64)>::new();
    for uses in uses.split(',') {
        let known = Known::new(&learn[learn.len() - count..], uses);
        write(&model, &known, &test, tests, &mut answers, [file, adapter]).await;
    }
}

/// Writes the held-out texts, and prints what came of it.
async fn write(
    model: &Model,
    known: &Known,
    test: &[&str],
    tests: &str,
    answers: &mut HashMap<String, (String, f64)>,
    [file, adapter]: [&str; 2],
) {
    let (count, uses) = (known.passages.len(), &known.uses);
    let started = Instant::now();
    let (mut results, mut waits, mut asked, mut from_words) = (Vec::new(), Vec::new(), 0, 0);
    // Spread over all held-out texts, because neighbours are about one thing.
    let tests: usize = tests.parse::<usize>().expect("a number").min(test.len());
    for text in (0..tests).map(|index| test[index * test.len() / tests]) {
        let (mut at, mut keys, mut words, mut right) = (0, 0, 0, 0);
        let mut suggestion = String::new();
        while at < text.len() {
            let (before, rest) = text.split_at(at);
            // Right between two words, where all of the next word is still to come.
            let is_start = rest.starts_with(' ');
            let can_ask = before.chars().filter(|c| c.is_alphanumeric()).count() >= LEAST_LETTERS;
            if can_ask && suggestion.is_empty() {
                let own = known.finish(before);
                suggestion = if let Some(own) = own {
                    from_words += 1;
                    own
                } else {
                    asked += 1;
                    let tidy = |raw: &str| clean(raw, false, before, &[], Style::Base);
                    // One whole word is enough to know what one press of Tab gives.
                    let enough = |raw: &str| {
                        let text = tidy(raw);
                        first_word(&text).len() < text.len() || (raw.contains('\n') && !raw.trim().is_empty())
                    };
                    let prompt = known.prompt(before);
                    if !answers.contains_key(&prompt) {
                        let answer = go_on(model, prompt.clone(), MAX_TOKENS, enough).await;
                        answers.insert(prompt.clone(), answer);
                    }
                    // An answer from an earlier way counts with the time that it took there.
                    let (raw, wait) = &answers[&prompt];
                    waits.push(*wait);
                    first_word(&tidy(raw)).to_string()
                };
            }
            words += usize::from(is_start && can_ask);
            keys += 1;
            let word = first_word(&suggestion);
            // Punctuation can still be typed behind it, but more letters would make it another word.
            let fits = !word.trim().is_empty()
                && rest.strip_prefix(word).is_some_and(|after| !after.starts_with(char::is_alphanumeric));
            if fits {
                right += usize::from(is_start);
                at += word.len();
                suggestion.clear();
                continue;
            }
            let letter = rest.chars().next().expect("not at the end");
            at += letter.len_utf8();
            // Like Tab, it keeps showing a suggestion that is being typed along.
            suggestion = suggestion.strip_prefix(letter).unwrap_or("").into();
        }
        results.push(json!([right, words, keys, text.chars().count()]));
    }
    let sum = |index: usize| results.iter().map(|one| one[index].as_f64().expect("a number")).sum::<f64>();
    waits.sort_by(f64::total_cmp);
    let report = json!({
        "texts": file, "adapter": adapter, "count": count, "uses": uses,
        "next_word": sum(0) / sum(1), "keys_saved": 1.0 - sum(2) / sum(3), "words": sum(1),
        "asked": asked, "from_words": from_words, "first_ms": waits.get(waits.len() / 2).map(|wait| wait * 1000.0),
        "prompt_letters": known.prompt(test[0]).chars().count(), "seconds": started.elapsed().as_secs_f64(),
        "each": results,
    });
    println!("{report}");
}

async fn windows(model: &Model, file: &str) {
    let all: Value = serde_json::from_str(&std::fs::read_to_string(file).expect("windows")).expect("JSON");
    let texts = |from: &Value| -> Vec<String> { serde_json::from_value(from.clone()).expect("texts") };
    let learn = texts(&all["learn"]);
    let learn: Vec<&str> = learn.iter().map(String::as_str).collect();
    for has_window in [false, true] {
        for window in all["windows"].as_array().expect("a list") {
            let mut known = Known::new(&learn, "ew");
            if has_window {
                // The sidebar stands beside, and the last line right above the field.
                let column = [texts(&window["old"]), texts(&window["near"])].concat();
                let count = column.len();
                let beside = texts(&window["side"]).into_iter().map(|line| (line, 1e6));
                let above = column.into_iter().enumerate().map(|(at, line)| (line, (count - at) as f64));
                known.window = around(&beside.chain(above).collect::<Vec<_>>(), "");
            }
            known.uses = if has_window { "ew, and the window" } else { "ew" }.into();
            let text = window["text"].as_str().expect("a text");
            write(model, &known, &[text], "1", &mut HashMap::new(), [file, "-"]).await;
        }
    }
}

async fn say(model: &Model, file: &str) {
    for prompt in std::fs::read_to_string(file).expect("prompts").lines() {
        let prompt: String = serde_json::from_str(prompt).expect("a JSON text on each line");
        let (text, _) = go_on(model, prompt, 24, |_| false).await;
        println!("{}", json!(text));
    }
}
