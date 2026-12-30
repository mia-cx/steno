mod common;

use common::{Keys, day};
use steno_store::{Audio, Hit, Store};

#[test]
fn a_dictation_remembers_whether_it_reached_its_field() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    let [landed, lost] = [0, 1].map(|on| store.start_dictation("com.apple.mail", day(on)).unwrap());
    for id in [landed, lost] {
        store.save_dictation(id, "raw", "clean").unwrap();
    }
    store.mark_inserted(landed).unwrap();
    assert!(store.dictation(landed).unwrap().is_inserted && !store.dictation(lost).unwrap().is_inserted);
}

#[test]
fn a_discarded_dictation_is_nowhere_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let open = || Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    let mut store = open();
    let [secret, other] = [0, 1].map(|on| store.start_dictation("Mail", day(on)).unwrap());
    store.record(Audio::Dictation(secret)).unwrap().append(&[0.5; 32_000]).unwrap();
    store.save_dictation(secret, "secret plan", "secret plan").unwrap();
    store.save_dictation(other, "plan", "plan").unwrap();

    store.set_discarded(&[secret], true).unwrap();
    let ids = |store: &Store| store.dictations(9).unwrap().iter().map(|it| it.id).collect::<Vec<_>>();
    assert_eq!(ids(&store), [other]);
    assert_eq!(store.search("plan", 9).unwrap(), [Hit::Dictation(other)]);
    store.set_discarded(&[secret], false).unwrap();
    assert_eq!(ids(&store), [other, secret], "Undo brings it back");

    store.set_discarded(&[secret], true).unwrap();
    drop(store);
    store = open();
    assert_eq!((ids(&store), store.discarded().unwrap()), (vec![other], vec![secret]));
    store.delete_dictation(secret).unwrap();
    assert!(store.discarded().unwrap().is_empty() && store.listen(Audio::Dictation(secret)).unwrap().is_none());
    store.set_discarded(&[secret], false).unwrap();
    assert_eq!(ids(&store), [other]);
}
