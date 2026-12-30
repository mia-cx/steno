mod common;

use common::{Keys, SECOND, day, recordings, tone, turn};
use steno_store::{Audio, CallId, Error, Keep, Store};

fn dictate(store: &Store, on: u64, text: &str) -> Audio {
    let id = store.start_dictation("Mail", day(on)).unwrap();
    store.save_dictation(id, text, text).unwrap();
    store.record(Audio::Dictation(id)).unwrap().append(&tone(SECOND, 0.5)).unwrap();
    Audio::Dictation(id)
}

fn call(store: &mut Store, on: u64, text: &str) -> (CallId, Audio) {
    let id = store.start_call(text, day(on)).unwrap();
    let mic = store.add_source(id, common::steady("Mic")).unwrap();
    store.save_heard(id, mic, &turn(mic, 0, 0, 0, text)).unwrap();
    store.record(Audio::Call(id, mic)).unwrap().append(&tone(SECOND, 0.5)).unwrap();
    store.stop_call(id, day(on)).unwrap();
    store.complete_call(id).unwrap();
    (id, Audio::Call(id, mic))
}

#[test]
fn things_go_when_their_time_is_over() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    let has_audio = |store: &Store, audio| store.listen(audio).unwrap().is_some();
    let old = dictate(&store, 0, "zebra");
    let newer = dictate(&store, 10, "giraffe");
    let (past, past_audio) = call(&mut store, 0, "penguin");
    let running = store.start_call("still going", day(0)).unwrap();
    let running_audio = Audio::Call(running, store.add_source(running, common::steady("Mic")).unwrap());
    store.record(running_audio).unwrap().append(&tone(SECOND, 0.5)).unwrap();

    // Exactly 7 days is not longer than 7 days.
    store.clear(day(7)).unwrap();
    assert!(has_audio(&store, old));
    store.clear(day(8)).unwrap();
    assert!(!has_audio(&store, old) && has_audio(&store, newer) && has_audio(&store, past_audio));
    assert_eq!(store.dictations(10).unwrap().len(), 2);
    store.clear(day(31)).unwrap();
    assert!(!has_audio(&store, past_audio));

    store.clear(day(91)).unwrap();
    assert_eq!(store.dictations(10).unwrap().len(), 1);
    assert_eq!((store.search("zebra", 9).unwrap().len(), store.search("giraffe", 9).unwrap().len()), (0, 1));

    // Transcripts stay for ever, and nothing of a running Call goes.
    store.clear(day(9_000)).unwrap();
    assert_eq!(store.search("penguin", 9).unwrap().len(), 1);
    assert!(has_audio(&store, running_audio));
    assert_eq!(recordings(folder.path()).len(), 1);

    store.set_keep(&Keep { calls: Some(1), ..Keep::default() }).unwrap();
    store.clear(day(9_000)).unwrap();
    assert!(matches!(store.call(past), Err(Error::NotFound)));
    assert_eq!(store.search("penguin", 9).unwrap(), []);
    store.call(running).unwrap();
}

#[test]
fn what_tab_learned_goes_by_time_and_all_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    store.add_all_learned([(day(0), "zebra"), (day(10), "giraffe"), (day(20), "penguin")]).unwrap();
    let words =
        |store: &Store| store.learned::<String>().unwrap().into_iter().map(|(_, word)| word).collect::<Vec<_>>();
    store.clear(day(95)).unwrap();
    assert_eq!(words(&store), ["giraffe", "penguin"]);
    store.set_keep(&Keep { learned: None, ..Keep::default() }).unwrap();
    store.clear(day(9_000)).unwrap();
    assert_eq!(words(&store).len(), 2);
    store.delete_all_learned().unwrap();
    assert!(words(&store).is_empty());
}

#[test]
fn the_owner_can_keep_everything() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    let keep = Keep { dictations: None, dictation_audio: None, calls: None, call_audio: None, learned: None };
    store.set_keep(&keep).unwrap();
    assert_eq!(store.keep().unwrap(), keep);
    let audio = [dictate(&store, 0, "zebra"), call(&mut store, 0, "penguin").1];
    store.clear(day(9_000)).unwrap();
    assert!(audio.iter().all(|audio| store.listen(*audio).unwrap().is_some()));
    assert_eq!(store.dictations(10).unwrap().len(), 1);
}
