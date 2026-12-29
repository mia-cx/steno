mod common;

use std::fs;

use common::{Keys, SECOND, day, files, tone};
use steno_store::{Audio, Error, Piece, Store};

/// How far a sample may be off: half a step of 16 bits, and a little for rounding.
fn step(volume: f32) -> f32 {
    volume / 32767.0 * 0.51
}

fn assert_close(heard: &[f32], said: &[f32], step: f32) {
    assert_eq!(heard.len(), said.len());
    assert!(heard.iter().zip(said).all(|(a, b)| (a - b).abs() <= step));
}

#[test]
fn a_recording_comes_back_with_its_gaps_and_from_any_moment() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&folder.path().join("store"), &Keys(folder.path().join("keys"))).unwrap();
    let audio = Audio::Dictation(store.start_dictation("Mail", day(0)).unwrap());
    assert!(store.listen(audio).unwrap().is_none());

    let sound = tone(SECOND * 5 / 2, 0.8);
    let mut recorder = store.record(audio).unwrap();
    for block in sound.chunks(700) {
        recorder.append(block).unwrap();
    }
    assert_eq!(recorder.saved_until(), 2 * SECOND as u64);
    recorder.skip_to(10 * SECOND as u64).unwrap();
    recorder.append(&sound[..100]).unwrap();
    recorder.finish().unwrap();
    // It goes on where it was, and a gap at the very end counts too.
    let mut recorder = store.record(audio).unwrap();
    recorder.append(&sound[100..200]).unwrap();
    recorder.skip_to(20 * SECOND as u64).unwrap();
    recorder.skip_to(5).unwrap();

    let mut listener = store.listen(audio).unwrap().unwrap();
    assert_eq!(listener.end(), 20 * SECOND as u64);
    let pieces: Vec<Piece> = listener.pieces_from(0).map(Result::unwrap).collect();
    let starts: Vec<u64> = pieces.iter().map(|piece| piece.start).collect();
    assert_eq!(starts, [0, 16_000, 32_000, 160_000, 160_100]);
    let heard: Vec<f32> = pieces.into_iter().flat_map(|piece| piece.samples).collect();
    assert_close(&heard, &[&sound[..], &sound[..200]].concat(), step(0.8));

    let part = listener.pieces_from(16_500).next().unwrap().unwrap();
    assert_eq!(part.start, 16_500);
    assert_close(&part.samples, &sound[16_500..32_000], step(0.8));
    // A moment inside the gap gives what comes after it.
    assert_eq!(listener.pieces_from(100_000).next().unwrap().unwrap().start, 160_000);
}

#[test]
fn a_very_quiet_microphone_loses_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    let audio = Audio::Dictation(store.start_dictation("Mail", day(0)).unwrap());
    // Far below one step of plain 16 bits, and then plain silence.
    let quiet = tone(SECOND, 0.000_01);
    let mut recorder = store.record(audio).unwrap();
    recorder.append(&quiet).unwrap();
    recorder.append(&[0.0; SECOND]).unwrap();
    let mut listener = store.listen(audio).unwrap().unwrap();
    let pieces: Vec<Piece> = listener.pieces_from(0).map(Result::unwrap).collect();
    assert_close(&pieces[0].samples, &quiet, step(0.000_01));
    assert_eq!(pieces[1].samples, [0.0; SECOND]);
}

#[test]
fn pieces_cannot_be_moved_and_damage_stays_where_it_is() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    let call = store.start_call("Plan", day(0)).unwrap();
    let audio = ["Mic", "Teams"].map(|name| Audio::Call(call, store.add_source(call, name).unwrap()));
    let mut paths = Vec::new();
    for audio in audio {
        let before = files(&folder.path().join("recordings"));
        store.record(audio).unwrap().append(&tone(SECOND * 4, 0.5)).unwrap();
        paths.extend(files(&folder.path().join("recordings")).into_keys().filter(|path| !before.contains_key(path)));
    }
    let good = fs::read(&paths[0]).unwrap();
    let size = good.len() / 4;
    let damaged = |store: &Store| -> Vec<usize> {
        let mut listener = store.listen(audio[0]).unwrap().unwrap();
        let pieces = listener.pieces_from(0).enumerate();
        pieces.filter(|(_, piece)| matches!(piece, Err(Error::Damaged))).map(|(index, _)| index).collect()
    };

    let mut swapped = good.clone();
    swapped[..2 * size].rotate_left(size);
    fs::write(&paths[0], swapped).unwrap();
    assert_eq!(damaged(&store), [0, 1]);

    let mut flipped = good.clone();
    flipped[size + 500] ^= 1;
    fs::write(&paths[0], flipped).unwrap();
    assert_eq!(damaged(&store), [1]);

    // The recording of the other Source, in the place of this one.
    fs::copy(&paths[1], &paths[0]).unwrap();
    assert!(matches!(store.listen(audio[0]), Err(Error::Damaged)));

    fs::write(&paths[0], good).unwrap();
    assert_eq!(damaged(&store), [0; 0]);
    store.delete_call(call).unwrap();
}

#[test]
fn a_half_written_last_piece_is_dropped_and_the_recording_goes_on() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    let audio = Audio::Dictation(store.start_dictation("Mail", day(0)).unwrap());
    let sound = tone(SECOND * 3, 0.5);
    store.record(audio).unwrap().append(&sound).unwrap();
    let path = files(&folder.path().join("recordings")).into_keys().next().unwrap();
    let whole = fs::read(&path).unwrap();
    let two = whole.len() / 3 * 2;

    // Cut off, and after a power cut: the full size, but the last part was never written.
    let mut hollow = whole.clone();
    hollow[two + 4096..].fill(0);
    for broken in [&whole[..two + 1], &whole[..whole.len() - 1], &hollow] {
        fs::write(&path, broken).unwrap();
        assert_eq!(store.listen(audio).unwrap().unwrap().end(), 2 * SECOND as u64);
        assert_eq!(fs::read(&path).unwrap(), broken, "listening changes nothing");
        let mut recorder = store.record(audio).unwrap();
        assert_eq!(recorder.saved_until(), 2 * SECOND as u64);
        recorder.append(&sound[2 * SECOND..]).unwrap();
        let heard: Vec<f32> =
            store.listen(audio).unwrap().unwrap().pieces_from(0).flat_map(|piece| piece.unwrap().samples).collect();
        assert_close(&heard, &sound, step(0.5));
    }
}
