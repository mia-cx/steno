//! Notices when the owner makes the same change to a dictated word for the second time.
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use steno_core::{talk::changes, word_lists::Pair};
use steno_store::{Result, Store};

/// Somebody who is still typing isn't done yet.
const QUIET: Duration = Duration::from_secs(3);
/// After this long a change has little to do with what was heard.
const LONGEST: Duration = Duration::from_secs(5 * 60);
const NAME: &str = "noticed changes";
/// Below this many, a change can be about that one text.
const OFTEN: u32 = 2;

/// Watches one text that was written into a field.
pub struct Noticing {
    written: String,
    now: Option<String>,
    look_at: Duration,
    until: Duration,
    /// What was found in this text already.
    found: BTreeSet<String>,
}

impl Noticing {
    pub fn new(written: String, now: Duration) -> Self {
        Self { written, now: None, look_at: now + LONGEST, until: now + LONGEST, found: BTreeSet::new() }
    }

    /// Hears the text in the field after a change.
    pub fn hear(&mut self, field: String, now: Duration) {
        (self.now, self.look_at) = (Some(field), now + QUIET);
    }

    /// The cursor left the field, so what is there is what the owner wanted.
    pub fn leave(&mut self, now: Duration) {
        (self.look_at, self.until) = (now, now);
    }

    pub fn wake_at(&self) -> Duration {
        self.look_at.min(self.until)
    }

    /// What changed since the last look, once it is time.
    pub fn look(&mut self, now: Duration) -> Vec<Pair> {
        if now < self.look_at {
            return Vec::new();
        }
        self.look_at = self.until;
        let found = changes(&self.written, &self.now.take().unwrap_or_default());
        found.into_iter().filter(|pair| self.found.insert(key(pair))).collect()
    }

    pub fn is_over(&self, now: Duration) -> bool {
        now >= self.until
    }
}

fn key(pair: &Pair) -> String {
    format!("{}\n{}", pair.from.to_lowercase(), pair.to)
}

/// Counts this change, and says whether to ask about it.
pub fn count(store: &Store, pair: &Pair) -> Result<bool> {
    let mut counts: BTreeMap<String, u32> = store.setting(NAME)?.unwrap_or_default();
    let count = counts.entry(key(pair)).or_default();
    *count = count.saturating_add(1);
    let is_often = (OFTEN..u32::MAX).contains(count);
    store.set_setting(NAME, &counts)?;
    Ok(is_often)
}

/// Never asks about this change again.
pub fn refuse(store: &Store, pair: &Pair) -> Result<()> {
    let mut counts: BTreeMap<String, u32> = store.setting(NAME)?.unwrap_or_default();
    counts.insert(key(pair), u32::MAX);
    store.set_setting(NAME, &counts)
}

pub fn forget(store: &Store) -> Result<()> {
    store.set_setting(NAME, &BTreeMap::<String, u32>::new())
}
