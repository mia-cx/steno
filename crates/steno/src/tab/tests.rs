//! Plays an owner who writes in made-up fields. The switches are those of the window: each test goes from the click to
//! what the model gets to see, or to what is on the disk.
use super::{made_up::*, *};
use crate::state::{Action, AppSwitch, Context as Read, Mode, Server, Switch};
use core::prelude::v1::test;
use steno_mac::{Refusal, Take};

fn away() -> Paper {
    Paper { id: "elsewhere".into(), ..Paper::default() }
}

#[test]
fn tab_takes_one_word_and_option_tab_the_rest() {
    let mut desk = Desk::new();
    desk.types("This is a");
    assert_eq!(desk.fake().shown.as_deref(), Some(" good answer to all of this"));
    desk.press(Take::Word);
    assert_eq!(
        (desk.text().as_str(), desk.fake().shown.as_deref()),
        ("This is a good", Some(" answer to all of this"))
    );
    desk.press(Take::All);
    assert_eq!(desk.text(), "This is a good answer to all of this");
    assert_eq!(desk.fake().given_back, 0);
    // Without a suggestion the key belongs to the app.
    desk.goes_to(away());
    desk.press(Take::Word);
    assert_eq!(desk.fake().given_back, 1);
    assert_eq!((mac::WORD, mac::ALL), ("Tab", "alt+Tab"));
}

#[test]
fn only_what_was_surely_written_is_learned() {
    for (result, is_kept, is_given_back) in [
        (Insertion::Confirmed, true, false),
        (Insertion::Uncertain, false, false),
        (Insertion::Refused(Refusal::FieldChanged), false, true),
    ] {
        for is_slow in [false, true] {
            let mut desk = Desk::new();
            desk.fake().result = result.clone();
            desk.fake().is_slow = is_slow;
            desk.types("This is a");
            desk.press(Take::Word);
            desk.types(" and");
            desk.goes_to(away());
            assert_eq!(!desk.learned().is_empty(), is_kept, "{result:?}, {is_slow}");
            assert_eq!(desk.fake().given_back, usize::from(is_given_back));
        }
    }
}

/// A look can show the text before the write says how it went.
#[test]
fn nothing_is_stored_before_the_write_is_confirmed() {
    let mut desk = Desk::new();
    desk.types("This is a");
    desk.fake().is_slow = true;
    desk.tabs.press(KeyPress { take: Take::Word, real: None }, desk.now);
    let mut answers = std::mem::take(&mut desk.fake().answers);
    let written = answers.pop_back().expect("the write");
    assert!(matches!(written, Input::Written { .. }));
    for seen in answers {
        desk.tabs.hear(seen, desk.now);
    }
    assert_eq!(desk.learned(), []);
    desk.send(written);
    assert_eq!(desk.learned().len(), 1);
}

#[test]
fn a_question_that_nobody_waits_for_is_stopped() {
    let mut desk = Desk::new();
    desk.wait(200);
    desk.fake().model = Model::Hangs;
    desk.fake().asked.clear();
    // Too quick for a question in between.
    for letter in ["T", "h", "a", "n"] {
        desk.screen().paper.as_mut().unwrap().before += letter;
        desk.notice();
        desk.wait(20);
    }
    assert_eq!(desk.fake().asked.len(), 0);
    desk.wait(30);
    assert_eq!(desk.fake().asked.len(), 1);
    let first = desk.fake().asked[0].0;
    desk.types("ks");
    assert!(desk.fake().stopped.contains(&first), "the model stops as soon as another letter comes");
    // Turning Tab off stops what runs as well.
    let last = desk.fake().asked.last().unwrap().0;
    desk.set(Action::Set(Switch::Mode(Mode::Tab), false));
    assert!(desk.fake().stopped.contains(&last) && desk.fake().unloads > 0);
}

#[test]
fn the_model_reads_the_prompt_as_soon_as_a_field_has_the_cursor() {
    let mut desk = Desk::new();
    desk.fake().model = Model::Hangs;
    desk.opens(app("com.apple.mail", "Mail"), "mail");
    desk.wait(100);
    assert!(desk.fake().asked.is_empty(), "the cursor may only pass by");
    desk.wait(100);
    let (ask, ready, most) = desk.fake().asked[0].clone();
    assert_eq!((ask, most), (READY, 1));
    assert!(ready.contains("in Mail"));
    desk.types("Than");
    assert!(desk.fake().stopped.contains(&READY), "the question doesn't wait behind it");
    // The model only has to read what is new.
    assert!(desk.prompt().starts_with(&ready), "{ready}\n---\n{}", desk.prompt());
}

/// The first thing that Tab may never do. The counts are of questions to the app, so nothing was read and thrown away.
#[test]
fn nothing_is_read_where_tab_may_not_look() {
    // Tab is off, from the start and later.
    let mut state = Desk::new().state;
    state.apply(Action::Set(Switch::Mode(Mode::Tab), false));
    let mut desk = Desk::with(state);
    desk.set(Action::Set(Switch::Read(Read::Clipboard), true));
    let looks = |desk: &Desk| {
        let screen = desk.screen();
        (screen.searches, screen.reads)
    };
    desk.types("My secret plan");
    desk.wait(5_000);
    assert_eq!(looks(&desk), (0, 0));
    assert!(!desk.fake().is_followed && desk.fake().asked.is_empty());
    assert_eq!(desk.fake().clipboard_looks, 0);
    desk.set(Action::Set(Switch::Mode(Mode::Tab), true));
    desk.types(" is");
    assert!(looks(&desk).1 > 0, "it does read when it is on");
    desk.set(Action::Set(Switch::Mode(Mode::Tab), false));
    let before = looks(&desk);
    desk.types(" this");
    desk.wait(5_000);
    // A look that was asked for before the click finds the door closed too.
    assert!(desk.tabs.parts.eyes.look().is_none());
    assert_eq!(looks(&desk), before);

    // In an app that the owner turned off, not even the field is looked for.
    let mut desk = Desk::new();
    desk.set(Action::SetApp("com.apple.mail".into(), AppSwitch::Suggest, false));
    let before = looks(&desk);
    desk.opens(app("com.apple.mail", "Mail"), "mail");
    desk.types("Dear");
    desk.wait(5_000);
    assert_eq!(looks(&desk), before);
    assert_eq!(desk.fake().shown, None);

    // A password field is found, and its text is never read.
    let mut desk = Desk::new();
    let before = desk.reads();
    desk.goes_to(Paper { id: "password".into(), is_password: true, ..Paper::default() });
    desk.types("hunter2");
    desk.wait(5_000);
    assert_eq!(desk.reads(), before);
    assert!(desk.fake().asked.iter().all(|(_, prompt, _)| !prompt.contains("hunter")));

    // Where macOS asks for a password, no rule helps.
    let mut desk = Desk::new();
    let before = looks(&desk);
    desk.state.apps.push(app("com.apple.SecurityAgent", "SecurityAgent"));
    desk.set(Action::SetApp("com.apple.SecurityAgent".into(), AppSwitch::Suggest, true));
    assert!(Settings::of(&desk.state, &desk.models).rules.apps["com.apple.SecurityAgent"]);
    desk.opens(app("com.apple.SecurityAgent", "SecurityAgent"), "agent");
    desk.types("hunter2");
    assert_eq!(desk.screen().searches, before.0 + 1, "only the look at Notes after the switch");
}

/// The last letters before the model is asked could have gone to a password field that just got the cursor.
#[test]
fn a_question_dies_when_a_password_field_gets_the_cursor() {
    let mut desk = Desk::new();
    desk.wait(300);
    desk.fake().asked.clear();
    desk.screen().paper.as_mut().unwrap().before = "This is".into();
    desk.notice();
    // Nobody gives notice of this one.
    desk.screen().paper = Some(Paper { id: "password".into(), is_password: true, ..Paper::default() });
    desk.wait(500);
    assert_eq!(desk.fake().asked.len(), 0);
}

#[test]
fn an_app_that_is_turned_off_leaves_nothing_behind() {
    let mut desk = Desk::new();
    desk.set(Action::Set(Switch::LearnTyping, true));
    desk.types("This is mine");
    desk.set(Action::SetApp("com.apple.Notes".into(), AppSwitch::Suggest, false));
    desk.wait(5_000);
    assert_eq!((desk.learned(), desk.fake().shown.clone()), (vec![], None));
}

#[test]
fn other_apps_follow_the_switch_for_all_of_them() {
    for is_on in [true, false] {
        let mut desk = Desk::new();
        desk.set(Action::Set(Switch::OtherApps(AppSwitch::Suggest), is_on));
        desk.set(Action::SetApp("com.apple.mail".into(), AppSwitch::Suggest, !is_on));
        for (app, may) in [(app("com.example.new", "New"), is_on), (app("com.apple.mail", "Mail"), !is_on)] {
            let reads = desk.reads();
            desk.opens(app.clone(), &app.id);
            desk.types("This is a");
            assert_eq!((desk.reads() > reads, desk.fake().shown.is_some()), (may, may), "{}, {is_on}", app.name);
        }
    }
}

/// Writes enough to be an example and to show a style, and starts in the next field.
fn after_writing(desk: &mut Desk) {
    desk.set(Action::Set(Switch::LearnTyping, true));
    for number in 0..10 {
        desk.goes_to(Paper { id: format!("paper {number}"), ..Paper::default() });
        desk.types(&format!("we meet at the greenhouse on day {number}"));
        desk.wait(3_000);
    }
    desk.goes_to(away());
    desk.types("This is a");
}

#[test]
fn every_kind_of_context_reaches_the_model_only_when_its_switch_is_on() {
    let set = |what, is_on| Action::Set(Switch::Read(what), is_on);
    for (what, part) in [
        (Read::Place, "in Notes"),
        (Read::Clipboard, "tulips in the shed"),
        (Read::Recent, "greenhouse"),
        (Read::Voice, "in lowercase"),
    ] {
        let prompt = |is_on: bool| {
            let mut desk = Desk::new();
            desk.fake().clipboard = Some("tulips in the shed".into());
            for other in [Read::Place, Read::Clipboard, Read::Recent, Read::Voice] {
                desk.set(set(other, is_on == (other == what)));
            }
            after_writing(&mut desk);
            desk.prompt()
        };
        let (with, without) = (prompt(true), prompt(false));
        assert!(with.contains(part), "{what:?} is on: {with}");
        assert!(!without.contains(part), "{what:?} is off: {without}");
    }
}

#[test]
fn a_clipboard_that_macos_keeps_closed_is_said() {
    let mut desk = Desk::new();
    desk.fake().is_clipboard_closed = true;
    desk.set(Action::Set(Switch::Read(Read::Clipboard), true));
    let said = |desk: &mut Desk, is_closed| desk.fake().updates.contains(&Update::ClipboardClosed(is_closed));
    assert!(said(&mut desk, true) && !said(&mut desk, false));
    desk.fake().is_clipboard_closed = false;
    desk.types("This is a");
    assert!(said(&mut desk, false));
}

#[test]
fn about_me_goes_along_until_it_is_empty() {
    let mut desk = Desk::new();
    desk.set(Action::SetAboutMe("I grow dahlias.".into()));
    desk.types("This is a");
    assert!(desk.prompt().contains("I grow dahlias."));
    desk.set(Action::SetAboutMe(String::new()));
    desk.types(" nice");
    assert!(!desk.prompt().contains("dahlias"));
}

#[test]
fn tab_learns_from_what_the_owner_allows() {
    let is_typed = |learned: &Learned| matches!(learned, Learned::Wrote(_));
    for (suggestions, typing) in [(true, false), (false, true), (false, false), (true, true)] {
        let mut desk = Desk::new();
        desk.set(Action::Set(Switch::LearnSuggestions, suggestions));
        desk.set(Action::Set(Switch::LearnTyping, typing));
        desk.types("This is a");
        desk.press(Take::Word);
        desk.goes_to(away());
        let learned = desk.learned();
        assert_eq!(learned.iter().any(is_typed), typing, "{learned:?}");
        assert_eq!(learned.iter().any(|it| !is_typed(it)), suggestions, "{learned:?}");
        // What isn't stored isn't remembered either.
        assert_eq!(desk.tabs.passages.is_empty(), learned.is_empty());
    }
}

#[test]
fn delete_leaves_nothing_on_the_disk_or_in_a_prompt_or_in_the_model() {
    let mut desk = Desk::new();
    after_writing(&mut desk);
    assert!(desk.prompt().contains("greenhouse") && !desk.learned().is_empty());
    // This one isn't finished yet, and it goes as well.
    desk.types(" orchid");
    let unloads = desk.fake().unloads;
    desk.send(Input::Forget);
    assert_eq!((desk.learned(), desk.tabs.passages.len()), (vec![], 0));
    assert_eq!(desk.fake().updates.last(), Some(&Update::Learned(0)));
    assert!(desk.fake().unloads > unloads, "the model remembers what it read last");
    desk.goes_to(Paper { id: "next".into(), ..Paper::default() });
    desk.types("This is a");
    assert!(!desk.prompt().contains("greenhouse") && !desk.prompt().contains("orchid"));
    // No word of it is suggested either.
    desk.types(" gree");
    assert!(desk.fake().shown.as_ref().is_none_or(|text| !text.starts_with("nhouse")));
}

#[test]
fn tab_pauses_without_memory_and_comes_back_after_a_calm_while() {
    let doing = |desk: &mut Desk| {
        desk.fake().updates.iter().rev().find_map(|it| match it {
            Update::Doing(now) => Some(*now),
            _ => None,
        })
    };
    for by_call in [true, false] {
        let mut desk = Desk::new();
        assert_eq!(doing(&mut desk), Some(Now::Ready));
        let short = |desk: &mut Desk, is_short: bool| {
            if by_call {
                desk.send(Input::CallNeedsMemory(is_short));
            } else {
                desk.fake().is_short = is_short;
            }
            desk.wait(2_500);
        };
        desk.types("This is a");
        short(&mut desk, true);
        assert_eq!((doing(&mut desk), desk.fake().shown.clone()), (Some(Now::Paused), None));
        assert!(desk.fake().unloads > 0);
        let reads = desk.reads();
        desk.types(" test");
        assert_eq!(desk.reads(), reads, "a pause reads nothing");
        // Its own model leaving can be what made room, so it doesn't come back at once.
        short(&mut desk, false);
        desk.wait(20_000);
        assert_eq!(doing(&mut desk), Some(Now::Paused));
        desk.wait(12_000);
        assert_eq!(doing(&mut desk), Some(Now::Ready));
        desk.types(" of");
        assert!(desk.fake().shown.is_some());
    }
}

#[test]
fn stenotab_keeps_its_keys_while_it_runs() {
    let mut desk = Desk::new();
    desk.fake().has_rival = true;
    desk.wait(2_500);
    assert_eq!(desk.fake().updates.last(), Some(&Update::Doing(Now::StenoTab)));
    let reads = desk.reads();
    desk.types("This is a");
    assert_eq!((desk.reads(), desk.fake().shown.clone()), (reads, None));
    desk.fake().has_rival = false;
    desk.wait(2_500);
    desk.types(" new");
    assert!(desk.fake().shown.is_some());
}

#[test]
fn another_server_counts_at_once() {
    let mut desk = Desk::new();
    desk.set(Action::SetServer(Server::Own));
    assert_eq!(desk.fake().servers, [""; 0]);
    desk.set(Action::SetServer(Server::Other("http://localhost:7000".into())));
    assert_eq!(desk.fake().servers[0], "http://127.0.0.1:7000");
}

#[test]
fn the_log_never_holds_what_was_typed_or_where() {
    let mut desk = Desk::new();
    after_writing(&mut desk);
    desk.send(Input::Forget);
    let log = std::fs::read_to_string(desk.folder.path().join("steno.log")).unwrap_or_default();
    assert!(!log.contains("greenhouse") && !log.contains("Notes"), "{log}");
}
