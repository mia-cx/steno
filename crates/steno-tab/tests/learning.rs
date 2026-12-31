//! What Tab learns from the owner's writing.

use std::collections::BTreeMap;

use steno_tab::{By, Time};
use steno_tab::{Edit, Ending, Episode, How, Learned, Passage, Place, WordModel, describe_voice, recent, similar};

const HOUR: Time = 3_600.0;

fn place(app: &str) -> Place {
    Place { app: Some(app.into()), ..Place::default() }
}

fn passage(how: How, before: &str, text: &str, app: &str, at: Time) -> Passage {
    Passage { how, before: before.into(), text: text.into(), place: place(app), at }
}

fn model(passages: &[(How, &str, &str, &str)]) -> WordModel {
    let mut model = WordModel::default();
    for (how, before, text, app) in passages {
        model.learn(&passage(*how, before, text, app, 0.0));
    }
    model
}

#[test]
fn finishes_words_the_owner_repeats_and_guesses_no_other() {
    use How::*;
    let phrase = (Typed, "can you open a ", "pull request for this", "chat");
    let name = (Typed, "open ", "StenoTab", "chat");
    let accent = (Typed, "nog ", "één keer", "chat");
    let chinese = (Typed, "", "我们明天去公园。我用StenoTab", "chat");
    type Case<'a> = (&'a str, Vec<(How, &'a str, &'a str, &'a str)>, &'a str, Option<&'a str>);
    let cases: [Case; 13] = [
        ("half a word", vec![phrase; 3], "can you open a pull req", Some("uest")),
        ("in another sentence", vec![phrase; 3], "that is my own req", Some("uest")),
        ("a whole word", vec![phrase; 3], "can you open a pull", None),
        ("after a space", vec![phrase; 3], "can you open a ", None),
        ("capitals", vec![name; 3], "open steno", Some("Tab")),
        ("accents", vec![accent; 2], "nog ee", Some("n")),
        ("only once", vec![(Typed, "hi ", "oneoffname", "chat")], "hi one", None),
        ("taken once", vec![(Taken, "hi ", "oneoffname", "chat")], "hi one", Some("offname")),
        (
            "taken and undone",
            vec![(Taken, "do ", "anything", "chat"), (Undone, "do ", "anything", "chat")],
            "do anyt",
            None,
        ),
        // The model learns "request", not the letters that were added.
        ("the end of a word", vec![(Taken, "pull req", "uest", "chat"); 2], "a pull re", Some("quest")),
        // Nobody can see where a word starts there, so a whole sentence would count as one.
        ("a language without spaces", vec![chinese; 3], "我们明天", None),
        ("a name in a language without spaces", vec![chinese; 3], "我用Sten", Some("oTab")),
        ("nothing to go on", vec![phrase; 3], "something new", None),
    ];
    for (name, passages, before, expected) in cases {
        assert_eq!(model(&passages).complete(before, &place("chat"), 1.0).as_deref(), expected, "{name}");
    }
}

#[test]
fn the_app_decides_between_two_equal_words() {
    let model = model(&[(How::Typed, "pull ", "request", "work"), (How::Typed, "pull ", "requests", "chat")].repeat(3));
    let complete = |app| model.complete("pull req", &place(app), 1.0);
    assert_eq!(complete("work").as_deref(), Some("uest"));
    assert_eq!(complete("chat").as_deref(), Some("uests"));
    assert_eq!(complete("mail"), None);
}

#[test]
fn lists_the_owners_words_with_their_usual_spelling() {
    let mut model = WordModel::default();
    model.learn(&passage(How::Taken, "use ", "StenoTab.", "chat", 100.0));
    model.learn(&passage(How::Typed, "open ", "stenotab", "chat", 200.0));
    model.learn(&passage(How::Typed, "open ", "mail once", "chat", 200.0));
    model.learn(&passage(How::Typed, "open ", "mail", "chat", 200.0));
    let words = model.vocabulary();
    assert_eq!(words.len(), 2);
    assert_eq!((words[0].text.as_str(), words[0].evidence, words[0].last_seen), ("StenoTab", 3.5, 200.0));

    (0..9).for_each(|_| model.learn(&passage(How::Typed, "", "the", "chat", 200.0)));
    assert_eq!(model.vocabulary()[0].text, "StenoTab", "a long word saves more than one that is everywhere");
}

#[test]
fn a_removed_word_stays_away_until_somebody_writes_it_again() {
    let removed = BTreeMap::from([("Dahlia".to_owned(), 10.0)]);
    let mut model = WordModel::without(&removed);
    let old = passage(How::Typed, "I grow ", "dahlias and a dahlia", "chat", 5.0);
    (0..3).for_each(|_| model.learn(&old));
    let complete = |model: &WordModel, half| model.complete(half, &place("chat"), 20.0);
    assert_eq!(complete(&model, "one dahl").as_deref(), Some("ias"), "that is another word");
    assert!(!model.vocabulary().iter().any(|word| word.text == "dahlia"));
    assert!(model.is_removed(&old) && model.is_removed(&passage(How::Typed, "a DAHLIA", " is red", "chat", 5.0)));

    let new = passage(How::Typed, "this ", "dahlia", "chat", 15.0);
    assert!(!model.is_removed(&new));
    (0..2).for_each(|_| model.learn(&new));
    assert!(model.vocabulary().iter().any(|word| word.text == "dahlia"));
    assert_eq!(complete(&model, "this dahl").as_deref(), Some("ia"));
}

#[test]
fn an_episode_teaches_what_was_typed_and_not_what_was_suggested() {
    let edit = |by, before: &str, inserted: &str| Edit {
        by,
        before: before.into(),
        deleted: String::new(),
        inserted: inserted.into(),
        at: 5.0,
    };
    let episode = Episode {
        start: String::new(),
        end: "see you soon".into(),
        edits: vec![edit(By::Typed, "", "see "), edit(By::Suggestion, "see ", "you soon"), edit(By::Typed, "see", "")],
        place: place("chat"),
        ending: Ending::Sent,
    };
    assert_eq!(Learned::Wrote(episode).passages(), [passage(How::Typed, "", "see ", "chat", 5.0)]);
}

#[test]
fn recent_examples_count_repeats_once_and_prefer_the_same_app() {
    let now = 1_000.0 * HOUR;
    let passages = [
        passage(How::Taken, "open a pull req", "uest", "chat", now - 2.0 * HOUR),
        passage(How::Taken, "Open a pull req", "uest", "chat", now - HOUR),
        passage(How::Typed, "formal greeting", " dear colleague", "work", now),
        passage(How::Undone, "open a pull req", "uest", "chat", now),
    ];
    assert_eq!(recent(&passages, &place("chat"), now), [&passages[1], &passages[2]]);
    assert_eq!(recent(&passages, &place("work"), now), [&passages[2], &passages[1]]);
}

#[test]
fn similar_examples_are_about_the_same_thing() {
    let passages = [
        (passage(How::Taken, "dinner recipe", " with garlic", "chat", 0.0), vec![0.0, 1.0, 0.0]),
        (passage(How::Taken, "the permission", " stopped working", "chat", 0.0), vec![1.0, 0.0, 0.0]),
        (passage(How::Taken, "from another model", "", "chat", 0.0), vec![1.0, 0.0]),
        (passage(How::Undone, "the permission", " was refused", "chat", 0.0), vec![1.0, 0.0, 0.0]),
    ];
    let vectors = passages.iter().map(|(passage, vector)| (passage, vector.as_slice()));
    assert_eq!(similar(vectors, &[0.95, 0.05, 0.0], &place("chat"), 0.0), [&passages[1].0]);
}

#[test]
fn describes_how_the_owner_writes() {
    let texts = [
        "yeah that's fixed now",
        "can you open the pullRequest?",
        "i don't think that's right?",
        "what's the llama.cpp status?",
        "yep that's good",
        "could you check OAuthToken?",
        "i'll do that later",
        "does SwiftUI still do this?",
        "nah that's fine 🎉",
        "can we ship it?",
    ];
    assert_eq!(describe_voice(texts[..9].iter().copied()), None, "too few texts");
    assert_eq!(
        describe_voice(texts).unwrap(),
        "I usually write short, direct messages. I often start casual writing in lowercase. \
         I use contractions frequently. I often ask direct questions. I sometimes use emoji. \
         I use technical terms and identifier-style casing when they are relevant."
    );
    let formal = describe_voice(["Thank you for the report, I will read it tomorrow."; 10]).unwrap();
    assert_eq!(formal, "I usually write concise, medium-length text.");
}

#[test]
fn of_writing_from_before_only_the_line_before_it_stays() {
    let before = format!("from somebody else\n{}", "é".repeat(300));
    let part = |text: &str, at| (before.clone(), text.to_string(), at);
    for is_typed in [true, false] {
        let learned = Learned::from_before(is_typed, vec![part("mine", 7.0)], place("mail")).unwrap();
        let how = if is_typed { How::Typed } else { How::Taken };
        assert_eq!(learned.passages(), [passage(how, &"é".repeat(200), "mine", "mail", 7.0)]);
        assert_eq!(Learned::from_before(is_typed, vec![], place("mail")), None);
    }
    let both = Learned::from_before(true, vec![part("one", 1.0), part("two", 2.0)], place("mail")).unwrap();
    assert_eq!(both.passages().len(), 2);
}
