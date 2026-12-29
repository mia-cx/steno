//! Asks the real model, because only that shows that Rust, Swift and macOS fit together.
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use steno_mac::{
    Error,
    apple_model::{State, ask, state},
};

const INSTRUCTIONS: &str = "You correct dictated text. Fix misheard words, punctuation and capitals, and remove \
                            hesitations and stutters. Keep everything else. Return only the corrected text.";
const LONGEST: Duration = Duration::from_secs(60);

fn is_ready() -> bool {
    let state = state();
    if state != State::Ready {
        println!("SKIP the model can't answer on this Mac now: {state:?}");
    }
    state == State::Ready
}

#[test]
fn it_cleans_up_a_dictated_sentence() {
    if !is_ready() {
        return;
    }
    // The first one also loads the model.
    for name in ["first", "second"] {
        let (send, answers) = mpsc::channel();
        let started = Instant::now();
        let _answering = ask(INSTRUCTIONS, "uh so we we meet on tuesday at the the office", move |answer| {
            send.send(answer).unwrap();
        });
        let answer = answers.recv_timeout(LONGEST).expect("an answer in time").expect("no failure");
        println!("the {name} answer took {} ms: {answer}", started.elapsed().as_millis());
        let words = answer.to_lowercase();
        assert!(words.contains("we meet on tuesday at the office") && !words.contains("uh"), "{answer}");
    }
}

#[test]
fn it_stops_when_nobody_waits_any_more() {
    if !is_ready() {
        return;
    }
    let (send, answers) = mpsc::channel();
    let answering = ask("You write stories.", "Write a story of a thousand words about a boat.", move |answer| {
        send.send(answer).unwrap();
    });
    std::thread::sleep(Duration::from_millis(300));
    let stopped = Instant::now();
    drop(answering);
    assert_eq!(answers.recv_timeout(LONGEST), Ok(Err(Error::Stopped)));
    println!("it stopped after {} ms", stopped.elapsed().as_millis());
    assert!(answers.recv_timeout(Duration::from_millis(200)).is_err(), "the callback comes once");
}
