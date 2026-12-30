//! Puts text at the cursor of another app: straight into native fields, by pasting everywhere else.
use crate::{
    ax::{Element, Write},
    clipboard::{Loan, Snapshot},
    field::{Destination, Refusal, beside},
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

/// Decides about a text while it waits to go out. Everything is asked from other threads.
pub trait Permit: Sync {
    /// Whether the owner still wants it. With `false` nothing is written, also not to the clipboard, and the insertion ends
    /// with [`Refusal::Stopped`].
    fn is_wanted(&self) -> bool;
    /// Whether to go on waiting while a key such as Option is down.
    fn waits(&self) -> bool;
    /// Asked right before the text goes out. `false` is the same as not wanted. When the app refuses the text there, it is
    /// pasted, and everything is asked again.
    fn goes(&self) -> bool;
}

/// Waits for the keys until this moment, and then writes.
struct Until(Instant);

impl Permit for Until {
    fn is_wanted(&self) -> bool {
        true
    }

    fn waits(&self) -> bool {
        Instant::now() < self.0
    }

    fn goes(&self) -> bool {
        true
    }
}

/// A text that may have landed, to prove later that it did.
pub struct Trace(Before, String);

/// How a field was right before a write, to recognise the text afterwards.
struct Before {
    field: Element,
    selection: (isize, isize),
    length: isize,
    /// The text on both sides of the selection.
    around: (String, String),
}

impl Before {
    /// `None` when the field can't be read. Then nothing written into it can be confirmed.
    fn look(field: &Element, selection: (isize, isize)) -> Option<Self> {
        let around = beside(field, selection.0, selection.0 + selection.1)?;
        Some(Self { field: field.clone(), selection, length: field.length()?, around })
    }

    /// How much was typed right behind the text already, in UTF-16 units, when the text stands exactly where the selection
    /// was and everything around it is as before. The length tells a text that arrived from a cursor that only moved over
    /// the same words.
    fn has_landed(&self, text: &str) -> Option<isize> {
        let (start, count) = (self.selection.0, text.encode_utf16().count() as isize);
        let end = start + count;
        let (cursor, selected) = self.field.selection()?;
        let typed = cursor - end;
        let length = self.length - self.selection.1 + count + typed;
        let is_place = typed >= 0 && selected == 0 && self.field.length()? == length;
        let has_landed = is_place && is_alike(&self.field.read(start, end)?, text) && {
            let (before, after) = (beside(&self.field, start, end)?.0, beside(&self.field, end, cursor)?.1);
            (before, after) == self.around
        };
        has_landed.then_some(typed)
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
        self.insert_if(text, &Until(Instant::now() + LET_GO))
    }

    /// The same, as long as it is permitted.
    pub fn insert_if(self, text: &str, permit: &impl Permit) -> Insertion {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|broken| broken.into_inner());
        match self.write(text, permit) {
            Ok(true) => Insertion::Confirmed,
            Ok(false) => Insertion::Uncertain,
            Err(refusal) => Insertion::Refused(refusal),
        }
    }

    /// How the field is before this text goes in, for [`follow`](Self::follow). `None` when it can't be read.
    pub fn trace(&self, text: &str) -> Option<Trace> {
        Some(Trace(Before::look(&self.spot.field, self.spot.selection)?, text.into()))
    }

    /// Moves along with a text of ours that went in at this very cursor after it was fixed. Only when the field proves
    /// that: the text stands where the cursor was, with the cursor right behind it, and nothing else changed. In every
    /// other case this stays as it was, and says `false`.
    pub fn follow(&mut self, Trace(before, text): &Trace) -> bool {
        let is_here = self.spot.field == before.field && self.spot.selection == before.selection;
        let is_moved = is_here && before.has_landed(text) == Some(0);
        if is_moved {
            self.spot.selection = (before.selection.0 + text.encode_utf16().count() as isize, 0);
        }
        is_moved
    }

    /// Says whether the text was seen in the field afterwards.
    fn write(&self, text: &str, permit: &impl Permit) -> Result<bool, Refusal> {
        let field = &self.spot.field;
        // Web editors accept a direct write and then change nothing, so they get a paste.
        if !field.takes_a_write() || self.is_in_web_page() {
            return self.paste(text, permit);
        }
        // Nothing of it is read before it is surely the same place.
        self.check()?;
        let before = Before::look(field, self.spot.selection);
        self.check()?;
        if !permit.goes() {
            return Err(Refusal::Stopped);
        }
        let written = if (self.hands.is_refused)() { Write::Refused } else { field.write(text) };
        match written {
            Write::Refused => self.paste(text, permit),
            Write::Sent => Ok(self.is_seen(before, text, SETTLE)),
        }
    }

    fn paste(&self, text: &str, permit: &impl Permit) -> Result<bool, Refusal> {
        let are_free = self.wait_until(&self.hands.keys_are_free, || !permit.is_wanted() || !permit.waits());
        if !permit.is_wanted() {
            return Err(Refusal::Stopped);
        }
        if !are_free {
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
        // A clipboard manager keeps whatever is on there.
        if !permit.is_wanted() {
            return Err(Refusal::Stopped);
        }
        let loan = run_on_main(|mtm| snapshot.into_inner(mtm).lend(text).map(|loan| MainThreadBound::new(loan, mtm)));
        let loan = loan.ok_or(Refusal::NoClipboard)?;
        let is_sent = self.check().and_then(|()| {
            run_on_main(|mtm| {
                // The questions to the app took a moment too. Nothing comes between this and the keys.
                self.check_app()?;
                if !loan.get(mtm).is_there() {
                    return Err(Refusal::NoClipboard);
                }
                if !permit.goes() {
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
        let has_landed = || before.as_ref().is_some_and(|before| before.has_landed(text).is_some());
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
