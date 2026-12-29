mod common;

use common::{Keys, day};
use steno_store::Store;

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
