use steno_core::{
    pause::Pauses,
    transcript::{
        Activity, Checkpoint, SourceId, SpeakerId, Token, Transcript, Turn, TurnChange, TurnId, Update, in_order,
    },
    turns::{MOST_VOICES, Turns},
};

const MIC: SourceId = SourceId(3);

/// Tests give moments in seconds, because people read those.
fn at(seconds: f64) -> u64 {
    (seconds * 16_000.0).round() as u64
}

fn token(text: &str, start: f64, end: f64) -> Token {
    Token { text: text.into(), start: at(start), end: at(end) }
}

fn voice(voice: u32, start: f64, end: f64) -> Activity {
    Activity { voice, start: at(start), end: at(end), level: 1.0 }
}

fn turn(number: u32, speaker: u32, start: f64, end: f64, text: &str) -> Turn {
    let (id, speaker) = (TurnId { source: MIC, number }, SpeakerId { source: MIC, number: speaker });
    Turn { id, speaker, start: at(start), end: at(end), text: text.into() }
}

/// What a model that scores every 10 ms gives between two moments, in hundredths of a second.
fn scores(talking: &[Activity], from: usize, to: usize) -> Vec<Activity> {
    let score = |frame: usize, number: u32| {
        let start = frame as f64 / 100.0;
        let talks = |a: &Activity| a.voice == number && (a.start..a.end).contains(&at(start));
        let level = if talking.iter().any(talks) { 0.9 } else { 0.05 };
        Activity { level, ..voice(number, start, start + 0.01) }
    };
    (from..to).flat_map(|frame| (0..MOST_VOICES as u32).map(move |number| score(frame, number))).collect()
}

/// What a model gives that tells who talked only once they stop, and until when nothing can be added any more.
fn stretches(talking: &[Activity], from: usize, to: usize) -> (Vec<Activity>, u64) {
    let (from, to) = (at(from as f64 / 100.0), at(to as f64 / 100.0));
    let ended = talking.iter().filter(|a| a.end > from && a.end <= to).cloned().collect();
    let going_on = talking.iter().filter(|a| a.start < to && a.end > to).map(|a| a.start).min();
    (ended, going_on.unwrap_or(to))
}

#[test]
fn the_turns_are_the_same_in_pieces_of_any_size() {
    const SECONDS: usize = 20;
    let tokens = [
        token("▁Shall", 0.6, 0.9),
        token("▁we", 0.9, 1.2),
        token("▁pa", 1.2, 1.5),
        token("int", 1.5, 1.7),
        // Words come a moment late, so this one is still from the first Speaker.
        token("▁it?", 2.05, 2.2),
        token("▁Blue", 2.3, 2.6),
        token(",", 2.6, 2.7),
        token("▁please.", 2.7, 3.05),
        // Nobody seems to talk here, and the nearest voice comes later.
        token("▁Fine", 5.0, 5.3),
        token("▁by", 6.2, 6.4),
        token("▁me", 6.4, 6.6),
        // Later than its word, which ended the same.
        token(".", 7.4, 7.5),
        // Nobody near at all: whoever spoke last. This word is stretched over the silence after it.
        token("▁So", 10.0, 12.1),
        // Exactly 1.5 seconds of silence, and then a little less.
        token("▁that", 12.1, 12.3),
        token("▁is", 13.7, 13.9),
        // Too late for the turn that it belongs to.
        token(".", 16.0, 16.1),
        // No space, but too late to belong to the word before.
        token("Good.", 18.5, 18.8),
    ];
    let talking = [voice(0, 0.5, 2.0), voice(1, 2.0, 3.5), voice(2, 6.0, 7.0)];
    let expected = Transcript {
        turns: vec![
            turn(0, 0, 0.6, 2.2, "Shall we paint it?"),
            turn(1, 1, 2.3, 3.05, "Blue, please."),
            turn(2, 2, 5.0, 6.6, "Fine by me."),
            turn(3, 2, 10.0, 10.6, "So"),
            turn(4, 2, 12.1, 13.9, "that is"),
            turn(5, 2, 18.5, 18.8, "Good."),
        ],
        ..Transcript::default()
    };

    // In hundredths of a second: how much each model hears at once, and how far the words model is
    // behind with working through it.
    for words_every in [1, 10, 128, 700, 2000] {
        for voices_every in [1, 16, 250, 1000, 2000] {
            for (delay, has_scores) in [(0, true), (0, false), (100, false), (400, true), (400, false)] {
                let (mut turns, mut transcript) = (Turns::new(MIC), Transcript::default());
                let mut given = 0;
                for now in 1..=SECONDS * 100 {
                    let moment = at(now as f64 / 100.0);
                    if now % words_every == 0 {
                        let until = moment.saturating_sub(delay * 160);
                        let ready = tokens.iter().filter(|t| t.start < until).count();
                        transcript.apply(turns.hear_words(&tokens[given..ready], until));
                        given = ready;
                    }
                    if now % voices_every == 0 {
                        let (activity, until) = if has_scores {
                            (scores(&talking, now - voices_every, now), moment)
                        } else {
                            stretches(&talking, now - voices_every, now)
                        };
                        transcript.apply(turns.hear_voices(&activity, until));
                    }
                }
                transcript.apply(turns.hear_words(&tokens[given..], at(SECONDS as f64)));
                transcript.apply(turns.finish());
                let case = format!("words {words_every}, voices {voices_every}, delay {delay}, scores {has_scores}");
                assert_eq!(transcript, expected, "{case}");
            }
        }
    }
}

#[test]
fn an_update_holds_only_what_is_new() {
    let mut turns = Turns::new(MIC);
    let id = |number| TurnId { source: MIC, number };
    let update = |changes: &[TurnChange], pending: &str, words: u64| Update {
        changes: changes.to_vec(),
        pending: pending.into(),
        resume_from: Checkpoint { moment: 0, words },
    };

    let heard = [token("▁Good", 0.2, 0.5), token("▁mor", 0.5, 0.8)];
    assert_eq!(turns.hear_words(&heard, at(0.8)), update(&[], "Good mor", 0));
    let started = TurnChange::Started(turn(0, 0, 0.2, 0.5, "Good"));
    assert_eq!(turns.hear_voices(&[voice(1, 0.0, 1.0), voice(0, 1.0, 2.0)], at(2.0)), update(&[started], "mor", 1));
    let grew = TurnChange::Grew { id: id(0), end: at(1.0), text: " morning.".into() };
    let heard = [token("ning.", 0.8, 1.0), token("▁Hi", 1.3, 1.5)];
    assert_eq!(turns.hear_words(&heard, at(2.0)), update(&[grew], "Hi", 2));
    assert_eq!(turns.hear_words(&[], at(2.9)), update(&[], "Hi", 2));
    // The silence ends the turn, before anybody says anything else.
    let next =
        [TurnChange::Finished(id(0)), TurnChange::Started(turn(1, 1, 1.3, 1.5, "Hi")), TurnChange::Finished(id(1))];
    assert_eq!(turns.hear_words(&[], at(3.0)), update(&next, "", 3));
    assert_eq!(turns.finish(), update(&[], "", 3));
}

#[test]
fn a_word_waits_for_a_voice_that_can_still_come() {
    let mut turns = Turns::new(MIC);
    turns.hear_words(&[token("▁Fine", 1.0, 1.3), token("▁by", 1.9, 2.1)], at(3.0));
    // Nobody talks during the word, and somebody may still begin close after it.
    assert_eq!(turns.hear_voices(&[], at(1.8)).changes, []);
    let started = TurnChange::Started(turn(0, 0, 1.0, 1.3, "Fine"));
    assert_eq!(turns.hear_voices(&[voice(3, 1.8, 2.4)], at(2.4)).changes, [started]);
}

#[test]
fn after_a_restart_the_words_model_begins_a_new_word() {
    let (mut turns, mut transcript) = (Turns::one_person(MIC), Transcript::default());
    transcript.apply(turns.hear_words(&[token("▁My", 0.25, 0.5), token("▁name", 0.5, 1.0)], at(1.5)));
    transcript.apply(turns.restart_words(at(1.8)));
    transcript.apply(turns.hear_words(&[token("Wij", 2.0, 2.5), token("▁hebben", 2.5, 3.0)], at(4.0)));
    transcript.apply(turns.finish());
    assert_eq!(transcript.turns, [turn(0, 0, 0.25, 3.0, "My name Wij hebben")]);
}

#[test]
fn words_that_a_crashed_model_gives_again_come_once() {
    let mut turns = Turns::new(MIC);
    let mut transcript = Transcript::default();
    transcript.apply(turns.hear_words(&[token("▁One", 1.0, 1.4), token("▁two", 1.4, 1.8)], at(2.0)));
    transcript.apply(turns.hear_words(&[token("▁three", 2.0, 2.4), token("▁fo", 2.4, 2.6)], at(2.7)));
    transcript.apply(turns.hear_voices(&[voice(0, 0.8, 1.7)], at(1.7)));
    assert_eq!(transcript.growing.as_ref().map(|turn| turn.text.as_str()), Some("One two"));
    transcript.apply(turns.restart_words(0));
    // The second time, the model puts the words at slightly other moments.
    transcript.apply(turns.hear_words(&[token("▁One", 1.05, 1.4), token("▁two", 1.4, 1.85)], at(1.9)));
    assert_eq!(transcript.pending, "");
    transcript.apply(turns.hear_words(&[token("▁three", 1.75, 2.4), token("▁fo", 2.4, 2.6)], at(2.7)));
    assert_eq!(transcript.pending, "three fo");
    transcript.apply(turns.hear_words(&[token("ur", 2.6, 2.9)], at(3.0)));
    transcript.apply(turns.hear_voices(&[voice(0, 1.7, 3.0)], at(3.0)));
    transcript.apply(turns.finish());
    assert_eq!(transcript.turns, [turn(0, 0, 1.0, 2.9, "One two three four")]);
}

#[test]
fn a_new_word_isnt_a_repeat_when_a_crash_took_the_sound_of_the_old_one() {
    // "two" was stored, but the crash took the last second of the sound before it was on the disk.
    let stored = [turn(0, 0, 1.0, 1.8, "One two")];
    let mut turns = Turns::one_person(MIC).resume(&stored, Checkpoint { moment: 0, words: 2 });
    let mut after = Transcript::default();
    after.apply(turns.hear_words(&[token("▁One", 1.0, 1.4), token("▁three", 9.0, 9.4)], at(12.0)));
    after.apply(turns.finish());
    assert_eq!(after.turns, [turn(1, 0, 9.0, 9.4, "three")]);
}

#[test]
fn after_a_crash_a_word_that_overlaps_a_stored_turn_keeps_its_own_speaker() {
    // Bob begins while Ann's last word still sounds, and his first word waits for its Speaker when the app crashes.
    let voices = [voice(0, 0.85, 3.85), voice(0, 7.85, 8.07), voice(1, 8.07, 8.3)];
    let words = [token("▁So", 1.0, 1.6), token("▁then", 1.6, 2.2), token("▁I", 2.2, 2.8), token("▁say", 2.8, 3.4)];
    let last = [token("▁Ann", 8.0, 8.4), token("▁Bob", 8.22, 8.7)];
    let mut turns = Turns::new(MIC);
    let mut transcript = Transcript::default();
    transcript.apply(turns.hear_words(&words, at(7.0)));
    transcript.apply(turns.hear_words(&last, at(8.8)));
    let update = turns.hear_voices(&voices, at(8.3));
    let resume_from = update.resume_from;
    transcript.apply(update);
    assert_eq!(transcript.growing.as_ref().map(|turn| turn.text.as_str()), Some("Ann"));
    let stored: Vec<Turn> = transcript.turns.iter().cloned().chain(transcript.growing.take()).collect();

    let mut resumed = Turns::new(MIC).resume(&stored, resume_from);
    let mut after = Transcript::default();
    for (words, until) in [(&words[..], 7.0), (&last[..], 12.0)] {
        after.apply(resumed.hear_words(words, at(until)));
    }
    after.apply(resumed.hear_voices(&voices, at(12.0)));
    after.apply(resumed.finish());
    assert_eq!(after.turns, [turn(2, 1, 8.22, 8.7, "Bob")]);
}

#[test]
fn the_moment_to_resume_from_leaves_no_word_and_no_voice_out() {
    let resume_from = |turns: &mut Turns, waits_for_voices: bool| {
        let mut moments = vec![
            turns.hear_words(&[token("▁One", 9.0, 9.4)], at(9.6)).resume_from.moment,
            turns.restart_words(at(10.0)).resume_from.moment,
            turns.hear_words(&[token("▁two", 10.5, 10.9)], at(11.0)).resume_from.moment,
        ];
        if waits_for_voices {
            moments.push(turns.hear_voices(&[voice(0, 8.8, 10.8)], at(11.0)).resume_from.moment);
        }
        moments.push(turns.hear_words(&[token("▁three", 13.0, 13.4)], at(13.5)).resume_from.moment);
        if waits_for_voices {
            moments.push(turns.hear_voices(&[voice(0, 12.8, 13.3)], at(14.0)).resume_from.moment);
        }
        moments
    };
    assert_eq!(resume_from(&mut Turns::one_person(MIC), false), [0, at(10.0), at(10.0), at(10.0)]);
    // First "One" waits for its Speaker, and then "two", which needs voices from before the model started afresh.
    assert_eq!(resume_from(&mut Turns::new(MIC), true), [0, 0, 0, 0, at(10.0), at(10.0)]);
}

#[test]
fn after_a_restart_the_voices_model_finds_the_same_speakers() {
    const CRASH: usize = 3000;
    const END: usize = 5000;
    // Ann and Bob talk before the crash and after it, partly at once. Cas only begins after it. Dan stops before it.
    let (ann, bob, cas) =
        ([(2.0, 12.0), (21.0, 27.0), (40.0, 43.0)], [(12.0, 20.0), (26.0, 30.0), (36.0, 40.0)], [(43.0, 47.0)]);
    let voices = |people: &[(u32, &[(f64, f64)])]| -> Vec<Activity> {
        people.iter().flat_map(|(n, times)| times.iter().map(|(start, end)| voice(*n, *start, *end))).collect()
    };
    let before = voices(&[(0, &ann), (1, &bob), (2, &cas), (3, &[(20.0, 21.0), (29.0, 29.8)])]);
    // The new run gives Bob the number that Ann had, and Cas the one that Bob had. It hears people a little
    // differently, and hears Cas begin just when Dan stops, which doesn't make them one person.
    let after =
        voices(&[(4, &[(2.2, 12.1), (21.2, 27.1), (40.0, 43.0)]), (0, &bob), (1, &[(29.7, 30.4), (43.0, 47.0)])]);
    let tokens = [
        token("▁Ann", 5.0, 5.4),
        token("▁Bob", 15.0, 15.4),
        token("▁Dan", 20.4, 20.8),
        token("▁Ann", 24.0, 24.4),
        token("▁Bob", 38.0, 38.4),
        token("▁Ann", 41.0, 41.4),
        token("▁Cas", 45.0, 45.4),
    ];
    let expected = [
        turn(0, 0, 5.0, 5.4, "Ann"),
        turn(1, 1, 15.0, 15.4, "Bob"),
        turn(2, 2, 20.4, 20.8, "Dan"),
        turn(3, 0, 24.0, 24.4, "Ann"),
        turn(4, 1, 38.0, 38.4, "Bob"),
        turn(5, 0, 41.0, 41.4, "Ann"),
        turn(6, 3, 45.0, 45.4, "Cas"),
    ];

    for resumed in [0, 1500, 2000] {
        for every in [10, 250, 5000] {
            for has_scores in [true, false] {
                let (mut turns, mut transcript) = (Turns::new(MIC), Transcript::default());
                transcript.apply(turns.hear_voices(&scores(&before, 0, CRASH), at(30.0)));
                transcript.apply(turns.hear_words(&tokens, at(50.0)));
                // It crashes once more before it has caught up, and numbers people in yet another way until then.
                turns.restart_voices(at(resumed as f64 / 100.0));
                transcript.apply(turns.hear_voices(&scores(&[voice(6, 21.0, 25.0)], resumed, 2500), at(25.0)));
                turns.restart_voices(at(resumed as f64 / 100.0));
                let mut from = resumed;
                while from < END {
                    let to = (from + every).min(END);
                    let (activity, until) = if has_scores {
                        (scores(&after, from, to), at(to as f64 / 100.0))
                    } else {
                        stretches(&after, from, to)
                    };
                    transcript.apply(turns.hear_voices(&activity, until));
                    from = to;
                }
                transcript.apply(turns.finish());
                assert_eq!(transcript.turns, expected, "from {resumed}, every {every}, scores {has_scores}");
            }
        }
    }
}

#[test]
fn speakers_are_found_when_the_words_catch_up_during_a_replay() {
    // Two people take turns of ten seconds, and the new run of the model swaps their numbers.
    let talking = |first: u32| -> Vec<Activity> {
        (0..13).map(|i| voice((first + i) % 2, f64::from(i) * 10.0, f64::from(i + 1) * 10.0)).collect()
    };
    let (mut turns, mut transcript) = (Turns::new(MIC), Transcript::default());
    transcript.apply(turns.hear_voices(&talking(0)[..12], at(120.0)));
    transcript.apply(turns.hear_words(&[token("▁Ann", 5.0, 5.4), token("▁Bob", 15.0, 15.4)], at(50.0)));
    turns.restart_voices(at(50.0));
    transcript.apply(turns.hear_voices(&talking(1)[5..7], at(70.0)));
    transcript.apply(turns.hear_words(&[], at(120.0)));
    transcript.apply(turns.hear_voices(&talking(1)[7..], at(130.0)));
    transcript.apply(turns.hear_words(&[token("▁Ann", 125.0, 125.4)], at(130.0)));
    let expected = [turn(0, 0, 5.0, 5.4, "Ann"), turn(1, 1, 15.0, 15.4, "Bob"), turn(2, 0, 125.0, 125.4, "Ann")];
    assert_eq!(transcript.turns, expected);
}

#[test]
fn a_stored_call_goes_on_with_its_own_turns_and_speakers() {
    // Speaker 9 comes from a Call with many people. Turn 41 is stored first, as after sorting.
    let stored = [turn(41, 0, 20.0, 28.0, "Ann"), turn(39, 9, 5.0, 9.0, "Bob"), turn(40, 9, 12.0, 19.0, "Bob")];
    let after =
        [voice(1, 4.8, 9.1), voice(1, 11.8, 18.7), voice(0, 19.9, 27.7), voice(1, 31.0, 33.0), voice(2, 34.0, 36.0)];
    let tokens = [token("▁Bob", 32.0, 32.4), token("▁Cas", 35.0, 35.4), token("▁Nobody", 45.0, 45.4)];

    // Where the voices model gets the audio from, and who it then finds.
    for (replayed_from, bob, cas) in [(Some(0.0), 9, 10), (Some(15.0), 9, 10), (None, 10, 11)] {
        let mut turns = Turns::new(MIC).resume(&stored, Checkpoint { moment: at(30.0), words: 0 });
        if let Some(from) = replayed_from {
            turns.restart_voices(at(from));
        }
        let mut transcript = Transcript::default();
        transcript.apply(turns.hear_voices(&after, at(50.0)));
        transcript.apply(turns.hear_words(&tokens, at(50.0)));
        let expected =
            [turn(42, bob, 32.0, 32.4, "Bob"), turn(43, cas, 35.0, 35.4, "Cas"), turn(44, cas, 45.0, 45.4, "Nobody")];
        assert_eq!(transcript.turns, expected, "{replayed_from:?}");
    }

    let mut one_person =
        Turns::one_person(MIC).resume(&[turn(6, 0, 1.0, 2.0, "Hello")], Checkpoint { moment: at(3.0), words: 0 });
    let update = one_person.hear_words(&[token("▁again", 3.1, 3.5)], at(5.0));
    let next = turn(7, 0, 3.1, 3.5, "again");
    assert_eq!(update.changes, [TurnChange::Started(next.clone()), TurnChange::Finished(next.id)]);
}

#[test]
fn a_call_holds_the_finished_turns_of_every_source_by_their_start() {
    let transcript = |source: u32, turns: &[(u64, u64)], growing: Option<u64>| {
        let turn = |number: usize, start: u64, end: u64| Turn {
            id: TurnId { source: SourceId(source), number: number as u32 },
            speaker: SpeakerId { source: SourceId(source), number: 0 },
            start,
            end,
            text: String::new(),
        };
        let growing = growing.map(|start| turn(turns.len(), start, start + 1));
        let turns = turns.iter().enumerate().map(|(number, (start, end))| turn(number, *start, *end)).collect();
        Transcript { turns, growing, pending: String::new() }
    };
    let sources = [transcript(0, &[(10, 20), (50, 60)], Some(70)), transcript(1, &[(5, 80), (50, 55)], Some(90))];
    let order: Vec<(u32, u32)> = in_order(&sources).iter().map(|turn| (turn.id.source.0, turn.id.number)).collect();
    assert_eq!(order, [(1, 0), (0, 0), (0, 1), (1, 1)]);
}

#[test]
fn a_pause_counts_once_and_only_after_somebody_spoke() {
    let mut pauses = Pauses::default();
    let voices = [0.1, 0.1, 0.1, 0.1, 0.9, 0.1, 0.1, 0.4, 0.1, 0.1, 0.1, 0.1, 0.9, 0.1, 0.1, 0.1];
    let heard: Vec<usize> = (0..voices.len()).filter(|i| pauses.hear(voices[*i], 4096)).collect();
    assert_eq!(heard, [10, 15]);
}

/// Two people talk before the voices model is there. One Speaker for both would be a guess that stays.
#[test]
fn after_a_pause_the_next_voice_is_heard_from_its_first_moment() {
    let mut turns = Turns::new(MIC);
    let mut all = Transcript::default();
    let mut apply = |update| all.apply(update);
    apply(turns.hear_voices(&[voice(0, 0.4, 1.4)], at(1.5)));
    apply(turns.hear_words(&[token("▁We", 0.5, 0.8), token("▁meet", 0.9, 1.3)], at(1.5)));
    apply(turns.finish());
    // Half a second later, somebody else begins at once.
    apply(turns.restart_words(at(2.0)));
    turns.restart_voices(at(2.0));
    apply(turns.hear_voices(&[voice(0, 2.0, 4.0)], at(5.0)));
    apply(turns.hear_words(&[token("▁At", 2.1, 2.4), token("▁ten", 2.5, 2.9)], at(5.0)));
    let said: Vec<_> = all.turns.iter().map(|turn| (turn.speaker.number, turn.text.as_str())).collect();
    assert_eq!(said, [(0, "We meet"), (1, "At ten")]);
}

/// A crash took the sound of a word that is in a turn already. What comes after a pause is no repeat of it.
#[test]
fn after_a_pause_no_word_is_a_repeat() {
    let known = [turn(0, 0, 0.5, 1.3, "We meet")];
    let mut turns = Turns::one_person(MIC).resume(&known, Checkpoint { moment: 0, words: 2 });
    let mut words = Vec::new();
    let mut take = |update: Update| {
        words.extend(update.changes.into_iter().filter_map(|change| match change {
            TurnChange::Started(turn) => Some(turn.text),
            _ => None,
        }));
    };
    take(turns.restart_words(0));
    take(turns.hear_words(&[token("▁We", 0.5, 0.8)], at(1.0)));
    take(turns.finish());
    take(turns.restart_words(at(1.5)));
    take(turns.hear_words(&[token("▁At", 1.6, 1.9)], at(4.0)));
    assert_eq!(words, ["At"]);
}

#[test]
fn a_model_that_breaks_off_leaves_only_words_that_are_certain() {
    let mut turns = Turns::new(MIC);
    let mut all = Transcript::default();
    all.apply(turns.hear_voices(&[voice(0, 0.4, 1.4)], at(1.5)));
    all.apply(turns.hear_words(&[token("▁We", 0.5, 0.8), token("▁meet", 0.9, 1.3), token("▁on", 1.4, 1.5)], at(1.5)));
    all.apply(turns.hear_words(&[token("▁fri", 1.5, 1.6)], at(1.6)));
    let update = turns.break_off();
    assert_eq!((update.pending.as_str(), update.resume_from), ("", Checkpoint { moment: 0, words: 3 }));
    all.apply(update);
    assert_eq!(all.turns.iter().map(|turn| turn.text.as_str()).collect::<Vec<_>>(), ["We meet on"]);
    assert!(all.growing.is_none());
}

#[test]
fn without_a_voices_model_it_stays_open_who_speaks() {
    const TENTH: u64 = steno_core::SAMPLE_RATE as u64 / 10;
    let source = SourceId(3);
    let word = |text: &str, tenth: u64| Token { text: text.into(), start: tenth * TENTH, end: (tenth + 3) * TENTH };
    let mut turns = Turns::new(source);
    let mut transcript = Transcript::default();
    turns.leave_open(true);
    transcript.apply(turns.hear_words(&[word(" we", 1), word(" meet", 5)], 40 * TENTH));
    transcript.apply(turns.hear_voices(&[], 40 * TENTH));
    turns.leave_open(false);
    transcript.apply(turns.hear_words(&[word(" on", 50), word(" friday", 55)], 90 * TENTH));
    let voice = Activity { voice: 2, start: 48 * TENTH, end: 60 * TENTH, level: 1. };
    transcript.apply(turns.hear_voices(&[voice], 90 * TENTH));
    let mut again = Turns::new(source).resume(&transcript.turns, turns.hear_words(&[], 90 * TENTH).resume_from);
    again.leave_open(true);
    transcript.apply(again.hear_words(&[word(" at", 120), word(" ten", 125)], 160 * TENTH));
    let said: Vec<_> = transcript.turns.iter().map(|turn| (turn.speaker.number, turn.text.as_str())).collect();
    assert_eq!(said, [(SpeakerId::OPEN, "we meet"), (0, "on friday"), (SpeakerId::OPEN, "at ten")]);
}
