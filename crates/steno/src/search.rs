//! The search on Home. It runs outside of the thread of the window, because a search through a year of Calls takes longer than a
//! frame.
use crate::{
    engine::entry_of,
    state::{Deleted, Entry, Kind, State},
};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use std::{
    collections::{BTreeSet, HashMap, hash_map},
    ops::Range,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};
use steno_core::transcript::TurnId;
use steno_store::{CallId, Hit, Source, Speakers, Store, find_words};

/// One result, with the words that it was found by.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub at: ZonedDateTime,
    pub what: What,
    /// Empty when only a name was found.
    pub text: String,
    /// Where the words are in that.
    pub words: Vec<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Dictated(Entry),
    /// The title of this Call or somebody in it. The entry is without its text.
    Call(Entry),
    Said {
        call: CallId,
        title: String,
        /// `None` for the Notes.
        who: Option<String>,
        /// The moment to open the Call at.
        turn: Option<TurnId>,
    },
}

/// Shared by the window and its searches. Every search has a number, and only the last one counts.
#[derive(Clone, Default)]
pub struct Search(Arc<Shared>);

#[derive(Default)]
struct Shared {
    /// A connection of its own. Until the store is open, only names are found.
    store: Mutex<Option<Store>>,
    /// What a demo has in place of a store.
    made_up: Option<fn(&str, &State) -> Vec<Found>>,
    newest: AtomicU64,
}

impl Search {
    pub fn made_up(find: fn(&str, &State) -> Vec<Found>) -> Self {
        Self(Arc::new(Shared { made_up: Some(find), ..Shared::default() }))
    }

    pub fn read_from(&self, store: Option<Store>) {
        *self.0.store.lock().unwrap_or_else(PoisonError::into_inner) = store;
    }

    /// The number of a new search. Those from before are of no use any more.
    pub fn begin(&self) -> u64 {
        self.0.newest.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn is_newest(&self, number: u64) -> bool {
        self.0.newest.load(Ordering::Relaxed) == number
    }

    /// The newest results, at most this many. `None` when another search began meanwhile.
    pub fn find(&self, number: u64, words: &str, state: &State, most: usize) -> Option<Vec<Found>> {
        let store = self.0.store.lock().unwrap_or_else(PoisonError::into_inner);
        // Somebody who types fast doesn't wait for every letter.
        if !self.is_newest(number) {
            return None;
        }
        let mut all = store.as_ref().map(|store| texts(store, words, state, most)).unwrap_or_default();
        all.extend(self.0.made_up.into_iter().flat_map(|find| find(words, state)));
        let dictated = |found: &Found| if let What::Dictated(entry) = &found.what { Some(entry.id) } else { None };
        let known: BTreeSet<_> = all.iter().filter_map(dictated).collect();
        let names = names(words, state).filter(|found| dictated(found).is_none_or(|id| !known.contains(&id)));
        all.extend(names.take(most));
        all.sort_by(|a, b| b.at.cmp(&a.at));
        all.truncate(most);
        self.is_newest(number).then_some(all)
    }
}

/// What has the words in the name of its app, in its title or in the names of its people.
fn names<'a>(words: &'a str, state: &'a State) -> impl Iterator<Item = Found> + 'a {
    state.history.iter().filter_map(move |entry| {
        let about = match &entry.kind {
            Kind::Dictated { app, .. } => state.app(app)?.name.clone(),
            Kind::Call { title, speakers, .. } => format!("{title} {}", speakers.join(" ")),
        };
        find_words(&about, words)?;
        let (at, id, kind) = (entry.at.clone(), entry.id, entry.kind.clone());
        let what = if let Kind::Call { .. } = kind {
            What::Call(Entry { id, at: at.clone(), kind, raw: String::new(), cleaned: None })
        } else {
            What::Dictated(entry.clone())
        };
        Some(Found { at, what, text: String::new(), words: Vec::new() })
    })
}

/// What has them in its own text.
fn texts(store: &Store, words: &str, state: &State, most: usize) -> Vec<Found> {
    let mut titles: HashMap<CallId, &str> = HashMap::new();
    for entry in state.history.iter() {
        if let Kind::Call { id, title, .. } = &entry.kind {
            titles.insert(*id, title);
        }
    }
    titles.extend(state.call.iter().map(|call| (call.id, call.title.as_str())));
    let deleted: BTreeSet<_> = match &state.deleted {
        Some(Deleted::Entries(entries)) => entries.iter().map(|entry| entry.id).collect(),
        _ => BTreeSet::new(),
    };
    let mut people: HashMap<CallId, (Speakers, Vec<Source>)> = HashMap::new();
    let mut texts = Vec::new();
    // Something can be deleted while this reads, so what is gone is left out.
    for hit in store.search(words, most).unwrap_or_default() {
        let Ok(found) = store.found(hit, words) else { continue };
        let what = match hit {
            Hit::Dictation(id) => store.dictation(id).ok().map(entry_of).map(What::Dictated),
            Hit::Turn(call, _) | Hit::Notes(call) => titles.get(&call).and_then(|title| {
                if let hash_map::Entry::Vacant(place) = people.entry(call) {
                    place.insert((store.speakers(call).ok()?, store.call(call).ok()?.sources));
                }
                let (speakers, sources) = &people[&call];
                let who = found.turn.filter(|_| matches!(hit, Hit::Turn(..)));
                Some(What::Said {
                    call,
                    title: (*title).to_owned(),
                    who: who.map(|(_, speaker)| speakers.shown(speaker, sources)),
                    turn: found.turn.map(|(turn, _)| turn),
                })
            }),
        };
        let is_there = |what: &What| !matches!(what, What::Dictated(entry) if deleted.contains(&entry.id));
        let at = Timestamp::try_from(found.at).unwrap_or_default().to_zoned_datetime(TimeZone::system());
        texts.extend(what.filter(is_there).map(|what| Found { at, what, text: found.text, words: found.words }));
    }
    texts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{calls::CALL, demo, made_up::Keys};
    use core::prelude::v1::test;
    use std::{sync::Arc, time::SystemTime};
    use steno_core::transcript::{SpeakerId, Turn, TurnChange, Update};
    use steno_store::NewSource;

    /// A text for Mail and a Call with two people, in a store and on Home.
    fn all() -> (tempfile::TempDir, Search, State, CallId) {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::open(folder.path(), &Keys::new(folder.path().join("keys"))).unwrap();
        let text = store.start_dictation("com.apple.mail", SystemTime::now()).unwrap();
        store.save_dictation(text, "the beds are for noor", "The beds are for Noor.").unwrap();
        let call = store.start_call("Plans", SystemTime::now()).unwrap();
        let source = NewSource { key: "app", name: "Teams", is_owner: false, is_steady: true };
        let source = store.add_source(call, source).unwrap();
        for (number, text) in (0..).zip(["beds along the wall", "and the compost"]) {
            let (id, speaker) = (TurnId { source, number }, SpeakerId { source, number });
            let turn = Turn { id, speaker, start: u64::from(number) * 160_000, end: 0, text: text.into() };
            let changes = vec![TurnChange::Started(turn), TurnChange::Finished(id)];
            store.save_heard(call, source, &Update { changes, ..Update::default() }).unwrap();
        }
        store.name_speaker(call, SpeakerId { source, number: 1 }, "Noor").unwrap();
        let mut state = demo::state();
        let speakers = vec!["Speaker 1".into(), "Noor".into()];
        let kind = Kind::Call { id: call, title: "Plans".into(), minutes: 1, speakers };
        let entry =
            Entry { id: CALL + call.0 as u64, at: ZonedDateTime::now(), kind, raw: "long".into(), cleaned: None };
        state.history = Arc::new(vec![entry, entry_of(store.dictation(text).unwrap())]);
        let search = Search::default();
        search.read_from(Some(store));
        (folder, search, state, call)
    }

    #[test]
    fn it_finds_texts_turns_and_names() {
        let (_folder, search, state, call) = all();
        let find = |words: &str| {
            let found = search.find(search.begin(), words, &state, 9).unwrap();
            let line = |found: Found| match found.what {
                What::Dictated(entry) => format!("{} / {}", entry.raw, found.text),
                What::Call(entry) => format!("{:?} / {}", entry.raw, found.text),
                What::Said { title, who, turn, .. } => {
                    format!("{title}, {}, {} / {}", who.unwrap(), turn.unwrap().number, found.text)
                }
            };
            found.into_iter().map(line).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()
        };
        let text = "the beds are for noor / The beds are for Noor.";
        assert_eq!(find("bed"), ["Plans, Speaker 1, 0 / beds along the wall", text]);
        assert_eq!(find("compost"), ["Plans, Noor, 1 / and the compost"]);
        // Somebody's name finds the Call too, and the name of an app its texts, but no text twice.
        assert_eq!(find("noor"), ["\"\" / ", text]);
        assert_eq!(find("mail"), ["the beds are for noor / "]);
        assert_eq!(find("mail zebra"), [""; 0]);
        // What was deleted a moment ago is still in the store.
        let mut state = state.clone();
        state.apply(crate::state::Action::DeleteEntry(CALL + call.0 as u64));
        assert_eq!(search.find(search.begin(), "compost", &state, 9), Some(vec![]));
    }

    #[test]
    fn an_older_search_gives_nothing() {
        let (_folder, search, state, _) = all();
        let (old, new) = (search.begin(), search.begin());
        assert_eq!(search.find(old, "bed", &state, 9), None);
        assert_eq!(search.find(new, "bed", &state, 9).unwrap().len(), 2);
        assert_eq!(search.find(new, "bed", &state, 1).unwrap().len(), 1);
    }
}
