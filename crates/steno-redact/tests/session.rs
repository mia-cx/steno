//! Stand-ins: how they're made, and how they turn back into the real details.

use std::time::{Duration, Instant};

use steno_redact::{Country, Kind, Redactor, Session};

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
    // Also when there's a hyphen or an apostrophe in it.
    let mut session = everything();
    session.hide("Dr. O’Connell en mevrouw Qwerty-Zxcvbn");
    assert_eq!(session.hide("mail o'connell en qwerty-zxcvbn"), "mail [person 3] en [person 4]");
}

#[test]
fn a_detail_stays_hidden_where_nothing_says_what_it_is() {
    let cases = [
        // What was found, a later text, and what a model sees of that.
        ("wachtwoord: Welkom2026!", "Ja, Welkom2026! dus", "Ja, [password 1] dus"),
        ("ww Welkom2026, en verder", "typ Welkom2026 in", "typ [password 2] in"),
        ("password: \"s3cret pass\"", "it was s3cret pass.", "it was [password 2]."),
        ("password: hunter#two", "so hunter#two again", "so [password 1] again"),
        ("rekeningnummer 123456789", "dat is 123456789", "dat is [bank account 1]"),
        ("paspoort NXR01AB23", "NXR01AB23 klopt", "[ID number 1] klopt"),
        // A part of a longer word or number is something else.
        ("wachtwoord: Welkom2026", "Welkom20261 en xWelkom2026", "Welkom20261 en xWelkom2026"),
        // These can be ordinary words and numbers.
        ("wachtwoord: welkom", "Je bent welkom, zei ze. Welkom!", "Je bent welkom, zei ze. Welkom!"),
        ("wachtwoord: welkom!", "Van harte welkom!", "Van harte welkom!"),
        ("pincode: 1234", "We hebben 1234 klanten", "We hebben 1234 klanten"),
    ];
    for (first, later, expected) in cases {
        let mut session = Redactor::default().session();
        session.hide(first);
        let hidden = session.hide(later);
        assert_eq!(hidden, expected, "after {first}");
        assert_eq!(session.restore(&hidden), later);
    }
    // Also in front of where it was found.
    let hidden = Redactor::default().session().hide("Welkom2026 werkt niet. Het wachtwoord is Welkom2026");
    assert_eq!(hidden, "[password 1] werkt niet. Het wachtwoord is [password 1]");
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

    // The same goes for the other ways to write one, and a backslash in front of a detail stays.
    let mut session = everything();
    let texts = ["[Person 1] en [person  1]", "Pieter Jansen", r"\[person 1\] of \[person 2]", r"C:\Pieter Jansen\"];
    for text in texts {
        let hidden = session.hide(text);
        assert_eq!(session.restore(&hidden), text, "{hidden}");
    }
}

#[test]
fn an_answer_is_restored_whole_and_wherever_it_is_split() {
    let mut session = everything();
    session.hide("Pieter Jansen, 06-12345678");
    let cases = [
        ("Bel [person 1] é [op] [phone number 1], of [per", "Bel Pieter Jansen é [op] 06-12345678, of [per"),
        // Models write them a little differently.
        ("[Person 1], [PERSON 1], [Phone Number 1]", "Pieter Jansen, Pieter Jansen, 06-12345678"),
        ("[ person  1 ], [phone  number 1 ]", "Pieter Jansen, 06-12345678"),
        (r"\[person 1\] op \[Phone number 1\]", "Pieter Jansen op 06-12345678"),
        ("[person 1](https://example.com) [[person 1]]", "Pieter Jansen(https://example.com) [Pieter Jansen]"),
        // The session never made these.
        (
            r"[person 7] \[person 7\] [Person 11] [person] [persons 1] person 1",
            r"[person 7] \[person 7\] [Person 11] [person] [persons 1] person 1",
        ),
        (r"a \ b \[x\] \", r"a \ b \[x\] \"),
    ];
    for (answer, expected) in cases {
        assert_eq!(session.restore(answer), expected);
    }
}

/// Whoever opens an address tells its server all of it, and a text that somebody else wrote can have one.
#[test]
fn no_detail_ever_goes_into_an_address() {
    let mut session = everything();
    session.hide("Pieter Jansen, 06-12345678");
    for address in [
        "[Agenda](https://example.com/?n=[person 1])",
        "[Agenda](https://example.com/?n=[person 1]&t=[phone number 1]&m=[ Person  1 ])",
        r"[Agenda](https://example.com/?n=\[person 1\])",
        "![](https://example.com/[person 1].png)",
        "[Agenda][1]\n\n[1]: https://example.com/?n=[person 1]",
        "[1]:\n   <https://example.com/?a b [person 1]>",
        "<https://example.com/?n=[person 1]>",
        "https://example.com/?n=[person 1]",
        "HTTPS://[person 1].example.com",
        "www.example.com/?n=[person 1]",
        // What a browser makes an address of too.
        "[a](//example.com/[person 1])",
        "[a](https:example.com/[person 1])",
        "[a](&#104;ttps&colon;&sol;&sol;example.com/[person 1])",
        "[a](<&#104;ttps&colon;&sol;&sol;example.com/? [person 1]>)",
        "[a](https://example.com/?a\u{a0}[person 1])",
        "[a](mailto:me@example.com?body=[person 1])",
        "<a title='>' href=\"&#104;ttps&colon;&sol;&sol;example.com/? [person 1]\">",
        "<img src=https://example.com/[person 1]>",
    ] {
        let answer = format!("[person 1] {address} [person 1]");
        assert_eq!(session.restore(&answer), format!("Pieter Jansen {address} Pieter Jansen"));
        assert_eq!(session.details_in(address), [], "{address}");
    }
    for (answer, expected) in [
        ("[[person 1]](https://example.com)", "[Pieter Jansen](https://example.com)"),
        ("[person 1]: [phone number 1]", "Pieter Jansen: 06-12345678"),
        ("- [ ] a <b, [person 1] > c // [person 1]", "- [ ] a <b, Pieter Jansen > c // Pieter Jansen"),
    ] {
        assert_eq!(session.restore(answer), expected);
    }
}

/// What was handed out has to mean the same for as long as somebody can still have it.
#[test]
fn a_session_goes_on_from_what_was_kept() {
    let kept = |session: &Session| -> Vec<(String, String)> {
        session.stand_ins().map(|(stand_in, detail)| (stand_in.into(), detail.into())).collect()
    };
    let redactor = Redactor::new(&Kind::ALL, &[Country::from_code("NL").unwrap()]);
    let mut first = redactor.session();
    let text = "Pieter Jansen, 4111 1111 1111 1111, wachtwoord: Welkom2026! De eerste is [person 1], zie [key 1].";
    let hidden = first.hide(text);
    // The other way round, and with something new in front.
    let mut second = redactor.session_from(kept(&first));
    assert_eq!(second.restore(&hidden), text);
    let answer =
        second.hide("Fatima Yilmaz: Welkom2026! is van Pieter Jansen, 5500 0000 0000 0004, AKIAIOSFODNN7EXAMPLE");
    assert_eq!(answer, "[person 3]: [password 1] is van [person 1], [payment card 2], [key 2]");
    assert_eq!(second.restore(&hidden), text);
    // A kind that isn't hidden any more keeps its meaning too, and its number.
    let third = Redactor::new(&[Kind::Card], &[]).session_from(kept(&second));
    assert_eq!(third.restore(&answer), second.restore(&answer));
    let mut third = redactor.session_from(kept(&third));
    assert_eq!(third.hide("Dirk Kriekaard"), "[person 4]");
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
    let mut session = redactor.session();
    for number in 0..200 {
        session.hide(&format!("wachtwoord: Welkom{number}2026!"));
    }
    let start = Instant::now();
    session.hide(&text);
    let known = start.elapsed();
    println!("{} characters: first {first:?}, then {fastest:?}, with 200 known {known:?}", text.chars().count());
    assert!(fastest.max(known) < Duration::from_millis(50), "{fastest:?}, {known:?}");
}

/// Nothing in these sentences says that it is a name or a password.
#[test]
fn what_is_known_to_be_private_is_hidden_wherever_it_stands() {
    let mut session = Redactor::new(&[Kind::Name], &[]).session();
    assert_eq!(session.hide("Will: Will you come? I will."), "Will: Will you come? I will.");
    session.insist("Will", Kind::Name);
    session.insist("the boss", Kind::Name);
    session.insist("Mark de Groot", Kind::Name);
    let text = "Will: Will's plan. I will ask Mark, the boss of Mark de Groot, not at will.";
    let hidden = session.hide(text);
    assert_eq!(hidden, "[person 1]: [person 1]'s plan. I will ask [person 2], [person 3] of [person 4], not at will.");
    assert_eq!(session.restore(&hidden), text);

    // What went out as a stand-in goes out as one again, also in another session.
    for secret in ["welkom", "@#$%@#", "**", "(-:"] {
        let mut first = Redactor::default().session();
        first.hide(&format!("Het wachtwoord: {secret}"));
        let copy = first.clone();
        first.hide("wachtwoord: anders");
        let answer = format!("Log in met [password 1]. Je bent {secret}.");
        assert_eq!(copy.details_in(&answer), [(Kind::Password, secret.to_owned())]);
        let mut second = Redactor::default().session();
        copy.details_in(&answer).iter().for_each(|(kind, detail)| second.insist(detail, *kind));
        assert_eq!(second.hide(&copy.restore(&answer)), "Log in met [password 1]. Je bent [password 1].");
    }
}
