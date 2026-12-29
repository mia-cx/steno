//! Uses the whole window without a mouse, and checks that every control has a name.
use super::{Main, Page};
use crate::{
    demo, look,
    state::{Action, Pairs, Shown, State, Steno, Switch},
};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Entity, Role, TestAppContext, Window, WindowOptions, open_window,
    test::{ElementSnapshot, TestQueryExt, TestWindowExt},
};
use std::collections::BTreeSet;

struct Screen {
    window: AnyWindowHandle,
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
    Screen { window, main, state }
}

impl Screen {
    /// Does one thing and lets the app answer, as between two key presses.
    fn step<T>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        let result = cx.update_window(self.window, |_, window, cx| act(window, cx)).unwrap();
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
        result
    }

    fn press(&self, key: &str, cx: &mut TestAppContext) {
        self.step(cx, |window, cx| window.press(key, cx));
    }

    fn elements(&self, cx: &mut TestAppContext) -> Vec<ElementSnapshot> {
        self.step(cx, |window, _| window.elements())
    }

    /// Goes to a control the way the keyboard does.
    fn tab_to(&self, name: &str, cx: &mut TestAppContext) {
        for _ in 0..60 {
            if self.elements(cx).iter().any(|element| element.label() == Some(name) && has_focus(element)) {
                return;
            }
            self.press("tab", cx);
        }
        panic!("Tab never reaches {name}");
    }

    fn state(&self, cx: &TestAppContext) -> State {
        cx.read(|cx| self.state.read(cx).clone())
    }
}

fn has_focus(element: &ElementSnapshot) -> bool {
    element.try_focused() == Ok(Some(true))
}

fn is_control(element: &ElementSnapshot) -> bool {
    matches!(
        element.role(),
        Some(
            Role::Button | Role::Switch | Role::Tab | Role::TextInput | Role::SearchInput | Role::Link | Role::CheckBox
        )
    )
}

#[gpui_kit::test]
fn every_control_has_a_name_and_takes_the_keyboard(cx: &mut TestAppContext) {
    let shown = screen(demo::state(), cx);
    for (page, is_new) in Page::ALL.into_iter().flat_map(|page| [(page, false), (page, true)]) {
        cx.update(|cx| {
            shown.state.update(cx, |state, _| *state = if is_new { demo::first_start() } else { demo::state() })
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
