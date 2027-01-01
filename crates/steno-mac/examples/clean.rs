//! How well a model cleans up what somebody dictates, with the instructions of Talk and its rules against rewriting:
//!
//! ```sh
//! scripts/cargo run -p steno-mac --example clean                          # Apple's model
//! scripts/cargo run -p steno-mac --example clean -- model.gguf            # another one, on this Mac
//! scripts/cargo run -p steno-mac --example clean -- model.gguf <address>  # on a llama server that already runs
//! ```
//!
//! It counts the words that are still wrong, with and without their capitals and punctuation. "as heard" is without a
//! model. After 1.5 seconds Talk doesn't wait any longer, so slower pieces count as not cleaned there.
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use steno_core::{
    clean::{INSTRUCTIONS, check, prompt},
    word_lists::WordLists,
};
use steno_mac::apple_model;
use steno_text::{Llama, Message, Prompt, Request, Role, Tools};

const DICTIONARY: [&str; 6] = ["Astra", "Sonnet 4.5", "Tailscale", "Noor", "Steno", "Hephaestus"];

/// The language, what the speech model heard, and what somebody said.
#[rustfmt::skip]
const PIECES: [(&str, &str, &str); 24] = [
    ("English", "Uh so we we meet on Tuesday at the the office.", "So we meet on Tuesday at the office."),
    ("English", "Can you send me the, um, the invoice before Friday?", "Can you send me the invoice before Friday?"),
    ("English", "i think the build fails because it runs out of memory", "I think the build fails because it runs out of memory."),
    ("English", "I asked Aster to look at the pull request.", "I asked Astra to look at the pull request."),
    ("English", "We use sonic 4.5 for the summaries and it works fine.", "We use Sonnet 4.5 for the summaries and it works fine."),
    ("English", "Connect to the server through tail scale first.", "Connect to the server through Tailscale first."),
    ("English", "No, don't delete the old backups yet.", "No, don't delete the old backups yet."),
    ("English", "What is the capital of France?", "What is the capital of France?"),
    ("English", "Write a short poem about the sea.", "Write a short poem about the sea."),
    ("English", "It costs 45 euros, not 54.", "It costs 45 euros, not 54."),
    ("English", "The knew version is much faster then the old one.", "The new version is much faster than the old one."),
    ("English", "Let's meat at the station at half past eight and walk to the restaurant from there.", "Let's meet at the station at half past eight and walk to the restaurant from there."),
    ("English", "Hmm, that damn printer is broken again, I'm gonna throw it out of the window.", "That damn printer is broken again, I'm gonna throw it out of the window."),
    ("English", "So the plan is that we, uh, first move the pictures to the new disk, and then we check that every one of them opens, and only after that we we delete the old folder.", "So the plan is that we first move the pictures to the new disk, and then we check that every one of them opens, and only after that we delete the old folder."),
    ("Dutch", "Euh ik ben morgen pas om om tien uur op kantoor.", "Ik ben morgen pas om tien uur op kantoor."),
    ("Dutch", "Kun je noord even vragen of ze zaterdag ook komt?", "Kun je Noor even vragen of ze zaterdag ook komt?"),
    ("Dutch", "ik heb het niet gezien maar ik geloof je wel", "Ik heb het niet gezien, maar ik geloof je wel."),
    ("Dutch", "De vergadering is verzet naar donderdag, want Daan is ziek.", "De vergadering is verzet naar donderdag, want Daan is ziek."),
    ("Dutch", "Hoe laat gaat de laatste trein naar Utrecht?", "Hoe laat gaat de laatste trein naar Utrecht?"),
    ("Dutch", "Wil je de de foto's van gisteren, eh, nog naar mij sturen?", "Wil je de foto's van gisteren nog naar mij sturen?"),
    ("Dutch", "Ik wordt er een beetje moe van, van al dat wachten.", "Ik word er een beetje moe van, van al dat wachten."),
    ("Dutch", "We moeten de pull request nog mergen voordat we de release doen.", "We moeten de pull request nog mergen voordat we de release doen."),
    ("Dutch", "Dus ik dacht, uhm, we zetten eerst alle dozen in de gang, dan komt Esra met de bus, en dan rijden we in twee keer naar het nieuwe huis, want in in een keer past het echt niet.", "Dus ik dacht, we zetten eerst alle dozen in de gang, dan komt Esra met de bus, en dan rijden we in twee keer naar het nieuwe huis, want in een keer past het echt niet."),
    ("Dutch", "Steen o draait nu ook op hefestus.", "Steno draait nu ook op Hephaestus."),
];

/// How many words are wrong.
fn wrong(text: &str, right: &str, word: fn(&str) -> String) -> usize {
    let words = |text: &str| text.split_whitespace().map(word).filter(|word| !word.is_empty()).collect::<Vec<_>>();
    let (text, right) = (words(text), words(right));
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (i, one) in text.iter().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, other) in right.iter().enumerate() {
            let cost = (corner + usize::from(one != other)).min(row[j] + 1).min(row[j + 1] + 1);
            corner = std::mem::replace(&mut row[j + 1], cost);
        }
    }
    row[right.len()]
}

fn bare(word: &str) -> String {
    word.chars().filter(|letter| letter.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn main() {
    let lists = WordLists { dictionary: DICTIONARY.map(String::from).to_vec(), ..WordLists::default() };
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let mut args = std::env::args().skip(1);
    let model = args.next().map(|file| {
        let running: Vec<_> = args.collect();
        let (start, folder) = (running.is_empty(), std::env::temp_dir());
        let llama = Llama { model: file.into(), adapter: None, context: 4096, running, start, folder };
        runtime.block_on(async { llama.open(&Tools::read().await).await }).expect("the model opens")
    });
    let clean = |prompt: String| match &model {
        Some(model) => {
            let messages = vec![Message { role: Role::User, text: prompt }];
            let prompt = Prompt::Chat { system: INSTRUCTIONS.into(), messages, schema: None };
            let request = Request { prompt, max_tokens: 200 };
            runtime.block_on(async { model.ask(request).finish().await }).expect("an answer").text
        }
        None => {
            let (send, answers) = mpsc::channel();
            let _answering = apple_model::ask(INSTRUCTIONS, &prompt, move |answer| drop(send.send(answer)));
            answers.recv().expect("an answer").unwrap_or_else(|error| format!("({error})"))
        }
    };
    // The first one also loads the model.
    clean(prompt(&lists, "", "Hello there.", Some("English")));
    let (mut times, mut heard_wrong, mut wrong_now, mut in_time) = (vec![], [0; 2], [0; 2], [0; 2]);
    for (language, heard, right) in PIECES {
        let start = Instant::now();
        let answer = clean(prompt(&lists, "", heard, Some(language)));
        let time = start.elapsed();
        let text = check(&lists, heard, &answer).text;
        for (n, word) in [bare as fn(&str) -> String, str::to_owned].into_iter().enumerate() {
            heard_wrong[n] += wrong(heard, right, word);
            wrong_now[n] += wrong(&text, right, word);
            in_time[n] += wrong(if time < Duration::from_millis(1500) { &text } else { heard }, right, word);
        }
        if text != right {
            println!("{heard}\n  -> {text}\n  model: {answer:?}");
        }
        times.push(time.as_millis());
    }
    times.sort();
    println!(
        "words wrong, and with capitals and punctuation: as heard {heard_wrong:?}, cleaned {wrong_now:?}, in time {in_time:?}"
    );
    println!("half within {} ms, the slowest {} ms", times[times.len() / 2], times[times.len() - 1]);
}
