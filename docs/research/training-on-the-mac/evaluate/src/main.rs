//! Writes held-out texts letter by letter and counts what Tab would have saved, with Steno's own prompt, examples, word
//! model and llama server.
//!
//! evaluate <gguf> <adapter or -> <texts.json> <how many texts to know> <what Tab uses> <how many texts to write>
//!
//! What Tab uses, as letters: `s` the starter examples of the first day, `e` examples and a description from earlier
//! writing, `w` the word model, and `-` nothing but the text itself. It takes more than one way, with commas in between,
//! and prints one line of JSON for each. The parts of `e` and what could replace them:
//!
//! - `r`: what was written last. `x`: five more of those.
//! - `v`: the description.
//! - `m`: texts about the same subject by Apple's embeddings, from `meaning.swift` as the program in `MEANING`. `k` is `m`
//!   that chooses after three words and then every eight, so that the prompt stays the same for longer.
//! - `l`: chosen as often as `k`, by the words that both have, where a seldom one counts more. `o`: only by seldom ones.
//! - `p`: phrases, with `PHRASE` as `<words before it> <share> <evidence>`.
//!
//! evaluate header: what stands before the text when Tab uses nothing else. Training needs the same.
//! evaluate phrases <texts.json> <how many texts to know>: how often a phrase is right, for each certainty, on the texts
//! that nothing else is tested with. This needs no model.
//! evaluate say <gguf> <adapter or -> <file with one prompt a line>: what the server writes after each of them.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    io::{BufRead, BufReader, Write},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    time::Instant,
};

use serde_json::{Value, json};
use steno_tab::{
    Context, How, Kind, MAX_TOKENS, Passage, Place, PromptSettings, Style, WordModel, clean, describe_voice, prompt,
    recent, similar,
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

/// Stands in for an embedding model: the words of a text, where a rare word counts more.
struct Meaning(HashMap<String, f32>);

impl Meaning {
    const SIZE: usize = 1024;

    fn words(text: &str) -> impl Iterator<Item = String> {
        text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase)
    }

    fn new<'a>(texts: impl Iterator<Item = &'a str>) -> Self {
        let mut counts = HashMap::<String, f32>::new();
        texts.flat_map(Self::words).for_each(|word| *counts.entry(word).or_default() += 1.0);
        Self(counts)
    }

    fn of(&self, text: &str) -> Vec<f32> {
        let mut vector = vec![0.0; Self::SIZE];
        for word in Self::words(text) {
            let mut hash = DefaultHasher::new();
            word.hash(&mut hash);
            vector[hash.finish() as usize % Self::SIZE] += 1.0 / (1.0 + self.0.get(&word).unwrap_or(&0.0)).sqrt();
        }
        vector
    }
}

/// Apple's embeddings, from a small Swift program: a JSON text on each line in, and its numbers out.
struct Apple(RefCell<(ChildStdin, BufReader<ChildStdout>)>);

impl Apple {
    fn start() -> Self {
        let program = std::env::var("MEANING").expect("the program of meaning.swift");
        let mut child = Command::new(program).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("it starts");
        Self(RefCell::new((child.stdin.take().expect("in"), BufReader::new(child.stdout.take().expect("out")))))
    }

    /// Empty when there is nothing to go on.
    fn of(&self, text: &str) -> Vec<f32> {
        let (to, from) = &mut *self.0.borrow_mut();
        writeln!(to, "{}", json!(text)).expect("it listens");
        let mut line = String::new();
        from.read_line(&mut line).expect("it answers");
        serde_json::from_str(&line).expect("numbers")
    }
}

/// The first three words, or eleven, or nineteen, as far as they are there. Nothing before that.
fn calm(before: &str) -> &str {
    let ends: Vec<_> = before.match_indices(' ').map(|(at, _)| at).collect();
    let count = ends.len().checked_sub(3).map(|more| more / 8 * 8 + 3);
    count.map_or("", |count| &before[..ends[count - 1]])
}

/// How certain a phrase has to be, from `PHRASE`.
fn phrase() -> (usize, f64, f64) {
    let all = std::env::var("PHRASE").expect("PHRASE");
    let [words, share, evidence] = all.split(' ').collect::<Vec<_>>()[..] else { panic!("three numbers") };
    (words.parse().expect("a number"), share.parse().expect("a number"), evidence.parse().expect("a number"))
}

/// What Tab knows about the writer.
struct Known {
    uses: String,
    passages: Vec<Passage>,
    vectors: Vec<Vec<f32>>,
    meaning: Meaning,
    voice: String,
    words: WordModel,
    apple: Option<(Apple, Vec<Vec<f32>>)>,
    now: f64,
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
        let meaning = Meaning::new(texts.iter().copied());
        let mut words = WordModel::default();
        if uses.contains('w') {
            passages.iter().for_each(|passage| words.learn(passage));
        }
        let apple = uses.contains(['m', 'k']).then(|| {
            let apple = Apple::start();
            let vectors = texts.iter().map(|text| apple.of(text)).collect();
            (apple, vectors)
        });
        Self {
            apple,
            uses: uses.into(),
            vectors: texts.iter().map(|text| meaning.of(text)).collect(),
            voice: describe_voice(texts.iter().rev().take(200).copied()).unwrap_or_default(),
            now: texts.len() as f64 * APART,
            passages,
            meaning,
            words,
        }
    }

    /// All texts except these, because nothing has to be in the prompt twice.
    fn others<'a>(&'a self, vectors: &'a [Vec<f32>], already: &[&Passage]) -> Vec<(&'a Passage, &'a [f32])> {
        let all = self.passages.iter().zip(vectors.iter().map(Vec::as_slice));
        all.filter(|(passage, _)| !already.contains(passage)).collect()
    }

    /// The texts that share the rarest words with this one, without any that are in the prompt already.
    fn sharing(&self, about: &str, already: &[&Passage], most: f32, weight: fn(f32) -> f32) -> Vec<&Passage> {
        let mut rare: HashMap<String, f32> =
            Meaning::words(about).filter_map(|word| self.meaning.0.get(&word).map(|count| (word, *count))).collect();
        rare.retain(|_, count| *count <= most);
        let score = |passage: &Passage| -> f32 {
            let words: HashSet<String> = Meaning::words(&passage.text).collect();
            rare.iter().filter(|(word, _)| words.contains(*word)).map(|(_, count)| weight(*count)).sum()
        };
        let others = self.passages.iter().filter(|passage| !already.contains(passage));
        let mut scored: Vec<_> = others.map(|passage| (score(passage), passage)).collect();
        scored.retain(|(score, _)| *score > 0.0);
        scored.sort_by(|left, right| right.0.total_cmp(&left.0).then(right.1.at.total_cmp(&left.1.at)));
        scored.into_iter().take(5).map(|(_, passage)| passage).collect()
    }

    fn prompt(&self, before: &str) -> String {
        let place = place();
        if self.uses.contains(['r', 'v', 'm', 'k', 'o', 'l', 'x']) {
            let uses = |part| self.uses.contains(part);
            let settings = PromptSettings {
                recent: uses('r'),
                similar: self.uses.contains(['m', 'k', 'o', 'l', 'x']),
                voice: uses('v'),
                ..PromptSettings::default()
            };
            let recent = if uses('r') { recent(&self.passages, &place, self.now) } else { Vec::new() };
            let similar = if let Some((apple, vectors)) = &self.apple {
                let about = if uses('k') { calm(before) } else { before };
                similar(self.others(vectors, &recent), &apple.of(about), &place, self.now)
            } else if uses('o') {
                self.sharing(calm(before), &recent, (self.passages.len() as f32 / 50.0).max(3.0), |count| 1.0 / count)
            } else if uses('l') {
                self.sharing(calm(before), &recent, f32::MAX, |count| 1.0 / count.sqrt())
            } else if uses('x') {
                let others = self.others(&self.vectors, &recent);
                steno_tab::recent(others.into_iter().map(|(passage, _)| passage), &place, self.now)
            } else {
                Vec::new()
            };
            let voice = &self.voice;
            let context = Context { recent, similar, voice, place, ..Context::default() };
            return prompt(&settings, &context, before, "");
        }
        if !self.uses.contains('e') {
            let settings = if self.uses.contains('s') { PromptSettings::default() } else { bare() };
            return prompt(&settings, &Context { place, ..Context::default() }, before, "");
        }
        let settings = PromptSettings { similar: true, voice: true, ..PromptSettings::default() };
        let vectors = self.vectors.iter().map(Vec::as_slice);
        let context = Context {
            recent: recent(&self.passages, &place, self.now),
            similar: similar(self.passages.iter().zip(vectors), &self.meaning.of(before), &place, self.now),
            voice: &self.voice,
            place,
            ..Context::default()
        };
        prompt(&settings, &context, before, "")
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
            ["phrases", file, count] => phrases(file, count.parse().expect("a number")),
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
    let phrase = uses.contains('p').then(phrase);
    let started = Instant::now();
    let (mut results, mut waits, mut asked, mut from_words) = (Vec::new(), Vec::new(), 0, 0);
    let (mut phrases, mut right_phrases) = (0, 0);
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
                let own = known.words.complete(before, &place(), known.now);
                let next = phrase.filter(|_| own.is_none());
                let next = next.and_then(|(words, share, evidence)| known.words.next(before, words, share, evidence));
                suggestion = if let Some(own) = own {
                    from_words += 1;
                    own
                } else if let Some(next) = next {
                    phrases += 1;
                    let after = rest.strip_prefix(next.as_str());
                    right_phrases += usize::from(after.is_some_and(|after| !after.starts_with(char::is_alphanumeric)));
                    next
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
                        waits.push(answer.1);
                        answers.insert(prompt.clone(), answer);
                    }
                    let raw = &answers[&prompt].0;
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
        "asked": asked, "from_words": from_words, "phrases": phrases, "right_phrases": right_phrases, "first_ms": waits.get(waits.len() / 2).map(|wait| wait * 1000.0),
        "prompt_letters": known.prompt(test[0]).chars().count(), "seconds": started.elapsed().as_secs_f64(),
        "each": results,
    });
    println!("{report}");
}

fn phrases(file: &str, count: usize) {
    let texts: Value = serde_json::from_str(&std::fs::read_to_string(file).expect("texts")).expect("JSON");
    let part = |name: &str| -> Vec<&str> {
        texts[name].as_array().expect("a list").iter().map(|text| text.as_str().expect("a text")).collect()
    };
    let (learn, stop) = (part("learn"), part("stop"));
    let known = Known::new(&learn[learn.len() - count..], "w");
    // Every place where a next word starts.
    let places: Vec<_> =
        stop.iter().flat_map(|text| text.match_indices(' ').map(|(at, _)| text.split_at(at))).collect();
    for words in 1..=4 {
        for share in [0.5, 0.7, 0.9] {
            for evidence in [2.0, 3.0, 5.0] {
                let said = places.iter().filter_map(|(before, rest)| {
                    let next = known.words.next(before, words, share, evidence)?;
                    let after = rest.strip_prefix(next.as_str());
                    Some(after.is_some_and(|after| !after.starts_with(char::is_alphanumeric)))
                });
                let said: Vec<bool> = said.collect();
                let right = said.iter().filter(|is_right| **is_right).count();
                println!("{words} {share} {evidence}: {right} of {} right, {} places", said.len(), places.len());
            }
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
