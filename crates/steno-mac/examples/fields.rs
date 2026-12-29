//! Shows whether Steno finds the text field in the app in front, which only a person at the Mac can try:
//!
//! scripts/cargo run -p steno-mac --example fields
//!
//! Then click into text fields in other apps. Every second it prints the app and what Steno found, but never the text.
//! The terminal needs control over other apps. Stop it with Control+C.
//!
//! With `-- wake` it also tries the heavier switch in an app that shows no field for three seconds, and says whether that
//! helps and whether the window moved. It switches it off again afterwards. Steno itself doesn't use that switch.
use objc2_application_services::AXUIElement;
use objc2_core_foundation::{CFBoolean, CFString};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use steno_mac::{App, Destination, Refusal};

fn look() -> (bool, String) {
    let started = Instant::now();
    let found = Destination::at_cursor();
    let time = started.elapsed().as_millis();
    match found.map(|place| place.around()) {
        Ok(Some(around)) => {
            let page = if around.is_web_page { " in a web page" } else { "" };
            let (before, selected) = (around.before.chars().count(), around.selected.chars().count());
            (
                true,
                format!("{:?}{page}, {before} letters before the cursor, {selected} selected, {time} ms", around.role),
            )
        }
        Ok(None) => (false, format!("a field that can't be read, {time} ms")),
        Err(refusal) => (refusal != Refusal::NoField, format!("refused: {refusal}, {time} ms")),
    }
}

fn switch(app: &App, is_on: bool) {
    // SAFETY: the attribute takes a yes or no, and apps that don't know it refuse it.
    unsafe {
        let name = CFString::from_static_str("AXEnhancedUserInterface");
        AXUIElement::new_application(app.pid).set_attribute_value(&name, CFBoolean::new(is_on));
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
            switch(&app, true);
            for _ in 0..6 {
                std::thread::sleep(Duration::from_secs(1));
                println!("{}: with the switch, {}", app.id, look().1);
            }
            switch(&app, false);
        }
        last = Some(app);
    }
}
