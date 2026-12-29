//! Puts text at the cursor of another app: straight into native fields, by pasting everywhere else.
use crate::{
    ax::{Element, Write},
    clipboard::Loan,
    field::{Destination, Refusal},
};
use dispatch2::{MainThreadBound, run_on_main};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

/// How long an app gets to show a text that was written straight into it.
const SETTLE: Duration = Duration::from_millis(700);
/// How long some app gets to read the clipboard after Command+V.
const READ: Duration = Duration::from_secs(3);
/// A clipboard manager may read first, so the text stays a little longer for the real app.
const AFTER_READ: Duration = Duration::from_secs(1);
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
    /// The end of the text before the cursor.
    lead: String,
}

/// Apps store spaces and line breaks differently, so those don't count.
fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect()
}

impl Before<'_> {
    /// Whether the text now stands right before the cursor, after the words that stood there already. The cursor has to
    /// have moved as well. That also proves a text that replaced the very same words, which counting can't.
    fn has_landed(&self, text: &str) -> bool {
        let Some(now) = self.field.selection() else { return false };
        if now.1 != 0 || now == self.selection {
            return false;
        }
        // Twice the text leaves room for line breaks that became longer, and the rest for the lead.
        let window = 2 * text.encode_utf16().count() as isize + 2 * LEAD;
        let written = self.field.read(now.0 - window, now.0);
        written.is_some_and(|written| squash(&written).ends_with(&(self.lead.clone() + &squash(text))))
    }
}

/// How much of the text before the cursor is compared, in UTF-16 units.
const LEAD: isize = 200;

/// A second paste would take the first one's text for the owner's clipboard.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

impl Destination {
    /// Writes the text, if everything is still as it was when the destination was fixed. Replaces the selection. Takes
    /// up to about six seconds, and ends as soon as the text is seen in the field. The main thread has to run its
    /// event loop meanwhile.
    pub fn insert(self, text: &str) -> Insertion {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|broken| broken.into_inner());
        match self.write(text) {
            Ok(true) => Insertion::Confirmed,
            Ok(false) => Insertion::Uncertain,
            Err(refusal) => Insertion::Refused(refusal),
        }
    }

    /// Says whether the text was seen in the field afterwards.
    fn write(&self, text: &str) -> Result<bool, Refusal> {
        // Web editors accept a direct write and then change nothing, so they get a paste.
        let field = self.spot.field.as_ref().filter(|field| field.takes_a_write() && !self.is_in_web_page());
        let Some(field) = field else { return self.paste(text) };
        let before = self.before();
        self.check()?;
        match field.write(text) {
            Write::Refused => self.paste(text),
            Write::Sent => {
                let sent = Instant::now();
                Ok(self.wait_until(|| before.as_ref().is_some_and(|b| b.has_landed(text)), || sent.elapsed() > SETTLE))
            }
        }
    }

    fn paste(&self, text: &str) -> Result<bool, Refusal> {
        let asked = Instant::now();
        if !self.wait_until(&self.hands.keys_are_free, || asked.elapsed() > LET_GO) {
            return Err(Refusal::KeysHeld);
        }
        let before = self.before();
        let loan = run_on_main(|mtm| {
            Loan::new((self.hands.board)(mtm), text, mtm).map(|loan| MainThreadBound::new(loan, mtm))
        });
        let loan = loan.ok_or(Refusal::NoClipboard)?;
        // Reading the old clipboard can take a while, so this is the last look before the keys go out.
        let is_sent = self.check().and_then(|()| {
            if run_on_main(|mtm| (self.hands.paste)(mtm)) { Ok(Instant::now()) } else { Err(Refusal::NoKeys) }
        });
        let has_landed = is_sent.map(|sent| {
            self.wait_until(
                || before.as_ref().is_some_and(|before| before.has_landed(text)),
                || match loan.get_on_main(Loan::read_at) {
                    Some(read) => read.elapsed() > AFTER_READ,
                    None => sent.elapsed() > READ,
                },
            )
        });
        run_on_main(|mtm| loan.into_inner(mtm).give_back());
        has_landed
    }

    fn before(&self) -> Option<Before<'_>> {
        let (field, selection) = (self.spot.field.as_ref()?, self.spot.selection?);
        let lead = squash(&field.read(selection.0 - LEAD, selection.0)?);
        // The first character may be half an emoji.
        Some(Before { field, selection, lead: lead.trim_start_matches(char::REPLACEMENT_CHARACTER).into() })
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
