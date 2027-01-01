//! Plays an owner who writes in made-up fields. The switches are those of the window: each test goes from the click to
//! what the model gets to see, or to what is on the disk.
use super::{eyes::Eyes, made_up::*, parts::Rules, *};
use crate::state::{Action, AppSwitch, Context as Read, Mode, Pairs, Server, Switch};
use core::prelude::v1::test;
use std::sync::Arc;
use steno_mac::{Refusal, Take};
use steno_store::Part;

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
        (Insertion::Refused(Refusal::KeysHeld), false, true),
    ] {
        let mut desk = Desk::new();
        desk.types("This is a");
        desk.fake().result = result;
        desk.press(Take::Word);
        desk.types(" and more");
        desk.goes_to(away());
        let learned = desk.learned();
        let suggestions = learned.iter().filter(|it| matches!(it, Learned::Suggestion(_))).count();
        assert_eq!(suggestions, usize::from(is_kept), "{result:?}: {learned:?}");
        assert_eq!(format!("{learned:?}").contains("good"), is_kept, "{result:?}: {learned:?}");
        assert_eq!(desk.fake().given_back, usize::from(is_given_back));
    }
}

/// Lets everything arrive, in the order in which it comes.
fn arrive(desk: &mut Desk) {
    for _ in 0..9 {
        desk.fake().see();
        desk.settle();
        desk.fake().land();
        desk.settle();
    }
}

#[test]
fn the_next_word_waits_until_the_last_one_is_there() {
    let mut desk = Desk::new();
    desk.types("This is a");
    desk.fake().is_slow = true;
    desk.press(Take::Word);
    desk.press(Take::Word);
    desk.press(Take::Word);
    assert_eq!((desk.text().as_str(), desk.fake().written.len()), ("This is a", 0));
    desk.fake().land();
    desk.settle();
    // Nobody saw yet where the cursor is now.
    assert_eq!((desk.text().as_str(), desk.fake().on_its_way.is_some()), ("This is a good", false));
    assert_eq!(desk.learned(), []);
    arrive(&mut desk);
    assert_eq!((desk.text().as_str(), desk.fake().given_back), ("This is a good answer to", 0));

    // When one of them fails, the keys behind it are for a text that isn't there.
    let mut desk = Desk::new();
    desk.types("This is a");
    desk.fake().is_slow = true;
    desk.fake().result = Insertion::Uncertain;
    desk.press(Take::Word);
    desk.press(Take::Word);
    arrive(&mut desk);
    assert_eq!((desk.text().as_str(), desk.fake().given_back), ("This is a good", 1));
}

#[test]
fn a_key_is_only_for_the_text_that_showed() {
    type Act = fn(&mut Screen);
    let acts: [(&str, Act); 5] = [
        ("the cursor moved", |screen| {
            let paper = screen.paper.as_mut().unwrap();
            paper.after = paper.before.split_off(4);
        }),
        ("something is selected", |screen| {
            let paper = screen.paper.as_mut().unwrap();
            paper.selected = paper.before.split_off(4);
        }),
        ("the text changed", |screen| screen.paper.as_mut().unwrap().before = "This is b".into()),
        ("another field has the cursor", |screen| screen.paper.as_mut().unwrap().id = "2".into()),
        ("another app is in front", |screen| {
            screen.app = Some(app("com.apple.mail", "Mail"));
            screen.paper.as_mut().unwrap().id = "mail".into();
        }),
    ];
    for (name, act) in acts {
        for sees in ["nobody saw it yet", "somebody saw it", "another suggestion shows"] {
            let mut desk = Desk::new();
            desk.types("This is a");
            assert!(desk.fake().shown.is_some());
            desk.fake().is_slow = true;
            let key = desk.key(Take::All);
            act(&mut desk.screen());
            let now = desk.screen().paper.clone();
            if sees != "nobody saw it yet" {
                desk.fake().look();
                desk.fake().see();
                desk.settle();
            }
            if sees == "another suggestion shows" {
                desk.fake().is_slow = false;
                desk.wait(500);
                desk.fake().is_slow = true;
            }
            desk.send(Input::Pressed(Pressed::new(key)));
            arrive(&mut desk);
            assert_eq!(desk.screen().paper, now, "{name}, {sees}");
            assert_eq!(desk.fake().given_back, 1, "{name}, {sees}");
        }
    }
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
    desk.opens(app("com.apple.Notes", "Notes"), "passed by");
    desk.fake().stopped.clear();
    desk.opens(app("com.apple.mail", "Mail"), "mail");
    assert!(desk.fake().stopped.contains(&READY), "the cursor only passed by the first one");
    let (ask, ready, most) = desk.fake().asked.last().unwrap().clone();
    assert_eq!((ask, most), (READY, 1));
    assert!(ready.contains("in Mail"));
    desk.fake().stopped.clear();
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

/// Whoever reads a field can be slow, and the owner is not.
#[test]
fn a_look_on_its_way_ends_with_what_it_was_allowed() {
    fn turn_off(desk: &mut Desk) {
        desk.set(Action::Set(Switch::Mode(Mode::Tab), false));
    }
    fn exclude(desk: &mut Desk) {
        desk.set(Action::SetApp("com.apple.Notes".into(), AppSwitch::Suggest, false));
    }
    for change in [turn_off, exclude] {
        let mut desk = Desk::new();
        desk.fake().asked.clear();
        desk.fake().is_slow = true;
        desk.screen().paper.as_mut().unwrap().before = "My secret plan".into();
        desk.fake().look();
        desk.fake().see();
        let seen = desk.fake().answers.pop_back().expect("a look");
        change(&mut desk);
        desk.hears(seen);
        assert!(!format!("{:?}", desk.tabs.tab).contains("secret"));
        arrive(&mut desk);
        desk.wait(2_000);
        assert!(desk.fake().asked.is_empty() && desk.tabs.around.is_none());
        assert!(!format!("{:?}", desk.tabs.tab).contains("secret"));
    }

    // The rules change while the app answers. That another app is meant makes no difference.
    let eyes = Arc::new(Eyes::new(Played::default()));
    let rules = |others| Some(Rules { others, ..Rules::default() });
    eyes.fields.screen().app = Some(app("com.apple.Notes", "Notes"));
    for (change, is_there) in
        [(None, true), (Some(None), false), (Some(rules(false)), false), (Some(rules(true)), false)]
    {
        eyes.allow(rules(true));
        let for_later = eyes.clone();
        eyes.fields.screen().paper = Some(Paper::default());
        eyes.fields.screen().meanwhile = Some(Box::new(move |_| {
            if let Some(rules) = &change {
                for_later.allow(rules.clone());
            }
        }));
        assert_eq!(eyes.look().is_some(), is_there);
    }

    // Finding a field can take a second, and its text is only read when that is still allowed.
    type Turn = fn(&Eyes<Played>, &mut Screen);
    let changes: [(&str, Turn); 3] = [
        ("Tab is off", |eyes, _| _ = eyes.allow(None)),
        ("the app is out", |eyes, _| _ = eyes.allow(Some(Rules::default()))),
        ("it asks for a password", |_, screen| screen.paper.as_mut().unwrap().is_password = true),
    ];
    for (name, change) in changes {
        eyes.allow(rules(true));
        let for_later = eyes.clone();
        let mut screen = eyes.fields.screen();
        (screen.paper, screen.reads) = (Some(Paper { before: "hunter2".into(), ..Paper::default() }), 0);
        screen.first = Some(Box::new(move |screen| change(&for_later, screen)));
        drop(screen);
        let seen = eyes.look();
        assert!(seen.is_none_or(|seen| matches!(seen.what, What::Elsewhere)), "{name}");
        assert_eq!(eyes.fields.screen().reads, 0, "{name}");
    }
}

/// The permission is for one write, and nothing that comes later gives it back.
#[test]
fn a_write_that_was_called_off_never_lands() {
    type End = fn(&mut Desk);
    let ends: [(&str, End); 4] = [
        ("Tab is off for a moment", |desk| {
            [false, true].into_iter().for_each(|is_on| desk.set(Action::Set(Switch::Mode(Mode::Tab), is_on)));
        }),
        ("the app is out for a moment", |desk| {
            let set = |is_on| Action::SetApp(NOTES.into(), AppSwitch::Suggest, is_on);
            [false, true].into_iter().for_each(|is_on| desk.set(set(is_on)));
        }),
        ("all is deleted", |desk| desk.send(Input::Forget)),
        ("the owner was somewhere else", |desk| {
            let paper = desk.screen().paper.replace(away());
            desk.fake().look();
            desk.fake().see();
            desk.settle();
            desk.screen().paper = paper;
        }),
    ];
    for (name, end) in ends {
        let mut desk = Desk::new();
        desk.types("This is a");
        desk.fake().is_slow = true;
        desk.press(Take::Word);
        end(&mut desk);
        arrive(&mut desk);
        assert_eq!((desk.text().as_str(), desk.fake().given_back), ("This is a", 1), "{name}");
    }
}

#[test]
fn a_key_takes_no_more_than_what_showed() {
    let mut desk = Desk::new();
    desk.fake().model = Model::Hangs;
    desk.types("This is a");
    let ask = desk.fake().asked.last().unwrap().0;
    let piece = |desk: &mut Desk, piece: &str| desk.send(Input::Answer { ask, piece: Some(piece.into()) });
    piece(&mut desk, " good answer");
    let shown = desk.fake().shown.clone().unwrap();
    let key = desk.key(Take::All);
    // More of it comes before anybody hears of the key.
    piece(&mut desk, " to all of this");
    assert_ne!(desk.fake().shown.as_ref(), Some(&shown));
    desk.send(Input::Pressed(Pressed::new(key)));
    assert_eq!(desk.text(), format!("This is a{shown}"));
}

/// The first one takes all that showed, so nothing is left for the second, whatever the model adds meanwhile.
#[test]
fn a_second_quick_key_takes_nothing_and_goes_nowhere() {
    // Both keys can be there before the text goes out, or the second one comes right after that.
    for is_late in [false, true] {
        let mut desk = Desk::new();
        desk.fake().model = Model::Hangs;
        desk.types("This is a");
        let ask = desk.fake().asked.last().unwrap().0;
        desk.send(Input::Answer { ask, piece: Some(" good answer".into()) });
        let shown = desk.fake().shown.clone().unwrap();
        let (first, second) = (desk.key(Take::All), desk.key(Take::All));
        desk.fake().is_slow = true;
        // The one before them is still out.
        desk.tabs.spot.take_if(|_| !is_late);
        desk.hears(Input::Pressed(Pressed::new(first)));
        desk.hears(Input::Pressed(Pressed::new(second)));
        desk.send(Input::Answer { ask, piece: Some(" to all of this".into()) });
        desk.fake().look();
        arrive(&mut desk);
        assert_eq!((desk.text(), desk.fake().given_back), (format!("This is a{shown}"), 0), "{is_late}");
        assert_eq!(desk.fake().shown.as_deref(), Some(" to all of this"));
    }
}

/// Another app hangs, and with it the write or the look after it.
#[test]
fn a_key_behind_something_that_hangs_waits_only_for_a_moment() {
    for has_landed in [false, true] {
        let mut desk = Desk::new();
        desk.types("This is a");
        desk.fake().is_slow = true;
        desk.press(Take::Word);
        desk.press(Take::Word);
        if has_landed {
            desk.fake().land();
            desk.settle();
        }
        desk.wait(300);
        assert!(desk.fake().shown.is_some() && desk.tabs.pressed.len() == 1);
        desk.wait(300);
        assert!(desk.fake().shown.is_none(), "without grey text the keys are free");
        assert!(desk.tabs.pressed.is_empty());
        arrive(&mut desk);
        assert_eq!(desk.text(), "This is a good");
        assert_eq!(desk.fake().shown.as_deref(), Some(" answer to all of this"), "it goes on once the app answers");
    }
}

#[test]
fn a_field_that_turns_into_one_for_a_password_is_left() {
    let mut desk = Desk::new();
    desk.types("This is a");
    assert!(desk.fake().shown.is_some());
    let asked = desk.fake().asked.len();
    desk.screen().meanwhile = Some(Box::new(|screen| {
        let paper = screen.paper.as_mut().unwrap();
        (paper.before, paper.is_password) = ("hunter2".into(), true);
    }));
    desk.notice();
    assert!(desk.fake().shown.is_none() && desk.tabs.place.is_none());
    desk.wait(5_000);
    assert_eq!(desk.fake().asked.len(), asked);
    assert!(!format!("{:?}{:?}", desk.tabs.tab, desk.learned()).contains("hunter"));
    assert!(format!("{:?}", desk.learned()).contains("This is a"), "what was written before it still counts");
}

#[test]
fn a_change_of_the_settings_ends_everything_that_is_open() {
    let changes = [
        Action::Set(Switch::LearnTyping, false),
        Action::Set(Switch::Read(Read::Place), false),
        Action::SetApp("com.apple.mail".into(), AppSwitch::Suggest, false),
        Action::Set(Switch::Mode(Mode::Tab), false),
    ];
    for change in changes {
        // The grey text and the key for it.
        let mut desk = Desk::new();
        desk.types("This is a");
        desk.fake().is_slow = true;
        let key = desk.key(Take::All);
        desk.set(change.clone());
        assert_eq!(desk.fake().shown, None);
        desk.send(Input::Pressed(Pressed::new(key)));
        assert_eq!(desk.fake().given_back, 1);

        // A question that waits, one that is out, and the model that gets ready.
        for (text, wait) in [("This is", 0), ("This is", 200), ("", 0), ("", 200)] {
            let mut desk = Desk::new();
            desk.fake().model = Model::Hangs;
            desk.goes_to(Paper { id: "2".into(), before: text.into(), ..Paper::default() });
            desk.wait(wait);
            let asked = std::mem::take(&mut desk.fake().asked);
            desk.fake().is_slow = true;
            desk.set(change.clone());
            assert!(desk.tabs.asking.is_empty() && desk.fake().stopped.contains(&READY));
            assert!(asked.iter().all(|(ask, ..)| desk.tabs.parts.stopped.contains(ask)), "{change:?}, {text:?}");
            // Nobody listens to the answer any more.
            asked.iter().for_each(|(ask, ..)| desk.send(Input::Answer { ask: *ask, piece: Some(" late".into()) }));
            assert_eq!(desk.fake().shown, None);
        }
    }
}

/// What was learned before the owner kept Tab out of an app stays in the store, and nothing of it is used.
#[test]
fn what_comes_from_an_app_that_is_turned_off_now_is_used_nowhere() {
    let mut desk = Desk::new();
    desk.opens(app("com.apple.mail", "Mail"), "mail");
    after_writing(&mut desk);
    let is_used = |desk: &mut Desk| {
        desk.opens(app("com.apple.Notes", "Notes"), "note");
        desk.types("This is a gree");
        let is_known = desk.fake().shown.as_ref().is_some_and(|text| text.starts_with("nhouse"));
        desk.types("k");
        (is_known, desk.prompt().contains("greenhouse"), !desk.tabs.passages.is_empty())
    };
    assert_eq!(is_used(&mut desk), (true, true, true));
    desk.set(Action::SetApp("com.apple.mail".into(), AppSwitch::Suggest, false));
    desk.goes_to(away());
    let notes = desk.tabs.passages.iter().all(|passage| passage.place.app.as_deref() == Some("com.apple.Notes"));
    assert!(notes, "{:?}", desk.tabs.passages);
    let (is_known, is_in_prompt, _) = is_used(&mut desk);
    assert_eq!((is_known, is_in_prompt), (false, false));
    assert!(format!("{:?}", desk.learned()).contains("greenhouse"));
    desk.set(Action::SetApp("com.apple.mail".into(), AppSwitch::Suggest, true));
    desk.goes_to(away());
    assert_eq!(is_used(&mut desk), (true, true, true));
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
    for (what, part) in
        [(Read::Place, "in Notes"), (Read::Clipboard, "tulips in the shed"), (Read::Recent, "greenhouse")]
    {
        let prompt = |is_on: bool| {
            let mut desk = Desk::new();
            desk.fake().clipboard = Some("tulips in the shed".into());
            for other in [Read::Place, Read::Clipboard, Read::Recent] {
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
    let said = |desk: &mut Desk, is_closed| {
        desk.fake().updates.iter().any(|it| matches!(it, Update::ClipboardClosed(closed) if *closed == is_closed))
    };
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
fn a_change_under_words_counts_at_once() {
    let mut desk = Desk::new();
    let shows = |desk: &mut Desk, before: &str| {
        desk.goes_to(away());
        desk.goes_to(Paper { id: "words".into(), before: before.into(), ..Paper::default() });
        desk.wait(1_000);
        desk.fake().shown.clone()
    };
    assert_eq!(shows(&mut desk, "we go to daed").as_deref(), Some(" good answer to all of this"));
    desk.set(Action::AddWord("Daedalus".into()));
    assert_eq!(shows(&mut desk, "we go to daed").as_deref(), Some("alus"));
    desk.set(Action::DeleteWord("Daedalus".into()));
    desk.set(Action::SavePair(Pairs::Corrections, None, "good answer".into(), "right answer".into()));
    desk.set(Action::SavePair(Pairs::Replacements, None, "all".into(), "every bit".into()));
    assert_eq!(shows(&mut desk, "we go to daed").as_deref(), Some(" right answer to all of this"));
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
fn an_accepted_text_is_kept_when_it_stays_and_with_one_line_before_it() {
    let line = |desk: &mut Desk| {
        desk.set(Action::Set(Switch::LearnTyping, false));
        desk.types("somebody else's line\nThis is a");
        desk.press(Take::Word);
    };
    let kept = |desk: &Desk| {
        let learned = desk.learned().into_iter().map(|learned| match learned {
            Learned::Suggestion(passage) if passage.how == How::Taken => (passage.before, passage.text),
            learned => panic!("{learned:?}"),
        });
        learned.collect::<Vec<_>>()
    };
    let one = vec![("This is a".to_owned(), " good".to_owned())];
    for (name, act, wanted) in [
        ("it stays", (|desk| desk.wait(9_000)) as fn(&mut Desk), &one),
        ("somebody goes on", |desk| desk.types(" and more"), &one),
        ("it is sent", |desk| desk.goes_to(Paper { id: "1".into(), ..Paper::default() }), &one),
        ("it is deleted", |desk| desk.goes_to(Paper { id: "1".into(), before: "This is a".into(), ..away() }), &vec![]),
        (
            "it is deleted after a while",
            |desk| {
                desk.types(" bad");
                desk.goes_to(Paper { id: "1".into(), before: "This is a pity".into(), ..away() });
            },
            &vec![],
        ),
        // Typed along, and then the last word of it accepted.
        ("somebody types it", |desk| desk.types(" answer to all of this and"), &one),
    ] {
        let mut desk = Desk::new();
        line(&mut desk);
        act(&mut desk);
        desk.goes_to(away());
        assert_eq!(kept(&desk), *wanted, "{name}");
        assert_eq!(desk.tabs.passages.len(), wanted.len(), "{name}");
    }
}

#[test]
fn an_undone_suggestion_isnt_kept_as_typed() {
    let mut desk = Desk::new();
    desk.types("This is a");
    desk.press(Take::Word);
    desk.goes_to(Paper { id: "1".into(), before: "This is a".into(), ..away() });
    desk.types(" pity");
    desk.goes_to(away());
    let learned = format!("{:?}", desk.learned());
    assert!(learned.contains("pity") && !learned.contains("good") && !learned.contains("Undone"), "{learned}");
}

#[test]
fn tab_reads_what_it_learned_only_while_it_works_and_not_all_of_it() {
    let mut desk = Desk::new();
    let place = Place { app: Some("com.apple.Notes".into()), ..Place::default() };
    let all = (0..MOST + 100).map(|number| {
        let passage = Passage {
            how: How::Taken,
            before: String::new(),
            text: format!("text {number}"),
            place: place.clone(),
            at: 1_780_000_000.,
        };
        (moment(passage.at), Learned::Suggestion(passage))
    });
    desk.tabs.store.add_all_learned(all).unwrap();
    let known = |desk: &mut Desk| {
        let count = desk.fake().updates.iter().rev().find_map(|it| match it {
            Update::Learned(count) => Some(*count),
            _ => None,
        });
        (desk.tabs.passages.len(), count)
    };
    desk.set(Action::Set(Switch::Mode(Mode::Tab), false));
    assert_eq!(known(&mut desk), (0, Some(MOST + 100)));
    desk.set(Action::Set(Switch::Mode(Mode::Tab), true));
    assert_eq!(known(&mut desk), (MOST, Some(MOST + 100)));
    assert_eq!(desk.tabs.passages.last().unwrap().text, format!("text {}", MOST + 99));
}

/// The same for what became too old, which the app deletes from the store by itself.
#[test]
fn nothing_that_was_deleted_stays_in_memory() {
    for is_too_old in [false, true] {
        let mut desk = Desk::new();
        after_writing(&mut desk);
        desk.types(" greenhouse");
        desk.press(Take::Word);
        desk.fake().model = Model::Hangs;
        desk.types(" and");
        let (unloads, asked) = (desk.fake().unloads, desk.fake().asked.last().unwrap().0);
        desk.fake().is_slow = true;
        if is_too_old {
            // Nothing happens when nothing was.
            desk.send(Input::Cleared);
            assert_eq!(desk.fake().unloads, unloads);
            desk.tabs.store.delete_all_learned().unwrap();
            desk.send(Input::Cleared);
        } else {
            desk.send(Input::Forget);
        }
        assert!(desk.fake().stopped.contains(&asked) && desk.fake().unloads > unloads);
        let tabs = &desk.tabs;
        let left = format!("{:?} {:?} {:?} {}", tabs.tab, tabs.passages, tabs.taken, tabs.text);
        assert!(!left.contains("greenhouse"), "{left}");
        assert!(tabs.asking.is_empty() && tabs.preface.is_none() && tabs.around.is_none());
    }
}

#[test]
fn the_owner_hears_that_nothing_was_deleted() {
    let disk = crate::made_up::Disk::new();
    let mut desk = Desk::new();
    desk.tabs.store =
        Store::open(&disk.path().join("store"), &crate::made_up::Keys::new(disk.path().join("keys"))).unwrap();
    after_writing(&mut desk);
    disk.fill();
    desk.send(Input::Forget);
    assert!(desk.fake().updates.iter().any(|update| matches!(update, Update::NotDeleted(_))));
    let left = desk.tabs.store.count_learned().unwrap();
    assert!(left > 0 && matches!(desk.fake().updates.last(), Some(Update::Learned(count)) if *count == left));
    disk.make_room();
    desk.fake().updates.clear();
    desk.send(Input::Forget);
    assert!(matches!(desk.fake().updates[..], [Update::Learned(0)]));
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
    assert!(matches!(desk.fake().updates.last(), Some(Update::Learned(0))));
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
    assert!(matches!(desk.fake().updates.last(), Some(Update::Doing(Now::StenoTab))));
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

/// Numbers that look random and are the same in every run.
struct Dice(u64);

impl Dice {
    fn below(&mut self, end: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % end
    }
}

const NOTES: &str = "com.apple.Notes";
const MAIL: &str = "com.apple.mail";
/// Only typed into fields for passwords, and only into Mail.
const SECRET: char = 'Ψ';
const FOR_MAIL: char = 'Ω';

/// One thing that the owner does in the field in front.
fn act(screen: &mut Screen, dice: &mut Dice, shown: Option<&str>, typed: &mut String) {
    let is_mail = screen.app.as_ref().is_some_and(|app| app.id == MAIL);
    let Some(paper) = &mut screen.paper else { return };
    match dice.below(20) {
        0..=11 => {
            let along = shown.and_then(|text| text.chars().next()).filter(|_| dice.below(4) == 0);
            let letter = match dice.below(6) {
                _ if paper.is_password => SECRET,
                _ if along.is_some() => along.unwrap(),
                0 if is_mail => FOR_MAIL,
                1 => ' ',
                other => char::from(b'a' + other as u8),
            };
            paper.selected.clear();
            paper.before.push(letter);
            typed.push(letter);
        }
        12 | 13 => drop(paper.before.pop()),
        14 | 15 => {
            let (from, _) = paper.before.char_indices().nth_back(dice.below(4)).unwrap_or_default();
            paper.selected = paper.before.split_off(from) + &paper.selected;
        }
        16 => paper.before += &std::mem::take(&mut paper.selected),
        17 => {
            let (from, _) = paper.before.char_indices().nth_back(dice.below(4)).unwrap_or_default();
            paper.after =
                [paper.before.split_off(from), std::mem::take(&mut paper.selected), paper.after.clone()].concat();
        }
        18 => paper.before += &[std::mem::take(&mut paper.selected), std::mem::take(&mut paper.after)].concat(),
        _ => (paper.before, paper.selected, paper.after) = Default::default(),
    }
}

/// What the owner had before their eyes when they pressed a key.
struct Wish {
    number: u64,
    /// The field with the whole suggestion in it.
    text: String,
    is_all: bool,
    /// How often they had changed the settings by then.
    changes: usize,
}

/// What the owner allows, as they know it. Tab is never asked.
struct Allows {
    tab: bool,
    mail: bool,
    typing: bool,
    suggestions: bool,
}

/// Somebody types, selects, sends, switches, accepts, takes that back and changes the settings at any moment. The fields,
/// the model and the writes answer when they like, and things also happen while a field is read. Nothing gets into a field
/// but what showed right there, and nothing into the store or to the model but what the owner allows.
#[test]
fn nothing_happens_that_the_owner_didnt_want() {
    let (mut landed, mut given, mut undone, mut kept) = (0, 0, 0, [0; 2]);
    for seed in 0..300 {
        let mut dice = Dice(seed);
        let mut desk = Desk::new();
        desk.fake().model = Model::Counts;
        desk.fake().is_slow = true;
        let mut allows = Allows { tab: true, mail: true, typing: seed % 2 == 0, suggestions: true };
        desk.set(Action::Set(Switch::LearnTyping, allows.typing));
        let secret = Paper { id: "secret".into(), is_password: true, ..Paper::default() };
        let mut fields = vec![(NOTES, secret)];
        for (id, app) in [("one", NOTES), ("two", NOTES), ("three", MAIL)] {
            fields.push((app, Paper { id: id.into(), ..Paper::default() }));
        }
        let (mut wishes, mut changes) = (Vec::<Wish>::new(), 0);
        let (mut confirmed, mut unsure, mut typed) = (Vec::new(), Vec::new(), String::new());
        let (mut asked, mut stored, mut last) = (0, 0, None::<(String, String)>);
        let mut is_calm = false;
        for step in 0..1_500 {
            if step % 25 == 0 {
                is_calm = dice.below(3) > 0;
            }
            let shown = desk.fake().shown.clone();
            let roll = match dice.below(40) {
                0 if last.is_some() => 5,
                // Right while a text is on its way, they turn something off and on again.
                0 if desk.fake().on_its_way.is_some() => 7,
                // They don't wait until all of it is there.
                1..=10 if shown.is_some() && !desk.fake().words.is_empty() => 8,
                _ => dice.below(if is_calm { 120 } else { 14 }),
            };
            let is_moment = roll == 7 && desk.fake().on_its_way.is_some();
            match roll {
                0..=4 => act(&mut desk.screen(), &mut dice, shown.as_deref(), &mut typed),
                // The last text that they accepted was a mistake.
                5 => {
                    let mut screen = desk.screen();
                    let paper = screen.paper.as_mut().unwrap();
                    let text = last.take_if(|(id, _)| *id == paper.id).map(|(_, text)| text).unwrap_or_default();
                    if let Some(left) = paper.before.strip_suffix(&text).filter(|_| !text.is_empty()) {
                        paper.before = left.to_owned();
                        undone += 1;
                    }
                }
                6 => {
                    let mut screen = desk.screen();
                    let app_id = if screen.app.as_ref().unwrap().id == MAIL { MAIL } else { NOTES };
                    let mut old = screen.paper.take().unwrap();
                    if old.is_password && old.id != "secret" {
                        old = Paper { id: old.id, ..Paper::default() };
                    }
                    fields.push((app_id, old));
                    let (app_id, paper) = fields.remove(dice.below(fields.len() - 1));
                    screen.app = Some(app(app_id, if app_id == MAIL { "Mail" } else { "Notes" }));
                    screen.paper = Some(paper);
                }
                7 => {
                    let is_on = is_moment || dice.below(3) > 0;
                    let (what, before) = match dice.below(if is_moment { 6 } else { 16 }) {
                        0 => (0, std::mem::replace(&mut allows.typing, is_on)),
                        1 => (1, std::mem::replace(&mut allows.suggestions, is_on)),
                        2 | 3 => (2, std::mem::replace(&mut allows.mail, is_on)),
                        4 | 5 => (3, std::mem::replace(&mut allows.tab, is_on)),
                        _ => continue,
                    };
                    // Now and then only for a moment.
                    let steps = if before == is_on { vec![!is_on, is_on] } else { vec![is_on] };
                    for is_on in steps {
                        desk.state.apply(match what {
                            0 => Action::Set(Switch::LearnTyping, is_on),
                            1 => Action::Set(Switch::LearnSuggestions, is_on),
                            2 => Action::SetApp(MAIL.into(), AppSwitch::Suggest, is_on),
                            _ => Action::Set(Switch::Mode(Mode::Tab), is_on),
                        });
                        changes += 1;
                        let settings = Settings::of(&desk.state, &desk.models);
                        desk.hears(Input::Settings(Box::new(settings)));
                    }
                }
                // The keys only belong to Steno while something shows.
                8..=14 => {
                    if let (Some(shown), Some(focus)) = (shown, desk.tabs.tab.focus()) {
                        let is_all = dice.below(3) == 0;
                        let text = focus.field.before.clone() + &shown;
                        // Now and then twice in a row, with the same key or with the other one.
                        let more = (dice.below(2) == 0).then(|| dice.below(2) == 0);
                        for is_all in [Some(is_all), more].into_iter().flatten() {
                            let key = desk.key(if is_all { Take::All } else { Take::Word });
                            wishes.push(Wish { number: key.number, text: text.clone(), is_all, changes });
                            // It comes behind everything that is on its way already.
                            desk.fake().answers.push_back(Input::Pressed(Pressed::new(key)));
                        }
                    }
                }
                _ => {}
            }
            if dice.below(3) == 0 && desk.fake().is_followed {
                desk.fake().look();
            }
            for _ in 0..dice.below(4) {
                match dice.below(7) {
                    5 | 6 => {
                        let word = desk.fake().words.pop_front();
                        word.into_iter().for_each(|word| desk.hears(word));
                    }
                    0 | 1 => {
                        // The owner doesn't wait for a look.
                        if dice.below(if is_calm { 30 } else { 3 }) == 0 {
                            let mut other = Dice(dice.below(1_000_000) as u64);
                            let turns = dice.below(4) == 0;
                            let meanwhile: Act = Box::new(move |screen| {
                                act(screen, &mut other, None, &mut String::new());
                                if turns && let Some(paper) = &mut screen.paper {
                                    (paper.before, paper.is_password) = (SECRET.to_string(), true);
                                }
                            });
                            let is_first = dice.below(2) == 0;
                            let mut screen = desk.screen();
                            *(if is_first { &mut screen.first } else { &mut screen.meanwhile }) = Some(meanwhile);
                        }
                        desk.fake().see();
                        let mut screen = desk.screen();
                        (screen.first, screen.meanwhile) = (None, None);
                    }
                    2 => {
                        let old = desk.screen().paper.clone().unwrap();
                        desk.fake().result =
                            if dice.below(4) == 0 { Insertion::Uncertain } else { Insertion::Confirmed };
                        let number = desk.fake().on_its_way.as_ref().map(|(.., key)| key.number);
                        let written = desk.fake().written.len();
                        desk.fake().land();
                        let new = desk.screen().paper.clone().unwrap();
                        if new == old {
                            continue;
                        }
                        landed += 1;
                        let text = desk.fake().written[written].clone();
                        assert_eq!(new, Paper { before: old.before.clone() + &text, ..old.clone() });
                        assert!(old.selected.is_empty() && !old.is_password, "{old:?}");
                        // One of the keys that they pressed for this text, and nothing changed since.
                        let is_wanted = wishes.iter().any(|wish| {
                            let is_it =
                                if wish.is_all { wish.text == new.before } else { wish.text.starts_with(&new.before) };
                            Some(wish.number) == number && wish.changes == changes && is_it
                        });
                        let same = wishes.iter().filter(|wish| Some(wish.number) == number);
                        let same: Vec<_> = same.map(|wish| (&wish.text, wish.is_all, wish.changes)).collect();
                        assert!(is_wanted, "seed {seed}, step {step}: {:?}, {changes} {same:?}", new.before);
                        let line = old.before.rsplit('\n').next().unwrap();
                        let start = line.char_indices().nth_back(199).map_or(0, |(at, _)| at);
                        if desk.fake().result == Insertion::Confirmed {
                            confirmed.push((line[start..].to_owned(), text.clone()));
                        } else {
                            unsure.push(text.clone());
                        }
                        last = Some((new.id, text));
                    }
                    _ => {
                        let Some(answer) = desk.fake().answers.pop_front() else { continue };
                        desk.hears(answer);
                    }
                }
            }
            // A write is quick, or nothing that waits for it would ever have its turn.
            let most = if desk.tabs.writing.is_some() || !desk.tabs.pressed.is_empty() { 25 } else { 120 };
            desk.pass(Duration::from_millis(dice.below(most) as u64));
            if desk.tabs.wake_at().is_some_and(|at| at <= desk.now) {
                desk.hears(Input::Tick);
            }

            for (_, prompt, _) in &desk.tabs.parts.asked[asked..] {
                assert!(allows.tab && !prompt.contains(SECRET), "{prompt}");
                assert!(allows.mail || !prompt.contains(FOR_MAIL), "{prompt}");
            }
            asked = desk.fake().asked.len();
            let all = if desk.tabs.count > stored { desk.tabs.store.learned::<Learned>().unwrap() } else { vec![] };
            for (_, learned) in all.into_iter().skip(stored) {
                let is_from_mail = |it: &Passage| it.place.app.as_deref() == Some(MAIL);
                assert!(allows.tab && (allows.mail || !learned.passages().iter().any(is_from_mail)));
                let text = format!("{learned:?}");
                assert!(!text.contains(SECRET), "{text}");
                match &learned {
                    Learned::Suggestion(it) if it.how == How::Taken => {
                        kept[0] += 1;
                        assert!(allows.suggestions);
                        assert!(confirmed.contains(&(it.before.clone(), it.text.clone())), "{text}");
                    }
                    Learned::Suggestion(it) => assert!(allows.typing && it.how == How::TypedAlong, "{text}"),
                    Learned::Wrote(episode) => {
                        kept[1] += 1;
                        assert!(allows.typing, "{text}");
                        assert!(episode.start.is_empty() && episode.end.is_empty(), "{text}");
                        // Whole words of an answer that maybe got into the field.
                        for unsure in unsure.iter().filter(|text| text.trim().len() > 4) {
                            let is_known = typed.contains(unsure.trim())
                                || confirmed.iter().any(|(_, text)| text.contains(unsure.trim()));
                            assert!(is_known || !text.contains(unsure.trim()), "{unsure}: {text}");
                        }
                    }
                }
            }
            stored = desk.tabs.count;
        }
        given += desk.fake().given_back;
    }
    println!("{landed} landed, {given} went back to the app, {undone} undone, {kept:?} kept");
    assert!(landed > 150 && given > 200 && undone > 20 && kept[0] > 20 && kept[1] > 50);
}

/// A text from StenoTab, written in this app. The owner typed it, or else they accepted it.
fn old(app: &str, text: &str, is_typed: bool, at: u64) -> Written {
    let at = moment(1_700_000_000. + at as f64);
    let part = Part { before: format!("somebody else\n{}", "x".repeat(300)), text: text.into(), at };
    Written { at, app: Some(app.into()), website: None, kind: Some("email".into()), is_typed, parts: vec![part] }
}

#[test]
fn only_what_steno_may_keep_comes_over_from_stenotab() {
    let mut desk = Desk::new();
    after_writing(&mut desk);
    let (mine, known) = (desk.learned(), desk.tabs.passages.len());
    desk.set(Action::SetApp("com.apple.mail".into(), AppSwitch::Suggest, false));
    let all = || {
        let nowhere = Written { app: None, ..old("", "nowhere", true, 1) };
        let empty = Written { parts: Vec::new(), ..old("com.apple.Notes", "", true, 1) };
        let texts = [
            old("com.apple.Notes", "greenhouse", true, 2),
            old("com.apple.mail", "in an app that is turned off", true, 3),
            old("com.apple.Notes", " tomatoes", false, 1),
        ];
        texts.into_iter().chain([nowhere, empty]).collect::<Vec<_>>()
    };
    let bring = |desk: &mut Desk| {
        desk.fake().answers.push_back(Input::BringOver(all(), 7));
        desk.settle();
        desk.fake().updates.iter().rev().find_map(|update| match update {
            Update::BroughtOver(result, import) => Some((*result.as_ref().unwrap(), *import)),
            _ => None,
        })
    };
    assert_eq!(bring(&mut desk), Some((2, 7)));
    let learned = desk.learned();
    assert_eq!(learned.len(), mine.len() + 2);
    let shown = format!("{learned:?}");
    assert!(shown.contains("greenhouse") && !shown.contains("somebody else") && !shown.contains("turned off"));
    assert!(!shown.contains(&"x".repeat(201)) && shown.contains(&"x".repeat(200)));
    // It is older than what the owner wrote here, and Tab uses it at once.
    let old: Vec<_> = desk.tabs.passages.iter().map(|passage| passage.text.as_str()).take(2).collect();
    assert_eq!((old, desk.tabs.passages.len()), (vec![" tomatoes", "greenhouse"], known + 2));
    assert_eq!(desk.tabs.passages[0].place.kind, Kind::Email);

    assert_eq!(bring(&mut desk), Some((0, 7)), "nothing comes twice");
    assert_eq!(desk.learned(), learned);
    desk.fake().answers.push_back(Input::Forget);
    desk.settle();
    assert_eq!((desk.learned(), desk.tabs.passages.len()), (vec![], 0));
}

/// It is there for later, and nothing is read of it before Tab may work.
#[test]
fn writing_from_stenotab_also_comes_over_while_stenotab_runs() {
    let mut desk = Desk::new();
    desk.fake().has_rival = true;
    desk.wait(5_000);
    desk.fake().answers.push_back(Input::BringOver(vec![old("com.apple.Notes", "greenhouse", true, 2)], 1));
    desk.settle();
    assert_eq!((desk.learned().len(), desk.tabs.passages.len()), (1, 0));
    desk.fake().has_rival = false;
    desk.wait(5_000);
    assert_eq!(desk.tabs.passages.len(), 1);

    // A deletion right behind it takes all of it away again.
    let more = vec![old("com.apple.Notes", "trellis", true, 3)];
    desk.fake().answers.extend([Input::BringOver(more, 2), Input::Forget]);
    desk.settle();
    assert_eq!((desk.learned(), desk.tabs.passages.len()), (vec![], 0));
}

#[test]
fn a_word_that_the_owner_removes_is_used_nowhere_until_undo() {
    let mut desk = Desk::new();
    after_writing(&mut desk);
    // What this test types would teach it other words.
    desk.set(Action::Set(Switch::LearnTyping, false));
    let words = |desk: &mut Desk| {
        desk.send(Input::ShowWords(7));
        match desk.fake().updates.last() {
            Some(Update::Words(7, words)) => words.clone(),
            update => panic!("{update:?}"),
        }
    };
    let is_used = |desk: &mut Desk| {
        desk.goes_to(Paper { id: "another".into(), ..Paper::default() });
        desk.types("This is a gree");
        let is_known = desk.fake().shown.as_ref().is_some_and(|text| text.starts_with("nhouse"));
        desk.types("k");
        let is_in_prompt = desk.prompt().contains("greenhouse");
        desk.goes_to(away());
        (is_known, is_in_prompt)
    };
    assert!(words(&mut desk).contains(&"greenhouse".into()));
    assert_eq!(is_used(&mut desk), (true, true));

    let (stored, unloads) = (desk.learned().len(), desk.fake().unloads);
    desk.set(Action::RemoveLearned("greenhouse".into()));
    assert_eq!(desk.fake().unloads, unloads + 1, "the model read it");
    let left = words(&mut desk);
    assert!(!left.contains(&"greenhouse".into()) && left.contains(&"meet".into()), "{left:?}");
    assert_eq!(is_used(&mut desk), (false, false));
    assert_eq!(desk.learned().len(), stored, "only the word goes");

    desk.set(Action::Undo);
    assert!(words(&mut desk).contains(&"greenhouse".into()));
    assert_eq!(is_used(&mut desk), (true, true));

    // The list is also there while Tab doesn't work.
    desk.set(Action::Set(Switch::Mode(Mode::Tab), false));
    assert!(words(&mut desk).contains(&"greenhouse".into()));
}

/// The lines above a field, the last one the nearest.
fn window(texts: &[&str]) -> Vec<steno_mac::Line> {
    let line = |(index, text): (usize, &&str)| steno_mac::Line { text: (*text).into(), distance: (9 - index) as f64 };
    texts.iter().enumerate().map(line).collect()
}

const MESSAGE: &str = "Priya: Are the invoices for Vandersteen ready?";

/// Somebody who opens a window with a message in it, and whose picture is there.
fn answering(message: &str) -> Desk {
    let mut desk = Desk::new();
    desk.screen().window = window(&[message]);
    desk.goes_to(Paper { id: "answer".into(), ..Paper::default() });
    desk
}

#[test]
fn the_first_suggestion_waits_for_no_picture_and_the_next_one_knows_the_message() {
    let mut desk = answering(MESSAGE);
    desk.types("They are");
    assert!(desk.fake().shown.is_some() && desk.fake().wants_window, "the picture isn't there yet");
    assert!(!desk.prompt().contains(MESSAGE));
    // It comes while they type, and the model doesn't read it before a pause.
    desk.fake().see_window();
    desk.settle();
    let readies = |desk: &mut Desk| desk.fake().asked.iter().filter(|(ask, ..)| *ask == READY).count();
    let before = readies(&mut desk);
    desk.types(" all");
    assert!(readies(&mut desk) == before && !desk.prompt().contains(MESSAGE));
    desk.wait(1_000);
    let (ask, prompt, most) = desk.fake().asked.last().unwrap().clone();
    assert!((ask, most) == (READY, 1) && prompt.contains(MESSAGE), "{prompt}");
    desk.types(" re");
    assert!(desk.prompt().contains(MESSAGE) && desk.prompt().ends_with("They are all re"));
    // It is right before the text, so nothing in front of it has to be read again.
    assert!(desk.prompt().split(MESSAGE).next().unwrap().contains("I am writing"));
    assert_eq!(desk.screen().pictures, 1);
}

#[test]
fn a_name_in_the_window_finishes_a_half_typed_one_and_is_not_learned() {
    let mut desk = answering(MESSAGE);
    desk.fake().see_window();
    desk.settle();
    desk.types("Hello Vand");
    assert_eq!(desk.fake().shown.as_deref(), Some("ersteen"));
    desk.goes_to(away());
    desk.types("Hello Vand");
    assert_ne!(desk.fake().shown.as_deref(), Some("ersteen"), "it goes with the field");
    assert!(!format!("{:?}", desk.learned()).contains("Vandersteen"));
    assert!(desk.tabs.tab.words.vocabulary().iter().all(|word| word.text != "Vandersteen"));
}

/// The title of a private window of every kind of browser, and of an ordinary one.
const BROWSERS: [(&str, &str, &str); 6] = [
    ("com.apple.Safari", "Tulips, navigation privée", "Tulips"),
    ("org.mozilla.firefox", "Tulips — Private Browsing", "Tulips"),
    ("app.zen-browser.zen", "Tulips — Privater Modus", "Tulips"),
    ("com.google.Chrome", "Tulips - Google Chrome (Incognito)", "Tulips - Google Chrome"),
    ("net.imput.helium", "Tulips - Helium (Incognito)", "Tulips - Helium"),
    ("com.microsoft.edgemac", "Tulips - Microsoft\u{200B} Edge (InPrivate)", "Tulips - Microsoft\u{200B} Edge"),
];

#[test]
fn nothing_from_a_private_browser_window_stays_and_tab_still_helps_there() {
    for (id, private, ordinary) in BROWSERS {
        for (title, is_private) in [(private, true), (ordinary, false)] {
            let mut desk = Desk::new();
            after_writing(&mut desk);
            desk.goes_to(Paper::default());
            desk.screen().pictures = 0;
            let before = desk.learned().len();
            (desk.screen().title, desk.screen().website) = (Some(title.into()), Some("example.com".into()));
            desk.screen().window = window(&[MESSAGE]);
            desk.opens(app(id, "Browser"), "comment");
            desk.fake().see_window();
            desk.settle();
            desk.types("They walk to the gree");
            assert!(desk.fake().shown.as_ref().is_some_and(|text| text.starts_with("nhouse")), "{title}");
            desk.types("nhouse. This is a");
            assert_eq!(desk.fake().shown.as_deref(), Some(" good answer to all of this"), "{title}");
            desk.press(Take::Word);
            desk.wait(9_000);
            desk.types(" and more");
            desk.goes_to(away());
            desk.screen().title = None;
            desk.opens(app("com.apple.Notes", "Notes"), "note");
            assert_eq!(desk.screen().pictures == 0, is_private, "{title}");
            let learned = desk.learned();
            assert_eq!(learned.len() == before, is_private, "{title}: {learned:?}");
            let known = format!("{learned:?}{:?}{:?}", desk.tabs.passages, desk.tabs.taken);
            assert_eq!(!known.contains("They walk") && !known.contains("example.com"), is_private, "{title}");
        }
    }
}

/// A page can open a question of its own while the picture is made, and then nobody knows the window any more.
#[test]
fn a_picture_is_thrown_away_when_the_window_turns_out_to_be_private() {
    let mut desk = Desk::new();
    desk.screen().title = Some("Tulips - Helium".into());
    desk.screen().window = window(&[MESSAGE]);
    desk.screen().during = Some(Box::new(|screen| screen.title = Some("example.com says".into())));
    desk.opens(app("net.imput.helium", "Helium"), "comment");
    desk.fake().see_window();
    desk.settle();
    desk.types("They are");
    assert!(desk.screen().pictures == 1 && !desk.prompt().contains(MESSAGE));
}

#[test]
fn nobody_takes_a_picture_where_tab_may_not_look() {
    let notes = || Some(app("com.apple.Notes", "Notes"));
    let password = Paper { id: "answer".into(), is_password: true, ..Paper::default() };
    let field = Paper { id: "answer".into(), ..Paper::default() };
    // Steno itself is never the app in front here, and stands as nobody.
    for (front, paper, is_off, is_app_off) in [
        (notes(), password, false, false),
        (None, field.clone(), false, false),
        (notes(), field.clone(), true, false),
        (notes(), field.clone(), false, true),
        (Some(app("com.apple.loginwindow", "Login")), field, false, false),
    ] {
        let mut desk = Desk::new();
        desk.fake().wants_window = false;
        desk.set(Action::Set(Switch::Read(Read::Screen), !is_off));
        if is_app_off {
            desk.set(Action::SetApp("com.apple.Notes".into(), AppSwitch::Suggest, false));
        }
        (desk.screen().app, desk.screen().pictures) = (front, 0);
        desk.goes_to(paper);
        desk.fake().see_window();
        // Also when somebody asks for it by mistake.
        desk.fake().wants_window = true;
        desk.fake().see_window();
        desk.settle();
        assert_eq!(desk.screen().pictures, 0);
        // Nobody asks the app for its field either.
        let searches = desk.screen().searches;
        let is_password = desk.screen().paper.as_ref().unwrap().is_password;
        assert!(desk.fake().eyes.look_around().is_none());
        assert_eq!(desk.screen().searches, searches + usize::from(is_password));
        assert!(desk.tabs.window.text.is_empty() && desk.tabs.window.new.is_none());
    }

    let mut state = Desk::new().state;
    state.granted.remove(&crate::state::Permission::Screen);
    let mut desk = Desk::with(state);
    desk.types("They are");
    assert!(!desk.fake().wants_window && desk.fake().shown.is_some(), "it works as before without the permission");
}

/// The owner changes something while the field is looked for, or while the picture is made.
#[test]
fn a_picture_under_older_rules_is_thrown_away() {
    let eyes = Arc::new(Eyes::new(Played::default()));
    let rules = |reads_windows| Some(Rules { others: true, reads_windows, ..Rules::default() });
    eyes.fields.screen().app = Some(app("com.apple.Notes", "Notes"));
    for is_early in [true, false] {
        for (change, is_there) in
            [(None, true), (Some(None), false), (Some(rules(false)), false), (Some(rules(true)), false)]
        {
            eyes.allow(rules(true));
            let later = eyes.clone();
            let act = Box::new(move |_: &mut Screen| {
                if let Some(rules) = &change {
                    later.allow(rules.clone());
                }
            });
            let mut screen = eyes.fields.screen();
            (screen.paper, screen.pictures) = (Some(Paper::default()), 0);
            *(if is_early { &mut screen.first } else { &mut screen.during }) = Some(act);
            drop(screen);
            assert_eq!(eyes.look_around().is_some(), is_there);
            assert_eq!(eyes.fields.screen().pictures, usize::from(is_there || !is_early));
        }
    }
}

#[test]
fn a_picture_that_comes_too_late_is_thrown_away() {
    let acts: [Act; 3] = [
        Box::new(|screen| screen.paper.as_mut().unwrap().id = "another".into()),
        Box::new(|screen| screen.paper.as_mut().unwrap().is_password = true),
        Box::new(|screen| screen.app = Some(app("com.apple.mail", "Mail"))),
    ];
    for act in acts {
        let mut desk = answering(MESSAGE);
        desk.screen().during = Some(act);
        desk.fake().see_window();
        assert!(desk.fake().answers.is_empty() && desk.screen().pictures == 1);
    }
    // It was on its way to the Engine already.
    let mut desk = answering(MESSAGE);
    desk.goes_to(away());
    desk.send(Input::Window { field: "answer".into(), lines: window(&[MESSAGE]) });
    assert!(desk.tabs.window.new.is_none() && desk.tabs.tab.names.is_empty());
}

#[test]
fn turning_it_off_empties_the_memory_at_once() {
    let mut desk = answering(MESSAGE);
    desk.fake().see_window();
    desk.settle();
    desk.wait(1_000);
    assert!(desk.tabs.window.text.contains(MESSAGE));
    let unloads = desk.fake().unloads;
    desk.set(Action::Set(Switch::Read(Read::Screen), false));
    assert!(desk.tabs.window.text.is_empty() && desk.tabs.tab.names.is_empty());
    assert_eq!(desk.fake().unloads, unloads + 1, "the model remembers what it read");
    desk.send(Input::Window { field: "answer".into(), lines: window(&[MESSAGE]) });
    desk.types("They are");
    assert!(!desk.prompt().contains(MESSAGE));
}

#[test]
fn it_looks_again_only_after_a_rest_and_when_the_last_look_is_old() {
    let mut desk = answering(MESSAGE);
    let looks = |desk: &mut Desk| {
        desk.fake().see_window();
        desk.settle();
        desk.screen().pictures
    };
    assert_eq!(looks(&mut desk), 1);
    desk.types("They are all there now, and I sent them to the others as well");
    assert_eq!(looks(&mut desk), 1, "never for a letter");
    desk.wait(10_000);
    desk.types(".");
    assert_eq!(looks(&mut desk), 1, "that was a moment ago");
    desk.wait(30_000);
    assert_eq!(looks(&mut desk), 1, "nobody writes");
    desk.types(" More");
    assert_eq!(looks(&mut desk), 2);
    // The message is sent, and somebody answers it.
    desk.screen().paper.as_mut().unwrap().before.clear();
    desk.notice();
    assert_eq!(looks(&mut desk), 2);
    desk.screen().window = window(&[MESSAGE, "Priya: Great, thank you!"]);
    desk.wait(5_000);
    desk.types("You");
    assert_eq!(looks(&mut desk), 3);
    desk.wait(1_000);
    desk.types("'re");
    assert!(desk.prompt().contains("Great, thank you!"));
}

/// The text of a window is somebody else's.
#[test]
fn the_text_of_a_window_never_reaches_the_disk() {
    let mut desk = answering(MESSAGE);
    desk.fake().see_window();
    desk.settle();
    desk.wait(1_000);
    desk.types("They are ready");
    desk.goes_to(away());
    assert!(!desk.learned().is_empty());
    assert!(!format!("{:?}", desk.learned()).contains("invoices"));
    let log = std::fs::read_to_string(desk.folder.path().join("steno.log")).unwrap_or_default();
    assert_eq!(log, "");
}
