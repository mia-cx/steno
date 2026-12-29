//! Following a field: when to ask, what to show, and what to learn.

use steno_tab::{By, Ending, Episode, Field, Focus, How, Key, Kind, Learned, Passage, Place, Question, Step, Tab};

fn focus_in(id: &str, kind: Kind, before: &str, after: &str) -> Focus {
    let field = Field { before: before.into(), selected: String::new(), after: after.into() };
    Focus { id: id.into(), place: Place { app: Some("com.example.Chat".into()), kind, ..Place::default() }, field }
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
    // The same field after all.
    assert!(tab.read(focus("mia"), 0.6).ask.is_some());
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
fn after_a_click_nothing_counts_until_the_field_is_read_again() {
    let (mut tab, _) = tab_with("dear team", " and all", true);
    tab.key(text(","), 1.0);
    tab.key(Key::Other, 1.1);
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
    let step = Step { ask: None, learned: vec![tab.take_all(0.3).unwrap().learned] };
    assert_eq!(suggestions(&step), [(How::Taken, "pull requ", "est")]);
    tab.key(text("s"), 0.4);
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
    tab.key(text("g"), 0.3);
    let edits = episode(tab.leave()).edits;
    let edits: Vec<_> = edits.iter().map(|edit| (edit.deleted.as_str(), edit.inserted.as_str())).collect();
    assert_eq!(edits, [("gs", ""), ("", "g")]);
}

#[test]
fn sending_or_clearing_a_message_ends_the_episode_with_its_text() {
    let message = |before: &str| focus_in("chat", Kind::Message, before, "");
    let mut tab = Tab::default();
    tab.read(message("see yo"), 0.0);
    tab.key(text("u"), 0.1);
    let sent = episode(tab.key(Key::Return, 0.2));
    assert_eq!((sent.end.as_str(), sent.ending), ("see you", Ending::Sent));

    tab.read(message("see yo"), 1.0);
    tab.key(text("u"), 1.1);
    let cleared = episode(tab.read(message(""), 1.2));
    assert_eq!((cleared.end.as_str(), cleared.ending), ("see you", Ending::Cleared));

    // In a document, Return is just a new line.
    let mut tab = Tab::default();
    tab.read(focus_in("page", Kind::Document, "see you", ""), 0.0);
    assert_eq!(tab.key(Key::Return, 0.1).learned, []);
    assert_eq!(episode(tab.leave()).end, "see you\n");
}

#[test]
fn a_suggestion_typed_to_its_end_counts_once() {
    let (mut tab, _) = tab_with("can you open a pull req", "uest for this", true);
    assert_eq!(suggestions(&tab.key(text("uest for "), 1.0)), []);
    let step = tab.key(text("this"), 1.1);
    assert_eq!(suggestions(&step), [(How::TypedAlong, "can you open a pull req", "uest for this")]);
    assert_eq!(suggestions(&tab.key(text("."), 1.2)), []);

    // Taking a part of it already says enough.
    let (mut tab, _) = tab_with("thank", " you very much", true);
    tab.take_word(1.0);
    assert_eq!(suggestions(&tab.key(text(" very much"), 1.1)), []);
}

#[test]
fn deleting_a_suggestion_right_away_refuses_it() {
    let undo = |delay: f64| {
        let (mut tab, _) = tab_with("pull req", "uest", true);
        tab.take_word(1.0);
        for _ in 0..3 {
            assert_eq!(suggestions(&tab.key(Key::Backspace, 1.0 + delay)), []);
        }
        let step = tab.key(Key::Backspace, 1.0 + delay);
        suggestions(&step).iter().map(|(how, before, text)| (*how, before.to_string(), text.to_string())).collect()
    };
    let refused: Vec<(How, String, String)> = undo(4.0);
    assert_eq!(refused, [(How::Undone, "pull req".into(), "uest".into())]);
    assert_eq!(undo(6.0), []);

    // With a shortcut, such as Option-Backspace.
    let (mut tab, _) = tab_with("hello", " there", true);
    tab.take_word(1.0);
    tab.key(Key::Other, 2.0);
    assert_eq!(suggestions(&tab.read(focus("hello"), 2.1)), [(How::Undone, "hello", " there")]);

    // Typing on means that it stays.
    let (mut tab, _) = tab_with("pull req", "uest", true);
    tab.take_word(1.0);
    tab.key(text("s"), 1.1);
    for _ in 0..5 {
        assert_eq!(suggestions(&tab.key(Key::Backspace, 1.2)), []);
    }
}

#[test]
fn suggests_the_owners_own_phrase_without_asking_the_model() {
    let mut tab = Tab::default();
    let phrase = Passage {
        how: How::Typed,
        before: "can you open a ".into(),
        text: "pull request for this".into(),
        place: focus("").place,
        at: 0.0,
    };
    for _ in 0..3 {
        tab.words.learn(&phrase);
    }
    assert_eq!(tab.read(focus("can you open a pull req"), 1.0).ask, None);
    assert_eq!(tab.suggestion(), Some("uest for this"));
}
