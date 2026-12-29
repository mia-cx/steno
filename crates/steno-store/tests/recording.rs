mod common;

use std::fs;

use common::{Keys, SECOND, day, recordings, tone};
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
    drop(recorder);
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
    let store = Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    let call = store.start_call("Plan", day(0)).unwrap();
    let audio = ["Mic", "Teams"].map(|name| Audio::Call(call, store.add_source(call, name).unwrap()));
    let mut paths = Vec::new();
    for audio in audio {
        let before = recordings(folder.path());
        store.record(audio).unwrap().append(&tone(SECOND * 4, 0.5)).unwrap();
        paths.extend(recordings(folder.path()).into_keys().filter(|path| !before.contains_key(path)));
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
    assert_eq!(damaged(&store), [0, 1, 2, 3]);

    fs::write(&paths[0], good).unwrap();
    assert_eq!(damaged(&store), [0; 0]);
}

#[test]
fn a_half_written_last_piece_is_dropped_and_the_recording_goes_on() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(folder.path(), &Keys(folder.path().join("keys"))).unwrap();
    let audio = Audio::Dictation(store.start_dictation("Mail", day(0)).unwrap());
    let sound = tone(SECOND * 5, 0.5);
    store.record(audio).unwrap().append(&sound[..2 * SECOND]).unwrap();
    let path = recordings(folder.path()).into_keys().next().unwrap();
    let size = fs::read(&path).unwrap().len() / 2;

    // Cut off early and late, and after a power cut: the full size, but the content was never written.
    for (saved, broken) in (2..).zip([1, size - 1, size]) {
        let mut file = fs::read(&path).unwrap();
        file.resize(file.len() + broken, 0);
        fs::write(&path, &file).unwrap();
        assert_eq!(store.listen(audio).unwrap().unwrap().end(), (saved * SECOND) as u64);
        assert_eq!(fs::read(&path).unwrap(), file, "listening changes nothing");
        let mut recorder = store.record(audio).unwrap();
        assert_eq!(recorder.saved_until(), (saved * SECOND) as u64);
        recorder.append(&sound[saved * SECOND..(saved + 1) * SECOND]).unwrap();
        let sound = &sound[..(saved + 1) * SECOND];
        let heard: Vec<f32> =
            store.listen(audio).unwrap().unwrap().pieces_from(0).flat_map(|piece| piece.unwrap().samples).collect();
        assert_close(&heard, sound, step(0.5));
    }
}
