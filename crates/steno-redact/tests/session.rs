//! Stand-ins: how they're made, and how they turn back into the real details.

use std::time::{Duration, Instant};

use steno_redact::{AnswerStream, Country, Kind, Redactor, Session};

fn everything() -> Session {
    Redactor::new(&Kind::ALL, &[Country::from_code("NL").unwrap()]).session()
}

#[test]
fn secrets_and_numbers_are_hidden_by_default_and_contact_details_are_not() {
    let text = "Pieter Jansen, 3 mei 1980, Dorpsstraat 12, 06-12345678, p@example.com. ";
    let secrets =
        "Wachtwoord: Welkom01! NL91 ABNA 0417 1643 00, 4111 1111 1111 1111, BSN 123456782, AKIAIOSFODNN7EXAMPLE";
    assert_eq!(
        Redactor::default().session().hide(&format!("{text}{secrets}")),
        format!("{text}Wachtwoord: [password 1] [bank account 1], [payment card 1], BSN [ID number 1], [key 1]")
    );
}

#[test]
fn a_detail_keeps_its_stand_in_for_the_whole_session() {
    let mut session = everything();
    assert_eq!(session.hide("Dirk Kriekaard en Fatima Yilmaz"), "[person 1] en [person 2]");
    assert_eq!(session.hide("Fatima Yilmaz belt Dirk Kriekaard"), "[person 2] belt [person 1]");
    // A name that was found before doesn't need its capital anymore.
    assert_eq!(session.hide("laptop van kriekaard"), "laptop van [person 3]");
    assert_eq!(session.restore("[person 2] en [person 3]"), "Fatima Yilmaz en kriekaard");
    assert_eq!(everything().hide("Fatima Yilmaz"), "[person 1]");
}

#[test]
fn text_that_looks_like_a_stand_in_is_not_mixed_up_with_one() {
    // The text has it first, so the name gets another number.
    let mut session = everything();
    let first = session.hide("[person 1] is Pieter Jansen");
    assert_eq!(first, "[person 1] is [person 2]");
    assert_eq!(session.restore(&first), "[person 1] is Pieter Jansen");

    // The name has it first, so the text gets another number.
    let mut session = everything();
    for text in ["Pieter Jansen is [person 1]", "Wie is [person 1]?", "[person 1] [person 2] [person [person 1]]"] {
        let hidden = session.hide(text);
        assert_eq!(session.restore(&hidden), text, "{hidden}");
    }
    assert_eq!(session.restore("[person 1]"), "Pieter Jansen");
}

#[test]
fn a_streamed_answer_is_restored_wherever_it_is_split() {
    let mut session = everything();
    session.hide("Pieter Jansen, 06-12345678");
    let answer = "Bel [person 1] é [op] [phone number 1], niet [person 7] of [per";
    let expected = "Bel Pieter Jansen é [op] 06-12345678, niet [person 7] of [per";
    assert_eq!(session.restore(answer), expected);
    let characters: Vec<_> = answer.chars().collect();
    for size in 1..characters.len() {
        let mut stream = AnswerStream::default();
        let pieces = characters.chunks(size).map(|piece| stream.push(&session, &piece.iter().collect::<String>()));
        let shown: String = pieces.collect();
        assert_eq!(shown + &stream.finish(), expected, "pieces of {size}");
    }
    // Other text isn't held back.
    assert_eq!(AnswerStream::default().push(&session, "a [link"), "a [link");
}

#[test]
fn text_without_details_comes_back_byte_for_byte() {
    let text = "Dus\u{a0}wat we  doen:\r\n\t– eerst de build, dan de rest…\u{200b} 👩‍💻 [x] {y} 3 keer\n\n";
    assert_eq!(everything().hide(text), text);
    assert_eq!(everything().hide(""), "");
}

/// About an hour of talking, with now and then a detail in it.
fn transcript() -> String {
    let turns = [
        "Ja precies, en toen dacht ik, laten we eerst even kijken of de nieuwe versie het beter doet dan de vorige. ",
        "I think we should move the deadline by a week, because the design isn't finished and nobody has tested it yet. ",
        "Dat heeft Pieter Jansen gisteren ook gezegd, op 3 mei, toen hij belde met 06-12345678 over de Dorpsstraat 12. ",
        "Okay, dus we hebben 25 klanten, 3 servers en ongeveer 1500 euro per maand, en dat wordt volgend jaar meer. ",
    ];
    turns.iter().cycle().take(60_000 / 105).copied().collect()
}

#[test]
#[cfg_attr(debug_assertions, ignore = "only means something in a release build")]
fn an_hour_of_transcript_takes_less_than_50_ms() {
    let text = transcript();
    let redactor = Redactor::new(&Kind::ALL, &[Country::from_code("NL").unwrap()]);
    let time = || {
        let mut session = redactor.session();
        let start = Instant::now();
        session.hide(&text);
        start.elapsed()
    };
    // The first time also makes what the patterns and names need.
    let first = time();
    let fastest = (0..5).map(|_| time()).min().unwrap();
    println!("{} characters: first {first:?}, then {fastest:?}", text.chars().count());
    assert!(fastest < Duration::from_millis(50), "{fastest:?}");
}
