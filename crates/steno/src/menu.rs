//! The menu bar item. Every line says how things are now, and a check mark means that a Mode is on.
use crate::state::{Action, AppSwitch, Mode, State, Switch};
use futures::channel::mpsc::UnboundedSender;
use std::sync::Arc;
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{
        CheckMenuItem, Menu, MenuEvent, PredefinedMenuItem,
        accelerator::{Accelerator, Code, Modifiers},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Mode(Mode),
    Call,
    App,
    Permission,
    Open,
    Settings,
    Quit,
}

const GROUPS: [&[Line]; 4] = [
    &[Line::Mode(Mode::Talk), Line::Mode(Mode::Call), Line::Mode(Mode::Tab)],
    &[Line::Call, Line::App],
    &[Line::Permission],
    &[Line::Open, Line::Settings, Line::Quit],
];

#[derive(Debug, PartialEq)]
pub struct Shown {
    pub text: String,
    pub enabled: bool,
    pub checked: bool,
}

impl Line {
    fn all() -> impl Iterator<Item = Self> {
        GROUPS.into_iter().flatten().copied()
    }

    pub fn shown(self, state: &State) -> Shown {
        let line = |text: String, enabled| Shown { text, enabled, checked: false };
        match self {
            // Turning Call off by accident would end a recording, so that takes End Call first.
            Self::Mode(mode) => Shown {
                text: format!("{}: {}", mode.name(), state.status(mode)),
                enabled: !(state.later.contains(&mode) || mode == Mode::Call && state.in_call()),
                checked: state.is_on(Switch::Mode(mode)),
            },
            Self::Call if state.in_call() => line("End Call".into(), true),
            Self::Call => line("Start Call".into(), state.status(Mode::Call) == "Not Recording"),
            Self::App => match state.front.as_ref().and_then(|id| state.app(id)) {
                Some(app) if state.app_does(app, AppSwitch::Suggest) => {
                    line(format!("Turn Off Tab in {}", app.name), true)
                }
                Some(app) => line(format!("Turn On Tab in {}", app.name), true),
                None => line("No App in Front".into(), false),
            },
            Self::Permission if state.lacks_permission() => line("Fix Missing Permission…".into(), true),
            Self::Permission => line("Permissions Granted".into(), false),
            Self::Open => line("Open Steno".into(), true),
            Self::Settings => line("Settings…".into(), true),
            Self::Quit => line("Quit Steno".into(), true),
        }
    }

    /// Whether this version has what the line is for.
    fn is_here(self, state: &State) -> bool {
        match self {
            Self::Call => !state.later.contains(&Mode::Call),
            Self::App => !state.later.contains(&Mode::Tab),
            _ => true,
        }
    }

    /// What choosing a line asks for. `None` for the lines that open a window or quit.
    pub fn action(self, state: &State) -> Option<Action> {
        match self {
            Self::Mode(mode) => Some(Action::Set(Switch::Mode(mode), !state.is_on(Switch::Mode(mode)))),
            Self::Call => Some(if state.in_call() { Action::EndCall } else { Action::StartCall }),
            Self::App => {
                let app = state.app(state.front.as_ref()?)?;
                Some(Action::SetApp(app.id.clone(), AppSwitch::Suggest, !state.app_does(app, AppSwitch::Suggest)))
            }
            _ => None,
        }
    }
}

pub struct StenoMenu {
    items: Vec<(Line, CheckMenuItem)>,
    _tray: TrayIcon,
}

/// Three lines of text, the last one shorter.
fn icon() -> Icon {
    const SIDE: usize = 36;
    let pixels = (0..SIDE * SIDE).flat_map(|i| {
        let (x, y) = (i % SIDE, i / SIDE);
        let line = [8, 16, 24].iter().any(|top| (*top..top + 4).contains(&y))
            && (6..if y < 24 { 30 } else { 20 }).contains(&x);
        [0, 0, 0, if line { 255 } else { 0 }]
    });
    Icon::from_rgba(pixels.collect(), SIDE as u32, SIDE as u32).expect("square icon")
}

impl StenoMenu {
    pub fn new(state: &State, send: UnboundedSender<Line>) -> Self {
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if let Some(line) = event.id.0.parse().ok().and_then(|index| Line::all().nth(index)) {
                let _ = send.unbounded_send(line);
            }
        })));
        let menu = Menu::new();
        let mut items = vec![];
        let mut lines = Line::all().enumerate();
        for group in GROUPS {
            let group: Vec<_> = lines.by_ref().take(group.len()).filter(|(_, line)| line.is_here(state)).collect();
            if !items.is_empty() && !group.is_empty() {
                menu.append(&PredefinedMenuItem::separator()).expect("a line");
            }
            for (index, line) in group {
                let key = match line {
                    Line::Settings => Some(Code::Comma),
                    Line::Quit => Some(Code::KeyQ),
                    _ => None,
                };
                let key = key.map(|key| Accelerator::new(Modifiers::META, key));
                let item = CheckMenuItem::with_id(index.to_string(), "", true, false, key);
                menu.append(&item).expect("a menu item");
                items.push((line, item));
            }
        }
        let tray = TrayIconBuilder::new().with_icon_templated(icon()).with_tooltip("Steno").with_menu(Box::new(menu));
        let menu = Self { items, _tray: tray.build().expect("menu bar item") };
        menu.refresh(state);
        menu
    }

    pub fn refresh(&self, state: &State) {
        for (line, item) in &self.items {
            let shown = line.shown(state);
            // The menu library drops a single `&`, which Windows uses to mark a letter.
            item.set_text(shown.text.replace('&', "&&"));
            item.set_enabled(shown.enabled);
            item.set_checked(shown.checked);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{demo, state::Permission};

    fn texts(state: &State) -> Vec<String> {
        Line::all().map(|line| line.shown(state).text).collect()
    }

    #[test]
    fn every_line_says_what_is_true_now() {
        let mut state = demo::state();
        let start = [
            "Talk: Ready, Hold ⌥Space",
            "Call: Not Recording",
            "Tab: Ready",
            "Start Call",
            "Turn Off Tab in Mail",
            "Permissions Granted",
        ];
        assert_eq!(texts(&state)[..6], start);
        for line in [Line::Mode(Mode::Talk), Line::Call, Line::App] {
            state.apply(line.action(&state).unwrap());
        }
        state.granted.remove(&Permission::Apps);
        let after = [
            "Talk: Turned Off",
            "Call: Recording",
            "Tab: Needs Permission",
            "End Call",
            "Turn On Tab in Mail",
            "Fix Missing Permission…",
        ];
        assert_eq!(texts(&state)[..6], after);
        assert!(!Line::Mode(Mode::Call).shown(&state).enabled);
    }

    #[test]
    fn choosing_a_line_twice_changes_nothing() {
        let before = demo::state();
        for line in Line::all() {
            let mut state = before.clone();
            for _ in 0..2 {
                if let Some(action) = line.action(&state) {
                    state.apply(action);
                }
            }
            assert_eq!(texts(&state), texts(&before), "{line:?}");
        }
    }
}
