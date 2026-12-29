//! Tries the real keyboard, microphone and other apps, which no test may touch:
//!
//! scripts/cargo run -p steno-mac --example try
//!
//! Hold Option+Space in any app, say something and let go. It writes a test sentence there and shows what happened. The
//! terminal needs the permissions, because macOS counts this as part of it. Stop it with Control+C.
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use std::{sync::Mutex, thread::JoinHandle};
use steno_mac::{
    Destination, Insertion, Press, Refusal, Shortcuts,
    microphone::{Event, Recording},
    permissions::{self, Microphone, Pane, Permissions},
};

const TEXT: &str = "Dit is een test van Steno, with a naïve café in it. 👩‍💻";

struct Talk {
    recording: Option<Recording>,
    destination: JoinHandle<Result<Destination, Refusal>>,
}

fn start() -> Talk {
    let (mut is_first, mut loudest) = (true, 0f32);
    let recording = Recording::start(None, move |event| match event {
        Event::Device(name) => println!("microphone: {}", name.as_deref().unwrap_or("none")),
        Event::Audio(chunk) => {
            if std::mem::take(&mut is_first) {
                println!("first sound {} ms after the key", chunk.at / 16);
            }
            if chunk.level() > loudest {
                loudest = chunk.level();
                println!("loudest so far {loudest:.3}");
            }
        }
    });
    if let Err(error) = &recording {
        println!("no recording: {error}");
    }
    Talk { recording: recording.ok(), destination: std::thread::spawn(Destination::at_cursor) }
}

fn finish(talk: Talk) {
    if let Some(recording) = talk.recording {
        recording.stop();
    }
    let destination = talk.destination.join().expect("no panic");
    match destination.map_or_else(Insertion::Refused, |destination| destination.insert(TEXT)) {
        Insertion::Confirmed => println!("written, and seen in the field\n"),
        Insertion::Refused(why) => println!("nothing written: {why}\n"),
        Insertion::Uncertain => println!("maybe written. Is it there?\n"),
    }
}

fn main() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let now = Permissions::now();
    println!("{now:?}. macOS calls the page for control \"{}\".", Pane::Control.name());
    if now.microphone == Microphone::NotAsked {
        permissions::ask_for_microphone();
    }
    let talk = Mutex::new(None);
    let on_press = move |_, press| match press {
        Press::Down => *talk.lock().unwrap() = Some(start()),
        Press::Up => {
            if let Some(talk) = talk.lock().unwrap().take() {
                std::thread::spawn(|| finish(talk));
            }
        }
    };
    let shortcuts = Shortcuts::new(on_press, mtm).expect("shortcuts");
    shortcuts.turn_on("alt+space".parse().expect("a shortcut")).expect("no other app has Option+Space");
    println!("Hold Option+Space in any app.\n");
    app.run();
}
