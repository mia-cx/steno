//! Shows whether Steno finds the text field in the app in front, which only a person at the Mac can try:
//!
//! scripts/cargo run -p steno-mac --example fields
//!
//! Then click into text fields in other apps. Every second it prints the app and what Steno found, but never the text.
//! The terminal needs control over other apps. Stop it with Control+C.
//!
//! With `-- wake` it also tries the heavier switch in an app that shows no field for three seconds. Watch whether its
//! window moves. It switches it off again afterwards. Steno itself only uses that switch for Tab, in web pages.
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use steno_mac::{App, Destination, Refusal, WebCursor};

fn look() -> (bool, String) {
    let started = Instant::now();
    let found = Destination::at_cursor();
    let time = started.elapsed().as_millis();
    match found.map(|place| place.around()) {
        Ok(Some(around)) => {
            let page = if around.is_web_page { " in a web page" } else { "" };
            let cursor = if around.caret.is_some() { "with" } else { "without" };
            let (before, selected) = (around.before.chars().count(), around.selected.chars().count());
            (
                true,
                format!(
                    "{:?}{page}, {cursor} a place for the cursor, {before} letters before the cursor, {selected} selected, {time} ms",
                    around.role
                ),
            )
        }
        Ok(None) => (false, format!("a field that can't be read, {time} ms")),
        Err(refusal) => (refusal != Refusal::NoField, format!("refused: {refusal}, {time} ms")),
    }
}

fn main() {
    let tries_the_switch = std::env::args().nth(1).as_deref() == Some("wake");
    let (mut without, mut tried) = (0, HashSet::new());
    let mut last = None;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let Some(app) = App::in_front() else { continue };
        let (is_found, seen) = look();
        println!("{}: {seen}", app.id);
        without = if is_found || last.as_ref() != Some(&app) { 0 } else { without + 1 };
        if tries_the_switch && without >= 3 && tried.insert(app.pid) {
            println!("{}: trying the heavier switch for six seconds. Watch whether its window moves", app.id);
            let _cursor = WebCursor::of(&app);
            for _ in 0..6 {
                std::thread::sleep(Duration::from_secs(1));
                println!("{}: with the switch, {}", app.id, look().1);
            }
        }
        last = Some(app);
    }
}
