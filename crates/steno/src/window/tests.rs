//! Uses the whole window without a mouse, and checks that every control has a name.
use super::{Main, Page};
use crate::{
    demo, look,
    made_up::{Hands, has_focus, is_control},
    state::{Action, Pairs, Shown, State, Steno, Switch},
};
use gpui_kit::{App, AppContext, Entity, Role, TestAppContext, WindowOptions, open_window, test::TestWindowExt};
use std::collections::BTreeSet;

struct Screen {
    hands: Hands,
    main: Entity<Main>,
    state: Entity<State>,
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
        Steno::new(state.clone(), shown, move |action: Action, cx: &mut App| demo::answer(&answers, &bar, action, cx));
    let opened = cx.update(|cx| {
        open_window(WindowOptions::default(), cx, move |window, cx| {
            cx.new(|cx| Main::new(steno, Page::Home, window, cx))
        })
    });
    cx.run_until_parked();
    let (window, main) = futures::executor::block_on(opened).expect("a window");
    Screen { hands: Hands(window), main, state }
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
