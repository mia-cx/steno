//! The menu bar item. Every line says how things are now, and a check mark means that a Mode is on.
use crate::{
    call_window::running,
    calls::Wish,
    state::{Action, AppSwitch, CallApp, Mode, State, Switch},
};
use futures::channel::mpsc::UnboundedSender;
use std::sync::Arc;
use steno_core::call::MutedBy;
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{
        CheckMenuItem, Menu, MenuEvent, PredefinedMenuItem, Submenu,
        accelerator::{Accelerator, Code, Modifiers},
    },
};

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Mode(Mode),
    /// Starts a Call with this app at once, because it is in a call.
    StartWith(CallApp),
    /// Starts a Call with an app, or with only the microphone. These have a menu of their own.
    Start(Option<CallApp>),
    OpenCall,
    Mute,
    EndCall,
    App,
    Permission,
    Open,
    Settings,
    Quit,
}

#[derive(Debug, PartialEq)]
pub struct Shown {
    pub text: String,
    pub enabled: bool,
    pub checked: bool,
}

/// The lines that there are now, with a line between the groups.
fn groups(state: &State) -> Vec<Vec<Line>> {
    let mut modes = vec![Line::Mode(Mode::Talk), Line::Mode(Mode::Call), Line::Mode(Mode::Tab)];
    let mut second = Vec::new();
    let has = |mode| !state.later.contains(&mode);
    if let Some(call) = &state.call {
        // Turning Call off by accident would end a recording, so that takes End Call.
        modes.retain(|line| *line != Line::Mode(Mode::Call));
        second.push(Line::OpenCall);
        second.extend(call.offers_mute.then_some(Line::Mute));
        second.push(Line::EndCall);
    } else if has(Mode::Call) && state.is_on(Switch::Mode(Mode::Call)) {
        second.extend(state.call_apps.first().filter(|app| app.is_in_call).cloned().map(Line::StartWith));
        second.extend(state.call_apps.iter().cloned().map(|app| Line::Start(Some(app))));
        second.push(Line::Start(None));
    }
    second.extend(has(Mode::Tab).then_some(Line::App));
    vec![modes, second, vec![Line::Permission], vec![Line::Open, Line::Settings, Line::Quit]]
}

impl Line {
    pub fn shown(&self, state: &State) -> Shown {
        let line = |text: String, enabled| Shown { text, enabled, checked: false };
        match self {
            Self::Mode(mode) => Shown {
                text: format!("{}: {}", mode.name(), state.status(*mode)),
                enabled: !state.later.contains(mode),
                checked: state.is_on(Switch::Mode(*mode)),
            },
            Self::StartWith(app) => line(format!("Start Call with {}", app.name), true),
            Self::Start(Some(app)) => line(app.name.clone(), true),
            Self::Start(None) => line("Only the Microphone".into(), true),
            Self::OpenCall => line("Open Call".into(), true),
            Self::Mute => Shown { checked: is_muted(state), ..line("Mute in Call".into(), true) },
            Self::EndCall => line("End Call".into(), true),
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

    /// What choosing a line asks for. `None` for the lines that open a window or quit.
    pub fn action(&self, state: &State) -> Option<Action> {
        match self {
            Self::Mode(mode) => Some(Action::Set(Switch::Mode(*mode), !state.is_on(Switch::Mode(*mode)))),
            Self::StartWith(app) => Some(start(Some(app))),
            Self::Start(app) => Some(start(app.as_ref())),
            Self::OpenCall => Some(Action::Call(Wish::Open(state.call.as_ref()?.id))),
            Self::Mute => Some(Action::Call(Wish::Mute(!is_muted(state)))),
            Self::EndCall => Some(Action::Call(Wish::Stop)),
            Self::App => {
                let app = state.app(state.front.as_ref()?)?;
                Some(Action::SetApp(app.id.clone(), AppSwitch::Suggest, !state.app_does(app, AppSwitch::Suggest)))
            }
            _ => None,
        }
    }
}

fn is_muted(state: &State) -> bool {
    state.call.as_ref().is_some_and(|call| call.muted_by == Some(MutedBy::Steno))
}

pub fn start(app: Option<&CallApp>) -> Action {
    Action::Call(Wish::Start(app.map(|app| (app.id.clone(), app.name.clone()))))
}

pub struct StenoMenu {
    lines: Vec<Vec<Line>>,
    items: Vec<(Line, CheckMenuItem)>,
    tray: TrayIcon,
    send: UnboundedSender<Line>,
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
        let tray = TrayIconBuilder::new().with_icon_templated(icon()).with_tooltip("Steno");
        let tray = tray.build().expect("menu bar item");
        let mut menu = Self { lines: Vec::new(), items: Vec::new(), tray, send };
        menu.refresh(state);
        menu
    }

    /// Says how things are now. The menu is only made anew when it gets other lines.
    pub fn refresh(&mut self, state: &State) {
        let lines = groups(state);
        if lines != self.lines {
            self.lines = lines;
            self.build();
        }
        for (line, item) in &self.items {
            let shown = line.shown(state);
            // The menu library drops a single `&`, which Windows uses to mark a letter.
            item.set_text(shown.text.replace('&', "&&"));
            item.set_enabled(shown.enabled);
            item.set_checked(shown.checked);
        }
        self.show_time(state);
    }

    /// How long the Call takes, beside the icon.
    pub fn show_time(&self, state: &State) {
        let time = state.call.as_ref().map(|call| {
            let time = running(call.started_at.elapsed().unwrap_or_default());
            if call.muted_by.is_some() { format!("Muted {time}") } else { time }
        });
        self.tray.set_title(time);
    }

    fn build(&mut self) {
        let all: Vec<Line> = self.lines.concat();
        let send = self.send.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if let Some(line) = event.id.0.parse().ok().and_then(|index: usize| all.get(index)) {
                let _ = send.unbounded_send(line.clone());
            }
        })));
        let (menu, start) = (Menu::new(), Submenu::new("Start Call", true));
        let has_likely = self.lines.concat().iter().any(|line| matches!(line, Line::StartWith(_)));
        start.set_text(if has_likely { "Start Other Call" } else { "Start Call" });
        self.items.clear();
        let mut index = 0;
        for group in self.lines.iter().filter(|group| !group.is_empty()) {
            if index > 0 {
                menu.append(&PredefinedMenuItem::separator()).expect("a line");
            }
            for line in group {
                let key = match line {
                    Line::Settings => Some(Code::Comma),
                    Line::Quit => Some(Code::KeyQ),
                    _ => None,
                };
                let key = key.map(|key| Accelerator::new(Modifiers::META, key));
                let item = CheckMenuItem::with_id(index.to_string(), "", true, false, key);
                if matches!(line, Line::Start(_)) {
                    if start.items().is_empty() {
                        menu.append(&start).expect("a menu in the menu");
                    } else if *line == Line::Start(None) {
                        start.append(&PredefinedMenuItem::separator()).expect("a line");
                    }
                    start.append(&item).expect("a menu item");
                } else {
                    menu.append(&item).expect("a menu item");
                }
                self.items.push((line.clone(), item));
                index += 1;
            }
        }
        self.tray.set_menu(Some(Box::new(menu)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{demo, state::Permission};

    fn texts(state: &State) -> Vec<String> {
        groups(state).concat().iter().map(|line| line.shown(state).text).collect()
    }

    fn choose(state: &mut State, text: &str) {
        let lines = groups(state).concat();
        let line = lines.iter().find(|line| line.shown(state).text == text).expect("a line");
        state.apply(line.action(state).unwrap());
    }

    #[test]
    fn every_line_says_what_is_true_now() {
        let mut state = demo::state();
        let start = [
            "Talk: Ready, Hold ⌥Space",
            "Call: Not Recording",
            "Tab: Ready",
            "Start Call with Teams",
            "Teams",
            "Safari",
            "Only the Microphone",
            "Turn Off Tab in Mail",
            "Permissions Granted",
        ];
        assert_eq!(texts(&state)[..9], start);
        choose(&mut state, start[0]);
        choose(&mut state, start[7]);
        state.granted.remove(&Permission::Apps);
        state.call = Some(demo::call_now());
        let after = [
            "Talk: Turned Off",
            "Tab: Needs Permission",
            "Open Call",
            "Mute in Call",
            "End Call",
            "Turn On Tab in Mail",
            "Fix Missing Permission…",
        ];
        assert_eq!(texts(&state)[..7], after);
        // A Mode that is off starts nothing.
        state.call = None;
        state.apply(Action::Set(Switch::Mode(Mode::Call), false));
        assert!(!texts(&state).contains(&"Start Call with Teams".into()));
    }

    #[test]
    fn choosing_a_line_twice_changes_nothing() {
        let before = demo::state();
        for line in groups(&before).concat() {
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
