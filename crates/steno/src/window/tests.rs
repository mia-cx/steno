//! Uses the whole window without a mouse, and checks that every control has a name.
use super::{Main, Page};
use crate::{
    Running, demo, look,
    made_up::{Hands, has_focus, is_control},
    models::Job,
    search::Search,
    state::{Action, Entry, Kind, OldWriting, Pairs, Service, Shown, State, Steno, Switch},
};
use gpui_kit::{App, AppContext, Entity, Role, TestAppContext, WindowOptions, open_window, px, test::TestWindowExt};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    rc::Rc,
    sync::Arc,
    time::Instant,
};
use steno_mac::{HoldKey, OnRecorded, Owner, Recorded, WrongKey};

struct Screen {
    hands: Hands,
    main: Entity<Main>,
    state: Entity<State>,
    /// A row waits for a key, and this gives it one.
    waits: Waits,
}

type Waits = Rc<RefCell<Option<OnRecorded>>>;

/// The keys do again what they usually do.
struct Back(Waits);

impl Drop for Back {
    fn drop(&mut self) {
        self.0.take();
    }
}

fn screen(state: State, cx: &mut TestAppContext) -> Screen {
    cx.update(|cx| {
        gpui_kit::init(cx);
        look::apply(cx);
    });
    let state = cx.new(|_| state);
    let answers = state.clone();
    let shown = cx.new(|_| Shown::default());
    let bar = shown.clone();
    let steno =
        Steno::new(state.clone(), shown, move |action: Action, cx: &mut App| demo::answer(&answers, &bar, action, cx))
            .with(Default::default(), Search::made_up(demo::calls::find));
    let waits = Waits::default();
    let asked = waits.clone();
    let steno = steno.recording(Rc::new(move |on_end| {
        asked.replace(Some(on_end));
        Box::new(Back(asked.clone()))
    }));
    let opened = cx.update(|cx| {
        open_window(WindowOptions::default(), cx, move |window, cx| {
            cx.new(|cx| Main::new(steno, Page::Home, window, cx))
        })
    });
    cx.run_until_parked();
    let (window, main) = futures::executor::block_on(opened).expect("a window");
    Screen { hands: Hands(window), main, state, waits }
}

impl std::ops::Deref for Screen {
    type Target = Hands;

    fn deref(&self) -> &Hands {
        &self.hands
    }
}

impl Screen {
    fn state(&self, cx: &TestAppContext) -> State {
        cx.read(|cx| self.state.read(cx).clone())
    }
}

#[gpui_kit::test]
fn every_control_has_a_name_and_takes_the_keyboard(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    for (page, is_new) in Page::ALL.into_iter().flat_map(|page| [(page, false), (page, true)]) {
        cx.update(|cx| {
            shown.state.update(cx, |state, _| {
                *state = if is_new { demo::first_start() } else { demo::state() };
                state.apply(Action::Set(Switch::Agents, !is_new));
            })
        });
        shown.step(cx, |window, cx| {
            shown.main.update(cx, |main, cx| {
                main.go(page, window, cx);
                if page == Page::Models {
                    main.search.update(cx, |search, cx| search.set_value("cohere", window, cx));
                }
            })
        });
        let controls: Vec<_> = shown.elements(cx).into_iter().filter(is_control).collect();
        for control in &controls {
            assert!(control.label().is_some_and(|name| !name.is_empty()), "{page:?}: no name on {:?}", control.path());
        }
        let mut reached = BTreeSet::new();
        for _ in 0..controls.len() + 4 {
            shown.press("tab", cx);
            reached.extend(
                shown
                    .elements(cx)
                    .iter()
                    .filter(|element| has_focus(element))
                    .map(|element| format!("{:?}", element.path())),
            );
        }
        for control in controls.iter().filter(|control| control.disabled() != Some(true)) {
            // A segmented control is one stop, and the arrow keys move inside it.
            let name = control.label().unwrap_or_default();
            let is_segment = control.role() == Some(Role::Tab) && control.selected() == Some(false);
            let is_in_sidebar = Page::ALL.iter().any(|page| name.starts_with(page.name()));
            let is_reached = reached.contains(&format!("{:?}", control.path()));
            // GPUI Kit's cross in a search field does what the Delete key does.
            let is_cross = name == "Clear";
            assert!(is_reached || is_cross || is_segment && !is_in_sidebar, "{page:?}: Tab never reaches {name}");
        }
    }
}

#[gpui_kit::test]
fn words_can_be_added_edited_and_brought_back_by_keyboard(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    shown.tab_to("Words", cx);
    shown.press("enter", cx);

    shown.tab_to("Name or term", cx);
    shown.step(cx, |window, cx| window.input("Zwolle", cx));
    shown.press("enter", cx);
    assert!(shown.state(cx).dictionary.contains("Zwolle"));

    shown.tab_to("Delete Zwolle", cx);
    shown.press("space", cx);
    assert!(!shown.state(cx).dictionary.contains("Zwolle"));
    shown.tab_to("Undo", cx);
    shown.press("enter", cx);
    assert!(shown.state(cx).dictionary.contains("Zwolle"));

    shown.tab_to("Edit text aisle", cx);
    shown.press("enter", cx);
    shown.press("cmd-a", cx);
    shown.step(cx, |window, cx| window.input("Textiles", cx));
    shown.press("enter", cx);
    let corrections = shown.state(cx).pairs[&Pairs::Corrections].clone();
    assert_eq!(corrections["text aisle"], "Textiles");
    assert_eq!(corrections.len(), 2);

    shown.tab_to("Settings", cx);
    shown.press("enter", cx);
    shown.tab_to("Launch automatically at login", cx);
    shown.press("space", cx);
    assert!(!shown.state(cx).is_on(Switch::LaunchAtLogin));
}

impl Screen {
    /// Presses this while the row waits.
    fn choose(&self, recorded: Recorded, cx: &mut TestAppContext) {
        let answer = self.waits.take().expect("it waits");
        answer(recorded);
        cx.run_until_parked();
        assert!(self.waits.borrow().is_none());
    }

    /// The second line of that row, which VoiceOver reads when it changes.
    fn detail(&self, cx: &mut TestAppContext) -> String {
        cx.read(|cx| self.main.read(cx).talk_key.read(cx).detail(cx))
    }
}

#[gpui_kit::test]
fn any_key_to_talk_is_chosen_with_the_keyboard_alone(cx: &mut TestAppContext) {
    const USUAL: &str = "Press it twice to talk without holding it";
    let shown = screen(demo::state(), cx);
    shown.tab_to("Settings", cx);
    shown.press("enter", cx);
    shown.tab_to("Hold to talk: 🌐 (Fn)", cx);
    assert_eq!(shown.detail(cx), USUAL);
    shown.press("space", cx);
    assert_eq!(focused(&shown, cx), "Hold to talk: Press a Key…");
    assert_eq!(shown.detail(cx), "Any key, keys together or an extra mouse button. Escape keeps 🌐.");
    let right_command: HoldKey = "right-meta".parse().unwrap();
    shown.choose(Some(Ok(right_command)), cx);
    assert_eq!(shown.state(cx).talk_key, right_command);
    assert_eq!(focused(&shown, cx), "Hold to talk: Right ⌘");

    let option_space = "alt+Space".parse().unwrap();
    for (recorded, says) in [
        (Some(Err(WrongKey::Taken(option_space, Owner::AnotherApp))), "Another app uses ⌥Space"),
        (Some(Err(WrongKey::NeedsModifier("KeyA".parse().unwrap()))), "A needs ⌃, ⌥, ⌘ or 🌐 with it"),
        (Some(Err(WrongKey::CapsLock)), "macOS doesn't say when Caps Lock is let go"),
        (None, USUAL),
    ] {
        shown.press("space", cx);
        shown.choose(recorded, cx);
        assert_eq!(shown.detail(cx), says);
        assert_eq!(shown.state(cx).talk_key, right_command, "the old one stays");
    }

    shown.tab_to("Hold to talk: Use 🌐", cx);
    shown.press("enter", cx);
    assert_eq!(shown.state(cx).talk_key, HoldKey::GLOBE);
    assert_eq!(focused(&shown, cx), "Hold to talk: 🌐 (Fn)");
}

#[gpui_kit::test]
fn whoever_leaves_chooses_no_key(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    let wait = |cx: &mut TestAppContext| {
        shown.step(cx, |window, cx| {
            window.activate_window();
            shown.main.update(cx, |main, cx| main.go(Page::Settings, window, cx));
        });
        shown.tab_to("Hold to talk: 🌐 (Fn)", cx);
        shown.press("space", cx);
        assert!(shown.waits.borrow().is_some());
    };
    type Leave = fn(&Screen, &mut TestAppContext);
    let leaves: [(&str, Leave); 3] = [
        ("the button", |shown, cx| shown.press("space", cx)),
        ("another page", |shown, cx| {
            shown.step(cx, |window, cx| shown.main.update(cx, |main, cx| main.go(Page::Home, window, cx)))
        }),
        ("another app", |shown, cx| gpui_kit::VisualTestContext::from_window(shown.hands.0, cx).deactivate_window()),
    ];
    for (how, leave) in leaves {
        wait(cx);
        leave(&shown, cx);
        cx.run_until_parked();
        assert!(shown.waits.borrow().is_none(), "{how}");
        assert_eq!(shown.state(cx).talk_key, HoldKey::GLOBE);
    }
    wait(cx);
    let Screen { hands, main, waits, .. } = shown;
    drop(main);
    hands.0.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    assert!(waits.borrow().is_none(), "the window is gone");
}

#[gpui_kit::test]
fn agents_come_in_with_a_command_that_the_owner_copies(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    shown.tab_to("Settings", cx);
    shown.press("enter", cx);
    let has_copy = |cx: &mut TestAppContext| {
        shown.elements(cx).iter().any(|element| element.label() == Some("Copy the command for Codex"))
    };
    assert!(!has_copy(cx));
    shown.tab_to("Let my agents read Calls, add documents and draw on whiteboards", cx);
    shown.press("space", cx);
    let key = shown.state(cx).agent_key.unwrap();
    for (name, begins) in [("Claude Code", "claude mcp remove -s user steno"), ("Codex", "codex mcp add steno")] {
        shown.tab_to(&format!("Copy the command for {name}"), cx);
        shown.press("enter", cx);
        // The clipboard of the test, and not that of this Mac.
        let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap();
        assert!(copied.starts_with(begins) && copied.contains(&format!("STENO_KEY={key} ")), "{copied}");
        assert!(copied.ends_with("/steno-mcp'"), "{copied}");
    }
    shown.tab_to("Replace Key", cx);
    shown.press("enter", cx);
    assert_ne!(shown.state(cx).agent_key.unwrap(), key);
}

/// Types in the search field of Home, from the sidebar.
fn search(shown: &Screen, words: &str, cx: &mut TestAppContext) {
    shown.tab_to("Search what you said", cx);
    shown.step(cx, |window, cx| window.input(words, cx));
    shown.step(cx, |_, _| {});
}

fn focused(shown: &Screen, cx: &mut TestAppContext) -> String {
    let all = shown.elements(cx);
    all.iter().filter(|it| has_focus(it)).find_map(|it| it.label().map(str::to_owned)).unwrap_or_default()
}

#[gpui_kit::test]
fn a_search_is_used_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    cx.update(|cx| {
        let steno = shown.main.read(cx).steno.clone();
        cx.set_global(Running { steno, window: None, calls: HashMap::new() });
    });
    search(&shown, "sun", cx);
    // From the newest to the oldest: two turns, and a line of the Notes.
    shown.press("down", cx);
    let first = focused(&shown, cx);
    assert!(first.starts_with("Garden plans, ") && first.contains("Speaker 2, Okay, then I'll keep track"), "{first}");
    ["down", "down"].into_iter().for_each(|key| shown.press(key, cx));
    assert!(focused(&shown, cx).contains("Notes, Keep track of the sun in the corner"), "{}", focused(&shown, cx));
    ["up", "up", "up"].into_iter().for_each(|key| shown.press(key, cx));
    assert_eq!(focused(&shown, cx), "Search what you said");
    // Enter opens the Call at that moment.
    ["down", "enter"].into_iter().for_each(|key| shown.press(key, cx));
    cx.run_until_parked();
    let selected = cx.update(|cx| {
        let open = cx.global::<Running>().calls.values().next().expect("the Call is open");
        let (_, call) = open.window.clone().expect("a window");
        let transcript = call.read(cx).transcript.clone();
        transcript.read(cx).selected_text(cx)
    });
    assert_eq!(selected, "Okay, then I'll keep track of the sun there every weekend and write it down.");
}

#[gpui_kit::test]
fn a_text_that_was_found_opens_and_can_be_copied(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    search(&shown, "date", cx);
    shown.press("down", cx);
    // The words are at the end of a long text, so that is what shows.
    let row = focused(&shown, cx);
    assert!(row.contains("TextEdit, …") && row.contains("Only then does she notice the date."), "{row}");
    shown.press("enter", cx);
    assert!(focused(&shown, cx).contains("TextEdit, Chapter two starts"), "the whole text");
    shown.press("tab", cx);
    assert!(focused(&shown, cx).starts_with("Copy text, "), "{}", focused(&shown, cx));
    search(&shown, "zebra", cx);
    assert!(shown.elements(cx).iter().all(|it| !it.label().is_some_and(|label| label.contains("TextEdit"))));
}

#[gpui_kit::test]
fn the_page_scrolls_along_with_the_keyboard(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    search(&shown, "th", cx);
    let height = shown.step(cx, |window, _| window.viewport_size().height);
    let count = cx.read(|cx| shown.main.read(cx).found.len());
    for key in std::iter::repeat_n("down", count).chain(std::iter::repeat_n("up", count - 1)) {
        shown.press(key, cx);
        shown.step(cx, |_, _| {});
        let all = shown.elements(cx);
        let row = all.iter().find(|it| has_focus(it)).expect("a row").bounds();
        assert!(row.top() >= px(0.) && row.bottom() <= height, "{row:?} of {count}");
    }
    assert!(count > 12, "more than fit: {count}");
}

#[gpui_kit::test]
fn an_older_answer_never_replaces_a_newer_one(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    let count = |cx: &TestAppContext| cx.read(|cx| shown.main.read(cx).found.len());
    search(&shown, "pond", cx);
    let ponds = count(cx);
    assert!(ponds > 0);
    // Two letters come before the first answer, so only the second one counts.
    shown.hands.0.update(cx, |_, window, cx| window.input("x", cx)).unwrap();
    cx.update(|cx| shown.main.read(cx).steno.search.begin());
    cx.run_until_parked();
    assert_eq!(count(cx), ponds, "what was found before stays until then");
    // The field is empty again, so Home is what it was.
    ["cmd-a", "backspace"].into_iter().for_each(|key| shown.press(key, cx));
    assert_eq!(count(cx), 0);
    assert!(shown.elements(cx).iter().any(|it| it.label().is_some_and(|label| label.starts_with("Open Garden plans"))));
}

/// How long the window is busy with one letter, with 200 Calls of an hour on Home and as many results. A frame has 8 ms on a fast
/// screen. Run it with `--ignored --nocapture`.
#[gpui_kit::test]
#[ignore = "a measurement"]
fn a_letter_in_a_search_through_a_year(cx: &mut TestAppContext) {
    let mut state = demo::state();
    let call = state.history.iter().find(|entry| matches!(entry.kind, Kind::Call { .. })).expect("a Call").clone();
    let text = "Noor: If we put the beds along the wall, we keep the path free.\n".repeat(900);
    let year = (0..200).map(|id| Entry { id, raw: text.clone(), cleaned: Some(text.clone()), ..call.clone() });
    state.history = Arc::new(year.collect());
    let shown = screen(state, cx);
    let mut times = Vec::new();
    shown.tab_to("Search what you said", cx);
    for letter in ["w", "e", " ", "k", "e", "e", "p", " ", "t"] {
        let began = Instant::now();
        shown.hands.0.update(cx, |_, window, cx| window.input(letter, cx)).unwrap();
        times.push(began.elapsed());
        cx.run_until_parked();
    }
    println!("{} results: {times:.1?}", cx.read(|cx| shown.main.read(cx).found.len()));
}

#[gpui_kit::test]
fn a_cloud_model_is_added_chosen_and_removed(cx: &mut TestAppContext) {
    const KEY: &str = "sk-made-up-0123";
    let shown = screen(demo::state(), cx);
    shown.tab_to("Settings", cx);
    shown.press("enter", cx);
    let has = |label: &str, cx: &mut TestAppContext| shown.elements(cx).iter().any(|it| it.label() == Some(label));
    assert!(!has("Make Notes with: A Model on This Mac", cx), "there is nothing to choose yet");
    shown.tab_to("Other Address", cx);
    shown.press("enter", cx);
    // A key never goes over a line where somebody can listen, nor into the address, which is kept and shown.
    for (address, is_saved) in [
        ("http://example.com/v1", false),
        ("https://me:key@example.com/v1", false),
        ("https://example.com/v1?key=key", false),
        ("https://example.com/v1/", true),
    ] {
        for (field, text) in [("Address", address), ("Name of the model", "big"), ("Key", KEY)] {
            shown.tab_to(field, cx);
            shown.press("cmd-a", cx);
            shown.step(cx, |window, cx| window.input(text, cx));
        }
        shown.press("enter", cx);
        assert_eq!(shown.state(cx).cloud.is_some(), is_saved, "{address}");
    }
    let cloud = shown.state(cx).cloud.unwrap();
    assert_eq!(
        (cloud.address.as_deref(), cloud.name().as_str()),
        (Some("https://example.com/v1"), "big at example.com")
    );
    // Nobody can read the key here any more, also not when the fields come back.
    let holds_key = |cx: &TestAppContext| {
        cx.read(|cx| shown.main.read(cx).cloud.fields().iter().any(|field| field.read(cx).value().contains(KEY)))
    };
    assert!(!holds_key(cx) && !format!("{:?}", shown.elements(cx)).contains(KEY));

    // Drafts and Notes can have it now, and only when the owner says so.
    assert_eq!((shown.state(cx).drafts, shown.state(cx).has_cloud_notes), (Some(Service::ClaudeCode), false));
    assert!(has("Make Notes with: A Model on This Mac", cx));
    cx.update(|cx| {
        let steno = shown.main.read(cx).steno.clone();
        steno.send(Action::SetDrafts(Some(Service::Cloud)), cx);
        steno.send(Action::SetCloudNotes(true), cx);
    });
    assert!(has("Write drafts with: big at example.com", cx) && has("Make Notes with: big at example.com", cx));
    shown.tab_to("Remove the cloud model and its key", cx);
    shown.press("enter", cx);
    let state = shown.state(cx);
    assert_eq!((state.cloud, state.drafts, state.has_cloud_notes), (None, None, false));
    assert!(has("Write drafts with: Nothing", cx) && !holds_key(cx));
}

#[gpui_kit::test]
fn writing_from_stenotab_is_one_button_and_only_there_with_stenotab(cx: &mut TestAppContext) {
    let name = "Bring over your writing from StenoTab";
    let has_offer = |shown: &Screen, cx: &mut TestAppContext| {
        shown.elements(cx).iter().any(|element| element.label().is_some_and(|label| label.contains("StenoTab")))
    };
    let shown = screen(demo::state(), cx);
    shown.tab_to("Setup", cx);
    shown.press("enter", cx);
    assert!(!has_offer(&shown, cx));
    cx.update(|cx| {
        shown.state.update(cx, |state, cx| {
            state.old_writing = Some(OldWriting::Waits(2));
            cx.notify();
        })
    });
    shown.tab_to(name, cx);
    shown.press("space", cx);
    assert_eq!(shown.state(cx).old_writing, Some(OldWriting::Running));
    let button = shown.elements(cx).into_iter().find(|element| element.label() == Some(name));
    assert_eq!(button.unwrap().disabled(), Some(true));
}

#[gpui_kit::test]
fn a_word_that_tab_learned_is_found_removed_and_brought_back_by_keyboard(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    shown.tab_to("Privacy", cx);
    shown.press("enter", cx);
    let has = |shown: &Screen, name: &str, cx: &mut TestAppContext| {
        shown.elements(cx).iter().any(|element| element.label() == Some(name))
    };
    assert!(!has(&shown, "Delete Noor", cx), "they are private until the owner asks");
    shown.tab_to("Show the words that Tab learned", cx);
    shown.press("space", cx);
    assert!(has(&shown, "Delete Noor", cx) && has(&shown, "Delete greenhouse", cx));
    shown.tab_to("Search words", cx);
    shown.step(cx, |window, cx| window.input("noo", cx));
    assert!(!has(&shown, "Delete greenhouse", cx));
    shown.tab_to("Delete Noor", cx);
    shown.press("space", cx);
    assert!(!has(&shown, "Delete Noor", cx));
    shown.tab_to("Undo", cx);
    shown.press("enter", cx);
    assert!(has(&shown, "Delete Noor", cx));
    shown.tab_to("Hide the words that Tab learned", cx);
    shown.press("space", cx);
    assert!(!has(&shown, "Delete Noor", cx));
}

#[gpui_kit::test]
fn another_model_is_downloaded_used_and_deleted_by_keyboard(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    shown.step(cx, |window, cx| {
        shown.main.update(cx, |main, cx| {
            main.go(Page::Models, window, cx);
            main.open_job(Job::Tab, cx);
        })
    });
    let has = |shown: &Screen, name: &str, cx: &mut TestAppContext| {
        shown.elements(cx).iter().any(|element| element.label() == Some(name))
    };
    let (old, new) = ("Qwen3 1.7B Base", "Qwen3.5 0.8B Base");
    let used = |shown: &Screen, cx: &TestAppContext| shown.state(cx).ready(Job::Tab).unwrap().model();
    shown.tab_to(&format!("Download {new}"), cx);
    shown.press("space", cx);
    assert!(has(&shown, &format!("Stop downloading {new}"), cx));
    assert_eq!(used(&shown, cx), old, "it still does the job");
    let package = shown.state(cx).next[&Job::Tab];
    cx.update(|cx| {
        shown.state.update(cx, |state, cx| {
            state.arrived(package);
            cx.notify();
        })
    });
    assert_eq!(used(&shown, cx), new);
    assert!(!has(&shown, &format!("Delete {new}"), cx), "Tab needs it");

    shown.tab_to(&format!("Use {old}"), cx);
    shown.press("space", cx);
    assert_eq!(used(&shown, cx), old);
    shown.tab_to(&format!("Delete {new}"), cx);
    shown.press("space", cx);
    assert!(has(&shown, &format!("Download {new}"), cx));
}
