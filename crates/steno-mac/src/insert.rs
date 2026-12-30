//! Puts text at the cursor of another app: straight into native fields, by pasting everywhere else.
use crate::{
    ax::{Element, Write},
    clipboard::{Loan, Snapshot},
    field::{Destination, Refusal},
};
use dispatch2::{MainThreadBound, run_on_main};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

/// How long an app gets to show a text that was written straight into it.
const SETTLE: Duration = Duration::from_millis(700);
/// How long an app gets to show a text that was pasted. Until then the text stays on the clipboard, whoever read it:
/// a clipboard manager often comes first, and a slow app would get the old contents instead.
const PASTED: Duration = Duration::from_secs(5);
/// How long the owner gets to let go of Option before Command+V goes out.
const LET_GO: Duration = Duration::from_secs(2);
const LOOK_AGAIN: Duration = Duration::from_millis(30);

/// How an insertion ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Insertion {
    /// The text is in the field. Steno read it back.
    Confirmed,
    /// Nothing was written.
    Refused(Refusal),
    /// The text may be there or may still arrive, so offer Copy and don't write it again.
    Uncertain,
}

/// How a field was right before a write, to recognise the text afterwards.
struct Before<'a> {
    field: &'a Element,
    selection: (isize, isize),
    length: isize,
    /// The text on both sides of the selection.
    around: (String, String),
}

/// How much of the text on each side is compared, in UTF-16 units.
const SIDE: isize = 200;

impl<'a> Before<'a> {
    /// `None` when the field can't be read. Then nothing written into it can be confirmed.
    fn look(field: &'a Element, selection: (isize, isize)) -> Option<Self> {
        let around = Self::around(field, selection.0, selection.0 + selection.1)?;
        Some(Self { field, selection, length: field.length()?, around })
    }

    fn around(field: &Element, start: isize, end: isize) -> Option<(String, String)> {
        Some((field.read(start - SIDE, start)?, field.read(end, end + SIDE)?))
    }

    /// Whether the text stands exactly where the selection was, with the cursor right behind it and everything around
    /// it as before. The length tells a text that arrived from a cursor that only moved over the same words.
    fn has_landed(&self, text: &str) -> Option<bool> {
        let (start, count) = (self.selection.0, text.encode_utf16().count() as isize);
        let end = start + count;
        let is_place =
            self.field.selection()? == (end, 0) && self.field.length()? == self.length - self.selection.1 + count;
        Some(
            is_place
                && is_alike(&self.field.read(start, end)?, text)
                && Self::around(self.field, start, end)? == self.around,
        )
    }
}

/// A field of one line turns a line break into a space, and web pages have spaces of their own kind.
fn is_alike(found: &str, text: &str) -> bool {
    let is_same = |(a, b): (char, char)| a == b || (a.is_whitespace() && b.is_whitespace());
    found.chars().count() == text.chars().count() && found.chars().zip(text.chars()).all(is_same)
}

/// A second paste would take the first one's text for the owner's clipboard.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

impl Destination {
    /// Writes the text, if everything is still as it was when the destination was fixed. Replaces the selection. Takes
    /// up to about eight seconds, and ends as soon as the text is seen in the field. The main thread has to run its
    /// event loop meanwhile.
    pub fn insert(self, text: &str) -> Insertion {
        self.insert_if(text, || true)
    }

    /// The same, but asks right before the text goes out, once at most. With `false`, nothing is written and this ends
    /// with [`Refusal::Stopped`]. Until then it can wait for a key to come up.
    pub fn insert_if(self, text: &str, may_go: impl Fn() -> bool + Send + Sync) -> Insertion {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|broken| broken.into_inner());
        match self.write(text, &may_go) {
            Ok(true) => Insertion::Confirmed,
            Ok(false) => Insertion::Uncertain,
            Err(refusal) => Insertion::Refused(refusal),
        }
    }

    /// Says whether the text was seen in the field afterwards.
    fn write(&self, text: &str, may_go: &(impl Fn() -> bool + Sync)) -> Result<bool, Refusal> {
        let field = &self.spot.field;
        // Web editors accept a direct write and then change nothing, so they get a paste.
        if !field.takes_a_write() || self.is_in_web_page() {
            return self.paste(text, may_go);
        }
        let before = Before::look(field, self.spot.selection);
        self.check()?;
        if !may_go() {
            return Err(Refusal::Stopped);
        }
        match field.write(text) {
            // It said yes already, and nothing went out.
            Write::Refused => self.paste(text, &|| true),
            Write::Sent => Ok(self.is_seen(before, text, SETTLE)),
        }
    }

    fn paste(&self, text: &str, may_go: &(impl Fn() -> bool + Sync)) -> Result<bool, Refusal> {
        let asked = Instant::now();
        if !self.wait_until(&self.hands.keys_are_free, || asked.elapsed() > LET_GO) {
            return Err(Refusal::KeysHeld);
        }
        // The text only goes onto the clipboard when it has a place to go to.
        self.check()?;
        let snapshot = run_on_main(|mtm| {
            Snapshot::take((self.hands.board)(mtm)).map(|snapshot| MainThreadBound::new(snapshot, mtm))
        });
        let snapshot = snapshot.ok_or(Refusal::NoClipboard)?;
        let before = Before::look(&self.spot.field, self.spot.selection);
        // Reading the clipboard can take a while.
        self.check()?;
        let loan = run_on_main(|mtm| snapshot.into_inner(mtm).lend(text).map(|loan| MainThreadBound::new(loan, mtm)));
        let loan = loan.ok_or(Refusal::NoClipboard)?;
        let is_sent = self.check().and_then(|()| {
            run_on_main(|mtm| {
                // The questions to the app took a moment too. Nothing comes between this and the keys.
                self.check_app()?;
                if !loan.get(mtm).is_there() {
                    return Err(Refusal::NoClipboard);
                }
                if !may_go() {
                    return Err(Refusal::Stopped);
                }
                if (self.hands.paste)(mtm) { Ok(()) } else { Err(Refusal::NoKeys) }
            })
        });
        let is_seen = is_sent.map(|()| self.is_seen(before, text, PASTED));
        run_on_main(|mtm| Loan::give_back(loan.into_inner(mtm)));
        is_seen
    }

    /// Whether the text shows up in the field in time.
    fn is_seen(&self, before: Option<Before>, text: &str, time: Duration) -> bool {
        let sent = Instant::now();
        let has_landed = || before.as_ref().and_then(|before| before.has_landed(text)) == Some(true);
        self.wait_until(has_landed, || sent.elapsed() > time)
    }

    /// Looks again and again until it is so, or until time is up. Says which.
    fn wait_until(&self, is_so: impl Fn() -> bool, is_late: impl Fn() -> bool) -> bool {
        loop {
            if is_so() {
                return true;
            }
            if is_late() {
                return false;
            }
            (self.hands.wait)(LOOK_AGAIN);
        }
    }
}
