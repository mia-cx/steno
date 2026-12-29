use steno_core::{
    pause::Pauses,
    transcript::{SpeakerId, Transcript, Turn},
    turns::{MOST_SPEAKERS, Turns, Voice, WordPiece},
};

fn piece(text: &str, start: f64, end: f64) -> WordPiece {
    WordPiece { text: text.into(), start, end }
}

fn turn(id: u32, speaker: u32, start: f64, end: f64, text: &str) -> Turn {
    Turn { id, speaker: SpeakerId(speaker), start, end, text: text.into() }
}

fn voice(speaker: u32, start: f64, end: f64) -> Voice {
    Voice { speaker: SpeakerId(speaker), start, end, level: 1.0 }
}

/// What a model that scores every 10 ms gives between two moments, in hundredths of a second.
fn scores(talking: &[Voice], from: usize, to: usize) -> Vec<Voice> {
    let score = |frame: usize, speaker: u32| {
        let talks = |v: &Voice| v.speaker.0 == speaker && (v.start * 100.0..v.end * 100.0).contains(&(frame as f64));
        let level = if talking.iter().any(talks) { 0.9 } else { 0.05 };
        Voice { level, ..voice(speaker, frame as f64 / 100.0, (frame + 1) as f64 / 100.0) }
    };
    (from..to).flat_map(|frame| (0..MOST_SPEAKERS as u32).map(move |speaker| score(frame, speaker))).collect()
}

/// What a model gives that tells who talked only once they stop, and until when nothing can be added any more.
fn stretches(talking: &[Voice], from: usize, to: usize) -> (Vec<Voice>, f64) {
    let (from, to) = (from as f64 / 100.0, to as f64 / 100.0);
    let ended = talking.iter().filter(|v| v.end > from && v.end <= to).cloned().collect();
    let going_on = talking.iter().find(|v| v.start < to && v.end > to);
    (ended, going_on.map_or(to, |v| v.start))
}

#[test]
fn the_turns_are_the_same_in_pieces_of_any_size() {
    const SECONDS: usize = 20;
    let pieces = [
        piece("▁Shall", 0.6, 0.9),
        piece("▁we", 0.9, 1.2),
        piece("▁pa", 1.2, 1.5),
        piece("int", 1.5, 1.7),
        // Words come a moment late, so this one is still from the first Speaker.
        piece("▁it?", 2.05, 2.2),
        piece("▁Blue", 2.3, 2.6),
        piece(",", 2.6, 2.7),
        piece("▁please.", 2.7, 3.05),
        // Nobody seems to talk here, and the nearest voice comes later.
        piece("▁Fine", 5.0, 5.3),
        piece("▁by", 6.2, 6.4),
        piece("▁me", 6.4, 6.6),
        // Long after its word.
        piece(".", 16.0, 16.1),
        // Nobody near at all: whoever spoke last.
        piece("▁Good.", 18.5, 18.8),
    ];
    let talking = [voice(0, 0.5, 2.0), voice(1, 2.0, 3.5), voice(2, 6.0, 7.0)];
    let expected = Transcript {
        turns: vec![
            turn(0, 0, 0.6, 2.2, "Shall we paint it?"),
            turn(1, 1, 2.3, 3.05, "Blue, please."),
            turn(2, 2, 5.0, 18.8, "Fine by me. Good."),
        ],
        pending: String::new(),
    };

    // In hundredths of a second: how much each model hears at once, and how late the words come.
    for words_every in [1, 10, 128, 700, 2000] {
        for voices_every in [1, 16, 250, 1000, 2000] {
            for (delay, has_scores) in [(0, true), (0, false), (100, false), (400, true), (400, false)] {
                let mut turns = Turns::new();
                let mut given = 0;
                for now in 1..=SECONDS * 100 {
                    if now % words_every == 0 {
                        let ready = pieces.iter().filter(|p| p.start * 100.0 + delay as f64 <= now as f64).count();
                        turns.hear_words(&pieces[given..ready], now as f64 / 100.0);
                        given = ready;
                    }
                    if now % voices_every == 0 {
                        let (voices, until) = if has_scores {
                            (scores(&talking, now - voices_every, now), now as f64 / 100.0)
                        } else {
                            stretches(&talking, now - voices_every, now)
                        };
                        turns.hear_voices(&voices, until);
                    }
                }
                turns.hear_words(&pieces[given..], SECONDS as f64);
                let case = format!("words {words_every}, voices {voices_every}, delay {delay}, scores {has_scores}");
                assert_eq!(turns.finish(), expected, "{case}");
            }
        }
    }
}

#[test]
fn a_word_is_pending_until_its_speaker_is_known() {
    let mut turns = Turns::new();
    turns.hear_words(&[piece("▁Good", 0.2, 0.5), piece("▁mor", 0.5, 0.8)], 1.0);
    assert_eq!(turns.transcript(), &Transcript { turns: vec![], pending: "Good mor".into() });
    turns.hear_voices(&[voice(1, 0.0, 1.0)], 1.0);
    assert_eq!(turns.transcript(), &Transcript { turns: vec![turn(0, 1, 0.2, 0.5, "Good")], pending: "mor".into() });
}

#[test]
fn a_word_waits_for_a_voice_that_can_still_come() {
    let mut turns = Turns::new();
    turns.hear_words(&[piece("▁Fine", 1.0, 1.3), piece("▁by", 1.9, 2.1)], 3.0);
    // Nobody talks during the word, and somebody may still begin close after it.
    turns.hear_voices(&[], 1.8);
    assert_eq!(turns.transcript().turns, []);
    turns.hear_voices(&[voice(3, 1.8, 2.4)], 2.4);
    assert_eq!(turns.transcript().turns, [turn(0, 3, 1.0, 1.3, "Fine")]);
}

#[test]
fn after_a_restart_words_start_afresh_and_keep_their_times() {
    let mut turns = Turns::one_person();
    turns.hear_words(&[piece("▁My", 0.25, 0.5), piece("▁name", 0.5, 1.0)], 2.0);
    turns.restart_words();
    turns.hear_words(&[piece("Wij", 0.5, 1.0), piece("▁hebben", 1.0, 1.5)], 4.0);
    assert_eq!(turns.finish().turns, [turn(0, 0, 0.25, 3.5, "My name Wij hebben")]);
}

#[test]
fn a_pause_counts_once_and_only_after_somebody_spoke() {
    let mut pauses = Pauses::default();
    let voices = [0.1, 0.1, 0.1, 0.1, 0.9, 0.1, 0.1, 0.4, 0.1, 0.1, 0.1, 0.1, 0.9, 0.1, 0.1, 0.1];
    let heard: Vec<usize> = (0..voices.len()).filter(|i| pauses.hear(voices[*i], 0.256)).collect();
    assert_eq!(heard, [10, 15]);
}
