//! Following a field: when to ask, what to show, and what to learn.

use steno_core::word_lists::Pair;
use steno_tab::{By, Ending, Episode, Field, Focus, How, Key, Kind, Learned, Passage, Place, Question, Step, Tab};

fn focus_in(id: &str, kind: Kind, before: &str, after: &str) -> Focus {
    let field = Field { before: before.into(), selected: String::new(), after: after.into() };
    Focus {
        id: id.into(),
        place: Place { app: Some("com.example.Chat".into()), kind, ..Place::default() },
        field,
        composing: false,
    }
}

fn focus(before: &str) -> Focus {
    focus_in("editor", Kind::Text, before, "")
}

fn text(text: &str) -> Key {
    Key::Text(text.into())
}

/// A field with this text, and an answer to the question about it.
fn tab_with(before: &str, answer: &str, finished: bool) -> (Tab, Question) {
    let mut tab = Tab::default();
    let question = tab.read(focus(before), 0.0).ask.expect("a question");
    tab.answer(question.id, answer, finished, 0.0);
    (tab, question)
}

fn suggestions(step: &Step) -> Vec<(How, &str, &str)> {
    step.learned
        .iter()
        .filter_map(|learned| match learned {
            Learned::Suggestion(passage) => Some((passage.how, passage.before.as_str(), passage.text.as_str())),
            Learned::Wrote(_) => None,
        })
        .collect()
}

fn episode(step: Step) -> Episode {
    step.learned
        .into_iter()
        .find_map(|learned| match learned {
            Learned::Wrote(episode) => Some(episode),
            Learned::Suggestion(_) => None,
        })
        .expect("an episode")
}

#[test]
fn asks_once_there_are_three_letters() {
    for (before, asks) in [("", false), (" \n\t", false), ("hi ", false), ("hey", true), ("a b c", true)] {
        assert_eq!(Tab::default().read(focus(before), 0.0).ask.is_some(), asks, "{before:?}");
    }
}

#[test]
fn a_question_says_which_word_is_half_finished() {
    let half = |before| Tab::default().read(focus(before), 0.0).ask.unwrap().half_word;
    assert_eq!(half("Do anythi").as_deref(), Some("anythi"));
    assert_eq!(half("Do anything "), None);
    assert_eq!(half("hello @mia"), None);
    assert_eq!(half("plan b"), None);
}

#[test]
fn typing_along_shortens_the_suggestion_without_a_new_question() {
    let (mut tab, _) = tab_with("thank", " you very much", true);
    assert_eq!(tab.suggestion(), Some(" you very much"));
    for (typed, left) in [(" ", Some("you very much")), ("you", Some(" very much")), (" very much", None)] {
        assert_eq!(tab.key(text(typed), 1.0).ask, None);
        assert_eq!(tab.suggestion(), left);
    }
    // The word may still go on, so only a space asks again.
    assert_eq!(tab.key(text("!"), 1.0).ask, None);
    assert_eq!(tab.key(text(" "), 1.0).ask.unwrap().before, "thank you very much! ");
}

#[test]
fn typing_something_else_asks_again() {
    let (mut tab, old) = tab_with("thank", " you", true);
    tab.key(text(" "), 1.0);
    let new = tab.key(text("n"), 1.0).ask.unwrap();
    assert_eq!((tab.suggestion(), new.before.as_str()), (None, "thank n"));
    assert!(!tab.wants(old.id) && tab.wants(new.id));
}

#[test]
fn an_answer_that_comes_too_late_is_ignored() {
    let mut tab = Tab::default();
    let old = tab.read(focus("than"), 0.0).ask.unwrap();
    let new = tab.key(text("k"), 0.1).ask.unwrap();
    tab.answer(old.id, "ks", true, 0.2);
    assert_eq!(tab.suggestion(), None);
    tab.answer(new.id, " you", true, 0.3);
    assert_eq!(tab.suggestion(), Some(" you"));

    let (mut tab, question) = tab_with("thank", " y", false);
    tab.key(Key::Other, 1.0);
    tab.answer(question.id, " you", true, 1.0);
    assert_eq!(tab.suggestion(), None);
}

#[test]
fn typing_can_run_ahead_of_an_answer_that_still_streams_in() {
    let (mut tab, question) = tab_with("say", " hel", false);
    assert_eq!(tab.key(text(" hel"), 1.0).ask, None);
    assert_eq!(tab.suggestion(), None);
    tab.answer(question.id, " hello wor", false, 1.0);
    assert_eq!(tab.suggestion(), Some("lo wor"));
    tab.key(text("lo "), 1.0);
    tab.answer(question.id, " hello world", true, 1.0);
    assert_eq!(tab.suggestion(), Some("world"));

    let (mut tab, question) = tab_with("say", " hel", false);
    tab.key(text(" help"), 1.0);
    assert!(tab.answer(question.id, " hello", false, 1.0).ask.is_some(), "the answer went another way");
}

#[test]
fn takes_a_word_or_everything() {
    let (mut tab, question) = tab_with("until", " Thursday, if that wor", false);
    let taken = tab.take_word(1.0).unwrap();
    assert_eq!((taken.text.as_str(), taken.ask), (" Thursday,", None));
    assert_eq!(tab.suggestion(), Some(" if that wor"));
    tab.answer(question.id, " Thursday, if that works for you", true, 1.0);
    assert_eq!(tab.take_all(1.0).unwrap().text, " if that works for you");
    assert_eq!(tab.take_word(1.0), None);
}

#[test]
fn asks_for_the_next_suggestion_before_this_one_runs_out() {
    let (mut tab, _) = tab_with("thank", " you very much", true);
    let next = tab.take_word(1.0).unwrap().ask.expect("two words left");
    assert_eq!((next.before.as_str(), next.half_word), ("thank you very much", None));
    assert_eq!(tab.take_word(1.1).unwrap().ask, None, "already asked");
    tab.answer(next.id, " for", false, 1.2);
    assert_eq!(tab.suggestion(), Some(" much"));
    assert_eq!(tab.take_word(1.3).unwrap().ask, None);
    assert_eq!(tab.suggestion(), Some(" for"));
    tab.answer(next.id, " for checking", true, 1.4);
    assert_eq!(tab.suggestion(), Some(" for checking"));
}

#[test]
fn typing_on_after_a_suggestion_stops_the_question_asked_in_advance() {
    let (mut tab, _) = tab_with("thank", " you very much", true);
    let next = tab.take_word(1.0).unwrap().ask.unwrap();
    tab.key(text(" very much"), 1.1);
    assert!(tab.wants(next.id));
    tab.key(text("!"), 1.2);
    assert!(!tab.wants(next.id));
}

#[test]
fn asks_again_when_the_next_suggestion_came_back_empty() {
    let (mut tab, _) = tab_with("thank", " you", true);
    assert!(tab.take_all(1.0).unwrap().ask.is_some());

    let (mut tab, _) = tab_with("thank", " you very much", true);
    let next = tab.take_word(1.0).unwrap().ask.unwrap();
    tab.answer(next.id, "", true, 1.1);
    assert!(tab.take_all(1.2).unwrap().ask.is_some());
}

#[test]
fn reading_the_field_only_asks_when_something_changed() {
    let mut tab = Tab::default();
    let first = tab.read(focus("than"), 0.0).ask.unwrap();
    assert_eq!(tab.read(focus("than"), 0.4).ask, None);
    assert!(tab.wants(first.id));
    assert_eq!(tab.read(focus("thank"), 0.8).ask.unwrap().before, "thank");

    // An app that is slow to show what was typed doesn't take the suggestion away.
    let (mut tab, _) = tab_with("thank", " you", true);
    tab.key(text(" y"), 1.0);
    assert_eq!(tab.read(focus("thank"), 1.1).ask, None);
    assert_eq!(tab.suggestion(), Some("ou"));
}

#[test]
fn a_suggestion_survives_two_failed_reads() {
    let (mut tab, _) = tab_with("thank", " you", true);
    tab.read_failed(0.4);
    tab.read_failed(0.8);
    assert_eq!(tab.suggestion(), Some(" you"));
    tab.read_failed(1.2);
    assert_eq!(tab.suggestion(), None);
    assert!(tab.read(focus("thank"), 1.6).ask.is_some());
}

#[test]
fn letters_typed_into_a_field_that_cannot_be_read_never_reach_the_model() {
    let mut tab = Tab::default();
    tab.read(focus("mia"), 0.0);
    let question = tab.key(text("hunter2"), 0.1).ask.unwrap();
    tab.read_failed(0.2);
    assert!(!tab.wants(question.id));
    assert_eq!(tab.leave().learned, []);

    // The same field after all.
    let mut tab = Tab::default();
    tab.read(focus("mia"), 0.0);
    tab.key(text("hunter2"), 0.1);
    tab.read_failed(0.2);
    assert!(tab.read(focus("mia"), 1.6).ask.is_some());
    assert_eq!(tab.leave().learned, []);
}

#[test]
fn text_that_did_not_get_into_the_field_leaves_no_trace() {
    let (mut tab, _) = tab_with("thank", " you very much", true);
    tab.take_word(1.0);
    tab.write_failed();
    assert_eq!(tab.suggestion(), None);
    assert_eq!(tab.read(focus("thank"), 1.2).learned, []);
    assert_eq!(tab.leave().learned, []);
}

#[test]
fn what_was_there_and_is_gone_was_deleted() {
    let (mut tab, _) = tab_with("thank", " you very much", true);
    tab.reads_only = true;
    tab.take_word(1.0);
    // The app is slow, so the rest still waits behind it.
    assert_eq!(tab.read(focus("thank"), 1.1).ask, None);
    assert_eq!(tab.suggestion(), Some(" very much"));
    tab.write_confirmed();
    let step = tab.read(focus("thank"), 1.2);
    assert!(step.ask.is_some() && step.learned.is_empty());
    assert_eq!(tab.suggestion(), None);
}

#[test]
fn after_a_write_that_nobody_is_sure_of_the_field_teaches_nothing() {
    let (mut tab, _) = tab_with("thank", " you very much", true);
    tab.reads_only = true;
    tab.read(focus("thank "), 0.5);
    tab.take_word(1.0);
    let before = episode(tab.write_unsure("editor"));
    assert_eq!((before.end.as_str(), before.edits.len()), ("thank ", 1));
    // It landed after all, and somebody goes on.
    for (time, written) in [(1.2, "thank you"), (1.4, "thank you "), (1.6, "thank you a"), (1.8, "thank you al")] {
        assert_eq!(tab.read(focus(written), time).learned, []);
    }
    assert_eq!(tab.leave().learned, []);
    // Coming back makes it no surer.
    tab.read(focus("thank you al"), 5.0);
    tab.read(focus("thank you all"), 5.2);
    assert_eq!(tab.leave().learned, []);
}

#[test]
fn only_a_part_of_the_same_line_is_kept_with_a_text() {
    let long = format!("somebody else's line\n{}", "word ".repeat(80));
    let (mut tab, _) = tab_with(&long, "and more", true);
    tab.take_all(1.0);
    let step = tab.read(focus(&format!("{long}and more")), 1.1);
    let [(How::Taken, before, "and more")] = suggestions(&step)[..] else { panic!("{step:?}") };
    assert_eq!(before, "word ".repeat(40));
    // Apps write the end of a line in more than one way.
    for end in ["\n", "\r\n", "\r", "\u{2028}", "\u{2029}", "\u{b}", "\u{c}", "\u{85}"] {
        let line = format!("somebody else's line{end}mine");
        let (mut tab, _) = tab_with(&line, " or", true);
        tab.take_all(1.0);
        let step = tab.read(focus(&format!("{line} or")), 1.1);
        assert_eq!(suggestions(&step), [(How::Taken, "mine", " or")], "{end:?}");
    }
}

#[test]
fn a_field_that_was_left_is_gone_from_memory() {
    let (mut tab, _) = tab_with("the tulips", " are in the shed", true);
    tab.take_word(1.0);
    tab.key(text(" x"), 1.1);
    tab.read(focus("the tulips are x"), 1.2);
    assert!(format!("{tab:?}").contains("tulips"));
    drop(tab.leave());
    let left = format!("{tab:?}");
    assert!(!left.contains("tulips") && !left.contains("shed"), "{left}");
}

#[test]
fn after_a_click_nothing_counts_until_the_field_is_read_again() {
    let (mut tab, _) = tab_with("dear team", " and all", true);
    tab.key(text(","), 1.0);
    tab.key(Key::Other, 1.1);
    tab.read(focus("dear team,"), 1.15);
    tab.key(Key::Other, 1.16);
    // This could be a password field by now.
    assert_eq!(tab.key(text("hunter2"), 1.2), Step::default());
    let step = tab.leave();
    assert_eq!(episode(step).end, "dear team,");
    assert_eq!(tab.key(text("hunter2"), 1.3), Step::default());
}

#[test]
fn deletes_a_selection_or_one_whole_character() {
    let asked = |focus: Focus, key: Key| {
        let mut tab = Tab::default();
        tab.read(focus, 0.0);
        let question = tab.key(key, 0.1).ask.unwrap();
        (question.before, question.after)
    };
    let family = "👨‍👩‍👧‍👦";
    let beside = |before: &str, after: &str| focus_in("editor", Kind::Text, before, after);
    assert_eq!(asked(beside(&format!("hey{family}"), "B"), Key::Backspace), ("hey".into(), "B".into()));
    assert_eq!(asked(beside("hey", &format!("{family}B")), Key::Delete), ("hey".into(), "B".into()));
    let mut selected = beside("hey ", "!");
    selected.field.selected = "there".into();
    assert_eq!(asked(selected.clone(), Key::Backspace), ("hey ".into(), "!".into()));
    assert_eq!(asked(selected, text("you")), ("hey you".into(), "!".into()));
}

#[test]
fn typing_becomes_one_edit_until_the_cursor_goes_elsewhere() {
    let mut tab = Tab::default();
    tab.read(focus("hel"), 0.0);
    tab.key(text("l"), 0.1);
    tab.key(text("o"), 0.2);
    tab.read(focus("hello"), 0.3);
    let written = episode(tab.read(focus_in("other", Kind::Text, "different", ""), 1.0));
    assert_eq!((written.start.as_str(), written.end.as_str(), written.ending), ("hel", "hello", Ending::Left));
    assert_eq!(written.edits.len(), 1);
    assert_eq!((written.edits[0].inserted.as_str(), written.edits[0].by), ("lo", By::Typed));
    assert_eq!(written.place.app.as_deref(), Some("com.example.Chat"));
}

#[test]
fn a_taken_suggestion_is_an_edit_of_its_own() {
    let mut tab = Tab::default();
    tab.read(focus("pull req"), 0.0);
    let question = tab.key(text("u"), 0.1).ask.unwrap();
    tab.answer(question.id, "est", true, 0.2);
    tab.take_all(0.3);
    let step = tab.read(focus("pull request"), 0.35);
    assert_eq!(suggestions(&step), [(How::Taken, "pull requ", "est")]);
    tab.key(text("s"), 0.4);
    tab.read(focus("pull requests"), 0.5);
    let edits = episode(tab.leave()).edits;
    let edits: Vec<_> = edits.iter().map(|edit| (edit.by, edit.inserted.as_str())).collect();
    assert_eq!(edits, [(By::Typed, "u"), (By::Suggestion, "est"), (By::Typed, "s")]);
}

#[test]
fn an_episode_ends_after_two_quiet_seconds_and_keeps_a_long_text_whole() {
    let long = "a whole line\n".repeat(300) + "tail";
    let mut tab = Tab::default();
    tab.read(focus(&long), 0.0);
    tab.key(text("!"), 0.1);
    let typed = format!("{long}!");
    assert_eq!(tab.read(focus(&typed), 1.0).learned, []);
    let written = episode(tab.read(focus(&typed), 3.0));
    assert_eq!((written.start, written.end, written.ending), (long, typed, Ending::Idle));
}

#[test]
fn deleted_text_is_kept() {
    let mut tab = Tab::default();
    tab.read(focus("Anythiings"), 0.0);
    tab.key(Key::Backspace, 0.1);
    tab.key(Key::Backspace, 0.2);
    tab.key(text("k"), 0.3);
    tab.read(focus("Anythiink"), 0.4);
    let edits = episode(tab.leave()).edits;
    let edits: Vec<_> = edits.iter().map(|edit| (edit.deleted.as_str(), edit.inserted.as_str())).collect();
    assert_eq!(edits, [("gs", ""), ("", "k")]);
}

#[test]
fn sending_or_clearing_a_message_ends_the_episode_with_its_text() {
    let message = |before: &str| focus_in("chat", Kind::Message, before, "");
    let mut tab = Tab::default();
    tab.read(message("see yo"), 0.0);
    tab.key(text("u"), 0.1);
    tab.read(message("see you"), 0.2);
    let sent = episode(tab.key(Key::Return, 0.2));
    assert_eq!((sent.end.as_str(), sent.ending), ("see you", Ending::Sent));

    tab.read(message("see yo"), 1.0);
    tab.key(text("u"), 1.1);
    tab.read(message("see you"), 1.2);
    let cleared = episode(tab.read(message(""), 1.3));
    assert_eq!((cleared.end.as_str(), cleared.ending), ("see you", Ending::Cleared));

    // In a document, Return is just a new line.
    let mut tab = Tab::default();
    tab.read(focus_in("page", Kind::Document, "see you", ""), 0.0);
    assert_eq!(tab.key(Key::Return, 0.1).learned, []);
    tab.read(focus_in("page", Kind::Document, "see you\n", ""), 0.2);
    assert_eq!(episode(tab.leave()).end, "see you\n");
}

#[test]
fn a_suggestion_typed_to_its_end_counts_once() {
    let (mut tab, _) = tab_with("can you open a pull req", "uest for this", true);
    tab.key(text("uest for "), 1.0);
    assert_eq!(tab.key(text("this"), 1.1).learned, []);
    assert_eq!(suggestions(&tab.read(focus("can you open a pull request for "), 1.2)), []);
    let step = tab.read(focus("can you open a pull request for this"), 1.3);
    assert_eq!(suggestions(&step), [(How::TypedAlong, "can you open a pull req", "uest for this")]);
    tab.key(text("."), 1.4);
    assert_eq!(suggestions(&tab.read(focus("can you open a pull request for this."), 1.5)), []);

    // Taking a part of it already says enough.
    let (mut tab, _) = tab_with("thank", " you very much", true);
    tab.take_word(1.0);
    tab.key(text(" very much"), 1.1);
    let step = tab.read(focus("thank you very much"), 1.2);
    assert_eq!(suggestions(&step), [(How::Taken, "thank", " you")]);
}

#[test]
fn nothing_is_learned_that_no_read_has_shown() {
    // The app refused the keys, the cursor went elsewhere, or reads failed.
    let along = || {
        let (mut tab, _) = tab_with("hello", " there", true);
        tab.key(text(" there"), 1.0);
        tab
    };
    assert_eq!(along().read(focus("hello"), 3.0).learned, []);
    assert_eq!(along().read(focus_in("other", Kind::Text, "", ""), 1.1).learned, []);
    assert_eq!(along().leave().learned, []);
    let mut tab = along();
    tab.read_failed(1.1);
    assert_eq!(tab.read(focus("hello there"), 1.2).learned, []);

    // An answer that ends after the keys, which no read has shown yet.
    let (mut tab, question) = tab_with("hello", " the", false);
    tab.key(text(" there"), 1.0);
    assert_eq!(tab.answer(question.id, " there", true, 1.1).learned, []);
    assert_eq!(suggestions(&tab.read(focus("hello there"), 1.2)), [(How::TypedAlong, "hello", " there")]);

    // Typed or taken, and gone again before the next read.
    let (mut tab, _) = tab_with("hello", " there", true);
    tab.take_all(1.0);
    for _ in 0..6 {
        tab.key(Key::Backspace, 1.1);
    }
    tab.key(text("x"), 1.2);
    tab.key(Key::Backspace, 1.2);
    tab.key(text("!"), 1.2);
    assert_eq!(tab.read(focus("hello!"), 1.3).learned, []);
    let edits = episode(tab.leave()).edits;
    assert_eq!(edits.iter().map(|edit| edit.inserted.as_str()).collect::<Vec<_>>(), ["!"]);

    // A taken suggestion that never got into the field, also when somebody typed on.
    for (reads_only, before) in [(false, "hello"), (true, "hello"), (true, "hello x"), (false, "hello x")] {
        let (mut tab, _) = tab_with("hello", " there", true);
        tab.reads_only = reads_only;
        tab.take_all(1.0);
        let mut learned = tab.read(focus(before), 3.0).learned;
        learned.extend(tab.leave().learned);
        assert_eq!(learned, [], "{reads_only} {before:?}");
    }
}

#[test]
fn deleting_a_suggestion_right_away_refuses_it() {
    let undo = |delay: f64| {
        let (mut tab, _) = tab_with("pull req", "uest", true);
        tab.take_word(1.0);
        tab.read(focus("pull request"), 1.1);
        for _ in 0..4 {
            assert_eq!(tab.key(Key::Backspace, 1.0 + delay).learned, []);
        }
        let step = tab.read(focus("pull req"), 1.1 + delay);
        suggestions(&step).iter().map(|(how, before, text)| (*how, before.to_string(), text.to_string())).collect()
    };
    let refused: Vec<(How, String, String)> = undo(4.0);
    assert_eq!(refused, [(How::Undone, "pull req".into(), "uest".into())]);
    assert_eq!(undo(6.0), []);

    // With a shortcut, such as Option-Backspace.
    let (mut tab, _) = tab_with("hello", " there", true);
    tab.take_word(1.0);
    tab.read(focus("hello there"), 1.1);
    tab.key(Key::Other, 2.0);
    assert_eq!(suggestions(&tab.read(focus("hello"), 2.1)), [(How::Undone, "hello", " there")]);

    // Moving the cursor back leaves it in the field.
    let (mut tab, _) = tab_with("hello", " there", true);
    tab.take_word(1.0);
    tab.read(focus("hello there"), 1.1);
    tab.key(Key::Other, 2.0);
    assert_eq!(suggestions(&tab.read(focus_in("editor", Kind::Text, "hello", " there"), 2.1)), []);

    // Typing on means that it stays.
    let (mut tab, _) = tab_with("pull req", "uest", true);
    tab.take_word(1.0);
    tab.read(focus("pull request"), 1.05);
    tab.key(text("s"), 1.1);
    for _ in 0..5 {
        tab.key(Key::Backspace, 1.2);
    }
    assert_eq!(suggestions(&tab.read(focus("pull req"), 1.3)), []);
}

#[test]
fn finishes_the_owners_own_word_and_leaves_the_rest_to_the_model() {
    let mut tab = Tab::default();
    let phrase = Passage {
        how: How::Typed,
        before: "can you open a ".into(),
        text: "pull request for this".into(),
        place: focus("").place,
        at: 0.0,
    };
    (0..2).for_each(|_| tab.words.learn(&phrase));
    assert!(tab.read(focus("can you open a "), 1.0).ask.is_some(), "the first word after a space");
    assert!(tab.read(focus("can you open a pull"), 2.0).ask.is_some(), "a whole word");
    assert_eq!(tab.read(focus("can you open a pull req"), 3.0).ask, None);
    assert_eq!(tab.suggestion(), Some("uest"));
    assert!(tab.take_all(3.1).unwrap().ask.is_some(), "what comes after the word");

    let in_the_middle = |after| focus_in("editor", Kind::Text, "can you open a pull req", after);
    assert_eq!(tab.read(in_the_middle(" please"), 9.0).ask, None);
    assert_eq!(tab.suggestion(), Some("uest"));
    assert!(tab.read(in_the_middle("uest please"), 19.0).ask.is_some(), "the word is there already");

    // Now that it came three times, it is a phrase.
    tab.words.learn(&phrase);
    assert_eq!(tab.read(focus("can you open a "), 29.0).ask, None);
    assert_eq!(tab.suggestion(), Some("pull"));
    assert_eq!(tab.take_all(29.1).unwrap().ask, None);
    assert_eq!(tab.suggestion(), Some(" request"));
}

#[test]
fn a_read_that_is_behind_does_not_count_but_a_change_by_the_app_does() {
    let (mut tab, _) = tab_with("thank", " you", true);
    tab.key(text(" y"), 1.0);
    tab.read(focus("thank"), 1.1);
    assert_eq!(tab.leave().learned, [], "no read showed the last letters");

    // Autocorrect.
    let (mut tab, _) = tab_with("a form ", "to fill in", true);
    let step = tab.read(focus("a from "), 1.0);
    assert_eq!(step.ask.unwrap().before, "a from ");
    assert_eq!(tab.suggestion(), None);

    // An app that refuses a key is right in the end.
    let (mut tab, _) = tab_with("thank", " you", true);
    tab.key(text(" "), 1.0);
    tab.read(focus("thank"), 1.5);
    assert_eq!(tab.suggestion(), Some("you"));
    assert_eq!(tab.read(focus("thank"), 2.5).ask.unwrap().before, "thank");
}

#[test]
fn a_question_waits_until_a_read_shows_its_last_letters() {
    let mut tab = Tab::default();
    tab.read(focus("mia"), 0.0);
    let first = tab.key(text("n"), 0.1).ask.unwrap();
    let again = tab.read(focus("mia"), 0.15).ask.unwrap();
    assert!(!tab.wants(first.id));
    assert_eq!(again.before, "mian");
    assert_eq!(tab.read(focus("mian"), 0.2).ask, None);
    assert!(tab.wants(again.id));
}

#[test]
fn moving_the_cursor_right_after_typing_keeps_the_last_letters() {
    let (mut tab, _) = tab_with("hello", " there", true);
    tab.key(text(" there"), 1.0);
    tab.key(Key::Other, 1.1);
    let step = tab.read(focus_in("editor", Kind::Text, "hello ther", "e"), 1.2);
    assert_eq!(suggestions(&step), [(How::TypedAlong, "hello", " there")]);
    assert_eq!(episode(tab.leave()).edits[0].inserted, " there");
}

#[test]
fn an_edit_ends_where_the_app_changed_the_text() {
    let mut tab = Tab::default();
    tab.read(focus("say "), 0.0);
    tab.key(text("a"), 0.1);
    tab.read(focus("say a"), 0.2);
    tab.key(Key::Other, 0.3);
    tab.read(focus("ask b"), 0.4);
    tab.key(text("c"), 0.5);
    tab.read(focus("ask bc"), 0.6);
    let edits = episode(tab.leave()).edits;
    let edits: Vec<_> = edits.iter().map(|edit| (edit.before.as_str(), edit.inserted.as_str())).collect();
    assert_eq!(edits, [("say ", "a"), ("ask b", "c")]);
}

#[test]
fn a_failed_write_keeps_what_was_typed_before_it() {
    let mut tab = Tab::default();
    tab.read(focus("than"), 0.0);
    let question = tab.key(text("k"), 0.1).ask.unwrap();
    tab.answer(question.id, " you", true, 0.2);
    tab.take_word(0.3);
    tab.write_failed();
    assert_eq!(tab.read(focus("thank"), 0.4).learned, []);
    let written = episode(tab.leave());
    assert_eq!((written.end.as_str(), written.edits.len()), ("thank", 1));
}

#[test]
fn an_answer_that_turns_into_the_prompt_goes_away() {
    let (mut tab, question) = tab_with("well", " I am not an", false);
    tab.answer(question.id, "", false, 0.1);
    assert_eq!(tab.suggestion(), None);
    assert!(!tab.wants(question.id));
}

/// Like [`tab_with`], where the system gives no keys.
fn reads_only(before: &str, answer: &str) -> Tab {
    let (mut tab, _) = tab_with(before, answer, true);
    tab.reads_only = true;
    tab
}

fn edits(step: Step) -> Vec<(By, String, String, String)> {
    episode(step).edits.into_iter().map(|edit| (edit.by, edit.before, edit.deleted, edit.inserted)).collect()
}

#[test]
fn without_keys_reads_follow_a_suggestion_that_is_typed_along() {
    let mut tab = reads_only("thank", " you very much");
    for (before, left) in [("thank y", Some("ou very much")), ("thank you ver", Some("y much"))] {
        assert_eq!(tab.read(focus(before), 1.0 + before.len() as f64 * 0.1).ask, None);
        assert_eq!(tab.suggestion(), left);
    }
    let step = tab.read(focus("thank you very much"), 3.0);
    assert_eq!((suggestions(&step), step.ask.clone()), (vec![(How::TypedAlong, "thank", " you very much")], None));
    assert_eq!(tab.read(focus("thank you very much, "), 3.5).ask.unwrap().before, "thank you very much, ");
    let typed = (By::Typed, "thank".into(), String::new(), " you very much, ".into());
    assert_eq!(edits(tab.leave()), [typed]);
}

#[test]
fn without_keys_other_text_and_deleting_ask_again() {
    for before in ["thank n", "than", "thanks for", "Thank"] {
        let mut tab = reads_only("thank", " you");
        assert_eq!(tab.read(focus(before), 1.0).ask.unwrap().before, before);
        assert_eq!(tab.suggestion(), None);
    }
    // So does moving the cursor, but nothing was typed.
    let mut tab = reads_only("thank", " you");
    let moved = focus_in("editor", Kind::Text, "than", "k");
    assert_eq!(tab.read(moved, 1.0).ask.unwrap().before, "than");
    assert_eq!(tab.leave().learned, []);
}

#[test]
fn without_keys_deleting_a_taken_suggestion_refuses_it() {
    let undo = |reads: &[(&str, f64)]| {
        let mut tab = reads_only("pull req", "uest now");
        tab.take_word(1.0);
        let mut undone = 0;
        for (before, now) in reads {
            let step = tab.read(focus(before), *now);
            undone += suggestions(&step).iter().filter(|(how, ..)| *how == How::Undone).count();
        }
        undone
    };
    assert_eq!(undo(&[("pull request", 1.1), ("pull reque", 1.5), ("pull req", 2.0), ("pull re", 2.1)]), 1);
    assert_eq!(undo(&[("pull request", 1.1), ("pull ", 2.0)]), 1, "the whole word at once");
    assert_eq!(undo(&[("pull request", 1.1), ("pull reason", 2.0)]), 1, "and other text already");
    assert_eq!(undo(&[("pull request", 1.1), ("pull req", 7.0)]), 0, "much later");
    assert_eq!(undo(&[("pull request", 1.1), ("pull requests", 1.5), ("pull req", 2.0)]), 0, "typed on");
    assert_eq!(undo(&[("pull request", 1.1), ("Pull request ", 1.5)]), 0, "autocorrect");
    assert_eq!(undo(&[("pull request", 1.1), ("", 1.5)]), 0, "sent");
    assert_eq!(undo(&[("pull req", 1.1), ("pull request", 1.2)]), 0, "the app was slow to show it");
}

#[test]
fn without_keys_a_taken_suggestion_is_not_taken_for_typing() {
    let mut tab = reads_only("thank", " you very much");
    tab.take_word(1.0);
    // Still the old text, and then the suggestion with more letters behind it.
    assert_eq!(tab.read(focus("thank"), 1.05).ask, None);
    assert_eq!(tab.suggestion(), Some(" very much"));
    tab.read(focus("thank you ve"), 1.4);
    assert_eq!(tab.suggestion(), Some("ry much"));
    let taken = (By::Suggestion, "thank".into(), String::new(), " you".into());
    let typed = (By::Typed, "thank you".into(), String::new(), " ve".into());
    assert_eq!(edits(tab.leave()), [taken, typed]);
}

#[test]
fn without_keys_the_difference_between_two_reads_is_one_edit() {
    let selected = |before: &str, selected: &str, after: &str| {
        let mut focus = focus_in("editor", Kind::Text, before, after);
        focus.field.selected = selected.into();
        focus
    };
    let at = |before: &str, after: &str| selected(before, "", after);
    let cases = [
        ("typing in the middle", at("aa", "a"), at("aaa", "a"), ("aa", "", "a")),
        ("Backspace", at("hello", "!"), at("hel", "!"), ("hello", "lo", "")),
        ("deleting forward", at("hey", " you"), at("hey", "you"), ("hey", " ", "")),
        ("typing over a selection", selected("hey ", "there", "!"), at("hey th", "!"), ("hey ", "there", "th")),
        ("deleting a selection", selected("hey ", "there", "!"), at("hey ", "!"), ("hey ", "there", "")),
        ("autocorrect", at("teh", ""), at("the ", ""), ("t", "eh", "he ")),
        ("elsewhere", at("hey", " you"), at("hey you", " all"), ("", "", "")),
        ("at another place", at("hey", " you"), at("hey you to", ""), ("hey you", "", " to")),
        ("an emoji", at("hey👨‍👩‍👧", ""), at("hey", ""), ("hey👨‍👩‍👧", "👨‍👩‍👧", "")),
    ];
    for (name, first, second, (before, deleted, inserted)) in cases {
        let mut tab = Tab::default();
        tab.reads_only = true;
        tab.read(first, 0.0);
        tab.read(second, 0.4);
        let step = tab.leave();
        let edits = if step.learned.is_empty() { vec![] } else { edits(step) };
        let expected = (By::Typed, before.to_string(), deleted.to_string(), inserted.to_string());
        assert_eq!(edits, if name == "elsewhere" { vec![] } else { vec![expected] }, "{name}");
    }
}

#[test]
fn without_keys_only_what_a_person_can_type_counts_as_typed() {
    let mut tab = Tab::default();
    tab.reads_only = true;
    tab.read(focus("a draft from before"), 0.0);
    assert_eq!(tab.leave().learned, []);

    tab.read(focus("see "), 1.0);
    tab.read(focus("see https://example.com/a/long/address"), 1.4);
    tab.read(focus("see https://example.com/a/long/address ok"), 1.8);
    let written = episode(tab.leave());
    assert_eq!(written.end, "see https://example.com/a/long/address ok");
    assert_eq!((written.edits.len(), written.edits[0].inserted.as_str()), (1, " ok"));

    // A message that was sent or cleared, and Backspace down to nothing.
    let message = |before: &str| focus_in("chat", Kind::Message, before, "");
    tab.read(message("see yo"), 2.0);
    tab.read(message("see you"), 2.4);
    let sent = episode(tab.read(message(""), 2.8));
    assert_eq!((sent.end.as_str(), sent.ending, sent.edits.len()), ("see you", Ending::Cleared, 1));
    tab.read(message("o"), 3.2);
    assert_eq!(tab.read(message(""), 3.6).learned, []);
}

#[test]
fn letters_that_are_still_being_put_together_do_not_count() {
    let composing = |before: &str| Focus { composing: true, ..focus(before) };
    for reads_only in [true, false] {
        let (mut tab, _) = tab_with("see you at the caf", "é tomorrow", true);
        tab.reads_only = reads_only;
        if !reads_only {
            tab.key(text("´"), 0.9);
        }
        assert_eq!(tab.read(composing("see you at the caf´"), 1.0), Step::default());
        assert_eq!(tab.suggestion(), None);
        assert_eq!(tab.take_word(1.1), None);
        tab.key(text("e"), 1.2);
        // An arrow, to choose from a list.
        tab.key(Key::Other, 1.2);
        tab.read(focus("see you at the café"), 1.3);
        // The first half of the accent, as a key, already differs from the suggestion.
        assert_eq!(tab.suggestion(), reads_only.then_some(" tomorrow"));
        let typed = (By::Typed, "see you at the caf".into(), String::new(), "é".into());
        assert_eq!(edits(tab.leave()), [typed]);
    }

    // Starting halfway, nobody can tell what was there already.
    let mut tab = Tab::default();
    tab.reads_only = true;
    assert_eq!(tab.read(composing("とうky"), 0.0), Step::default());
    assert!(tab.read(focus("東京です"), 0.5).ask.is_some());
    assert_eq!(tab.leave().learned, []);
}

#[test]
fn without_keys_text_that_came_while_reads_failed_is_not_recorded() {
    let mut tab = Tab::default();
    tab.reads_only = true;
    tab.read(focus("mia"), 0.0);
    tab.read_failed(0.4);
    let question = tab.read(focus("miahunter2"), 0.8).ask.unwrap();
    assert_eq!(tab.leave().learned, []);
    assert!(!tab.wants(question.id));
}

#[test]
fn the_owners_names_and_corrections_count_in_every_suggestion() {
    let mut tab = Tab::default();
    tab.lists.dictionary = vec!["Daedalus".into()];
    tab.lists.corrections = vec![Pair { from: "text aisle".into(), to: "Textile".into() }];
    assert_eq!(tab.read(focus("we go to daed"), 0.0).ask, None);
    assert_eq!(tab.suggestion(), Some("alus"));

    let question = tab.read(focus("we use "), 1.0).ask.unwrap();
    tab.answer(question.id, "text", false, 1.1);
    assert_eq!(tab.suggestion(), None, "it can still turn into something else");
    tab.answer(question.id, "text aisle here", true, 1.2);
    assert_eq!(tab.suggestion(), Some("Textile here"));

    // The owner wrote it wrong before. Then the word model has nothing to say, and the model may try.
    let wrong = Passage { how: How::Typed, before: "a ".into(), text: "teh".into(), place: focus("").place, at: 0.0 };
    (0..2).for_each(|_| tab.words.learn(&wrong));
    tab.lists.corrections = vec![Pair { from: "teh".into(), to: "the".into() }];
    assert!(tab.read(focus("this is te"), 2.0).ask.is_some());
}
