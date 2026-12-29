mod common;

use common::{Keys, day};
use steno_store::{Audio, CallId, Delivery, Destination, DictationId, Error, Memo, StartedMemo, Store};

fn open(folder: &tempfile::TempDir) -> Store {
    Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap()
}

#[test]
fn a_repeated_memo_id_gives_the_existing_one() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(&folder);
    let StartedMemo::New(id) = store.start_memo("a1", Destination::Cursor, day(0)).unwrap() else { panic!() };
    store.record(Audio::Dictation(id)).unwrap();
    store.save_dictation(id, "buy bread", "Buy bread.").unwrap();
    // Also from a second copy, and with another destination.
    assert_eq!(open(&folder).start_memo("a1", Destination::NewNote, day(1)).unwrap(), StartedMemo::Existing(id));
    let StartedMemo::New(other) = store.start_memo("a2", Destination::NewNote, day(1)).unwrap() else { panic!() };
    assert_ne!(other, id);

    let memo = store.memo("a1").unwrap();
    assert_eq!((memo.id, memo.at, memo.cleaned.as_str()), (id, day(0), "Buy bread."));
    let expected =
        Memo { id: "a1".into(), destination: Destination::Cursor, delivery: Delivery::Waiting, is_finished: false };
    assert_eq!(memo.memo, Some(expected));
    // Dictations without a Memo id don't get in each other's way.
    let plain = [2, 3].map(|on| store.start_dictation("Mail", day(on)).unwrap());
    assert!(plain.iter().all(|id| store.dictation(*id).unwrap().memo.is_none()));
    assert_eq!(store.dictations(9).unwrap().len(), 4);
}

#[test]
fn a_memo_is_listed_until_it_is_delivered() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let undelivered = |store: &Store| -> Vec<String> {
        store.undelivered_memos().unwrap().into_iter().map(|memo| memo.memo.unwrap().id).collect()
    };
    store.start_dictation("Mail", day(0)).unwrap();
    for (id, destination, on) in [
        ("late", Destination::NewNote, 2),
        ("early", Destination::DailyNote, 1),
        ("elsewhere", Destination::OtherApp, 1),
    ] {
        store.start_memo(id, destination, day(on)).unwrap();
    }
    assert_eq!(undelivered(&store), ["early", "late"]);

    let delivery = |store: &Store| store.memo("early").unwrap().memo.unwrap().delivery;
    // An answer for a Memo that wasn't sent doesn't count, and nothing goes back.
    for (step, expected) in [
        (Delivery::Delivered, Delivery::Waiting),
        (Delivery::Sent, Delivery::Sent),
        (Delivery::Waiting, Delivery::Sent),
        (Delivery::Delivered, Delivery::Delivered),
        (Delivery::Sent, Delivery::Delivered),
    ] {
        store.set_delivery("early", step).unwrap();
        assert_eq!(delivery(&store), expected, "after {step:?}");
    }
    assert_eq!(undelivered(&store), ["late"]);
    store.finish_memo("late").unwrap();
    assert!(store.memo("late").unwrap().memo.unwrap().is_finished);

    let late = store.memo("late").unwrap().id;
    store.delete_dictation(late).unwrap();
    assert_eq!(undelivered(&store), [""; 0]);
    assert!(matches!(store.memo("late"), Err(Error::NotFound)));
    assert!(matches!(store.set_delivery("late", Delivery::Sent), Err(Error::NotFound)));
    assert!(matches!(store.finish_memo("late"), Err(Error::NotFound)));
}

#[test]
fn an_id_becomes_a_number_and_back() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = open(&folder);
    let dictation = store.start_dictation("Mail", day(0)).unwrap();
    let call = store.start_call("Plan", day(0)).unwrap();
    let (DictationId(dictation_number), CallId(call_number)) = (dictation, call);
    drop(store);
    store = open(&folder);
    assert_eq!(store.dictation(DictationId(dictation_number)).unwrap().app, "Mail");
    assert_eq!(store.call(CallId(call_number)).unwrap().title, "Plan");
    assert!(matches!(store.call(CallId(call_number + 1)), Err(Error::NotFound)));

    // A number that somebody still holds never leads to something else.
    store.delete_dictation(dictation).unwrap();
    store.stop_call(call, day(1)).unwrap();
    store.delete_call(call).unwrap();
    assert_ne!(store.start_dictation("Mail", day(2)).unwrap(), dictation);
    assert_ne!(store.start_call("Plan", day(2)).unwrap(), call);
}
