//! Puts text at the cursor of another app: straight into native fields, by pasting everywhere else.
use crate::{ax::{self, Field, Write}, keys};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Three lines without a line break at the end, so a terminal never runs the last one.
pub const SAMPLE: &str = "Dit is een test van Steno, geschreven in één keer.\nThis line is English, with a naïve café in it.\nTot morgen 👩‍💻";

/// How long an app gets to show the text.
const SETTLE: Duration = Duration::from_millis(700);
const LOOK_AGAIN: Duration = Duration::from_millis(40);
/// Web-based apps need a moment to build the tree that accessibility reads.
const WAKE: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    Written,
    Pasted,
    /// Nothing was sent. The text waits for Copy.
    Kept,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Landing {
    Landed,
    /// The field can be read and the text is not in it.
    Missing,
    /// The field can't be read.
    Unknown,
}

/// Why Steno pasted, or why it kept the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    WebPage,
    /// The field refused the direct write, with macOS's error number.
    WriteRefused(i32),
    /// The field accepted the write, and then nothing changed.
    WriteIgnored,
    NoField,
    AlwaysPaste,
    Password,
    NoPermission,
    OtherApp,
    NoClipboard,
}

#[derive(Debug)]
/// What to do for this field, decided without touching the clipboard.
pub enum Plan {
    Done(Landing),
    Paste { reason: Reason, field: Option<Field>, before: Option<usize> },
    Keep(Reason),
}

/// Finds the field in `pid` and writes into it when it can. Blocks, so never call it on the main thread.
pub fn plan(pid: i32, text: &str, always_paste: bool) -> Plan {
    plan_for(find(pid), text, always_paste)
}

pub fn plan_for(field: Option<Field>, text: &str, always_paste: bool) -> Plan {
    let Some(field) = field else {
        // A hidden field with secure input on is most likely a password field.
        return if keys::secure_input_is_on() { Plan::Keep(Reason::Password) } else { Plan::Paste { reason: Reason::NoField, field: None, before: None } };
    };
    if field.is_password() {
        return Plan::Keep(Reason::Password);
    }
    let before = field.holds(text);
    let paste = |reason, field| Plan::Paste { reason, field: Some(field), before };
    if field.is_in_web_page() {
        return paste(Reason::WebPage, field);
    }
    if always_paste {
        return paste(Reason::AlwaysPaste, field);
    }
    match field.write(text) {
        Write::Refused(code) => paste(Reason::WriteRefused(code), field),
        Write::Accepted => match landed(&field, text, before) {
            Landing::Missing => paste(Reason::WriteIgnored, field),
            landing => Plan::Done(landing),
        },
        // Pasting now could insert the text twice.
        Write::Unclear(_) => Plan::Done(landed(&field, text, before)),
    }
}

/// Reads the field until the text shows up or time runs out. Blocks.
pub fn landed(field: &Field, text: &str, before: Option<usize>) -> Landing {
    let Some(before) = before else { return Landing::Unknown };
    let started = Instant::now();
    loop {
        match field.holds(text) {
            Some(now) if now > before => return Landing::Landed,
            None => return Landing::Unknown,
            _ if started.elapsed() > SETTLE => return Landing::Missing,
            _ => std::thread::sleep(LOOK_AGAIN),
        }
    }
}

fn find(pid: i32) -> Option<Field> {
    let usable = || ax::field(pid).ok().filter(|field| field.is_password() || field.takes_text());
    usable().or_else(|| {
        ax::wake(pid, "AXManualAccessibility");
        let started = Instant::now();
        while started.elapsed() < WAKE {
            std::thread::sleep(LOOK_AGAIN);
            if let Some(field) = usable() {
                return Some(field);
            }
        }
        None
    })
}
