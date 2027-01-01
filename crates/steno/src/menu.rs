//! The menu bar: one icon for everything, or one for each Mode that is on. Every line of a menu says how things are now, and
//! a check mark means that a Mode is on.
use crate::{
    call_window::running,
    calls::Wish,
    state::{Action, AppSwitch, CallApp, Mode, State, Switch},
};
use futures::channel::mpsc::UnboundedSender;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{
    NSAccessibility, NSCellImagePosition, NSFontWeightBold, NSImage, NSImageSymbolConfiguration, NSStatusBarButton,
};
use objc2_foundation::NSString;
use std::{collections::HashMap, sync::Arc};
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

/// The lines in the menu of an icon, with a line between the groups. The one for a Mode has only what belongs to it.
fn groups(icon: Option<Mode>, state: &State) -> Vec<Vec<Line>> {
    let mut modes = vec![Line::Mode(Mode::Talk), Line::Mode(Mode::Call), Line::Mode(Mode::Tab)];
    let mut second = Vec::new();
    let has = |mode| !state.later.contains(&mode);
    if let Some(call) = &state.call {
        // Turning Call off by accident would end a recording, so that takes End Call.
        modes.retain(|line| *line != Line::Mode(Mode::Call));
        second.push(Line::OpenCall);
        second.extend(call.offers_mute.then_some(Line::Mute));
        second.push(Line::EndCall);
    } else if state.can_start_call() {
        second.extend(state.call_apps.first().filter(|app| app.is_in_call).cloned().map(Line::StartWith));
        second.extend(state.call_apps.iter().cloned().map(|app| Line::Start(Some(app))));
        second.push(Line::Start(None));
    }
    second.extend(has(Mode::Tab).then_some(Line::App));
    let mut groups = vec![modes, second, vec![Line::Permission], vec![Line::Open, Line::Settings, Line::Quit]];
    if let Some(icon) = icon {
        groups.iter_mut().for_each(|group| group.retain(|line| line.belongs_to(icon, state)));
    }
    groups.retain(|group| !group.is_empty());
    groups
}

impl Line {
    fn belongs_to(&self, icon: Mode, state: &State) -> bool {
        match self {
            Self::Mode(mode) => *mode == icon,
            Self::StartWith(_) | Self::Start(_) | Self::OpenCall | Self::Mute | Self::EndCall => icon == Mode::Call,
            Self::App => icon == Mode::Tab,
            Self::Permission => state.mode_lacks_permission(icon),
            Self::Open | Self::Quit => true,
            Self::Settings => false,
        }
    }

    /// Tells it from every other line.
    fn id(&self) -> String {
        format!("{self:?}")
    }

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

/// The icons that there are now, from left to right. `None` is the one for all Modes.
fn icons(state: &State) -> Vec<Option<Mode>> {
    let is_there = |mode: &Mode| state.is_on(Switch::Mode(*mode)) && !state.later.contains(mode);
    // A Call that was turned off goes on until somebody ends it, and that is done here.
    let modes = Mode::ALL.into_iter().filter(|mode| is_there(mode) || *mode == Mode::Call && state.in_call());
    let modes: Vec<_> = modes.filter(|_| state.is_on(Switch::IconForEachMode)).map(Some).collect();
    // Without any icon, nobody could reach Steno.
    if modes.is_empty() { vec![None] } else { modes }
}

/// How long the Call takes, beside its icon.
fn time(mode: Option<Mode>, state: &State) -> Option<String> {
    let call = state.call.as_ref().filter(|_| mode.is_none_or(|mode| mode == Mode::Call))?;
    let time = running(call.started_at.elapsed().unwrap_or_default());
    Some(if call.muted_by.is_some() { format!("Muted {time}") } else { time })
}

/// What VoiceOver calls an icon, and what shows when the pointer rests on it.
fn name(mode: Option<Mode>, state: &State) -> String {
    mode.map_or("Steno".into(), |mode| format!("{}: {}", mode.name(), state.status(mode)))
}

/// For all Modes: three lines of text, the last one shorter.
fn lines() -> Icon {
    const SIDE: usize = 36;
    let pixels = (0..SIDE * SIDE).flat_map(|i| {
        let (x, y) = (i % SIDE, i / SIDE);
        let line = [8, 16, 24].iter().any(|top| (*top..top + 4).contains(&y))
            && (6..if y < 24 { 30 } else { 20 }).contains(&x);
        [0, 0, 0, if line { 255 } else { 0 }]
    });
    Icon::from_rgba(pixels.collect(), SIDE as u32, SIDE as u32).expect("square icon")
}

/// For one of them: the voice, a phone, and what stands on the Tab key. As heavy as the lines.
fn symbol(mode: Mode) -> Retained<NSImage> {
    let name = NSString::from_str(match mode {
        Mode::Talk => "waveform",
        Mode::Call => "phone",
        Mode::Tab => "arrow.right.to.line",
    });
    let style = NSImageSymbolConfiguration::configurationWithPointSize_weight(13., unsafe { NSFontWeightBold });
    let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None)
        .and_then(|image| image.imageWithSymbolConfiguration(&style))
        .expect("a symbol of macOS");
    symbol.setTemplate(true);
    symbol
}

/// One icon with its menu.
struct Item {
    mode: Option<Mode>,
    lines: Vec<Vec<Line>>,
    items: Vec<(Line, CheckMenuItem)>,
    tray: TrayIcon,
}

pub struct StenoMenu {
    icons: Vec<Item>,
    send: UnboundedSender<Line>,
}

impl StenoMenu {
    /// Nothing is in the menu bar before the first [`refresh`](Self::refresh).
    pub fn new(send: UnboundedSender<Line>) -> Self {
        Self { icons: Vec::new(), send }
    }

    /// Says how things are now.
    pub fn refresh(&mut self, state: &State) {
        let icons = icons(state);
        // macOS puts a new one to the left of the others.
        for mode in icons.iter().rev() {
            if !self.icons.iter().any(|item| item.mode == *mode) {
                self.icons.push(Item::new(*mode));
            }
        }
        self.icons.retain(|item| icons.contains(&item.mode));
        let mut is_new = false;
        self.icons.iter_mut().for_each(|item| is_new |= item.refresh(state));
        if is_new {
            self.listen();
        }
    }

    pub fn show_time(&self, state: &State) {
        self.icons.iter().for_each(|item| item.tray.set_title(time(item.mode, state)));
    }

    /// The same line does the same in every menu.
    fn listen(&self) {
        let lines = self.icons.iter().flat_map(|item| item.lines.concat());
        let lines: HashMap<String, Line> = lines.map(|line| (line.id(), line)).collect();
        let send = self.send.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if let Some(line) = lines.get(&event.id.0) {
                let _ = send.unbounded_send(line.clone());
            }
        })));
    }
}

impl Item {
    fn new(mode: Option<Mode>) -> Self {
        let tray = match mode {
            None => TrayIconBuilder::new().with_icon_templated(lines()),
            // It comes back where the owner dragged it.
            Some(mode) => TrayIconBuilder::new().with_autosave_name(mode.name()),
        };
        let item = Self { mode, lines: Vec::new(), items: Vec::new(), tray: tray.build().expect("menu bar item") };
        if let Some(mode) = mode {
            let button = item.button();
            button.setImage(Some(&symbol(mode)));
            button.setImagePosition(NSCellImagePosition::ImageLeft);
        }
        item
    }

    fn button(&self) -> Retained<NSStatusBarButton> {
        let mtm = MainThreadMarker::new().expect("the menu is made on the main thread");
        self.tray.ns_status_item().and_then(|item| item.button(mtm)).expect("a button in the menu bar")
    }

    /// The menu is only made anew when it gets other lines, and then this is true.
    fn refresh(&mut self, state: &State) -> bool {
        let lines = groups(self.mode, state);
        let is_new = lines != self.lines;
        if is_new {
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
        let name = name(self.mode, state);
        let button = self.button();
        button.setAccessibilityLabel(Some(&NSString::from_str(&name)));
        button.setAppearsDisabled(self.mode.is_some_and(|mode| !state.works(mode)));
        self.tray.set_tooltip(Some(name)).expect("text for an icon");
        self.tray.set_title(time(self.mode, state));
        is_new
    }

    fn build(&mut self) {
        let (menu, start) = (Menu::new(), Submenu::new("Start Call", true));
        let has_likely = self.lines.concat().iter().any(|line| matches!(line, Line::StartWith(_)));
        start.set_text(if has_likely { "Start Other Call" } else { "Start Call" });
        self.items.clear();
        for group in &self.lines {
            if !self.items.is_empty() {
                menu.append(&PredefinedMenuItem::separator()).expect("a line");
            }
            for line in group {
                let key = match line {
                    Line::Settings => Some(Code::Comma),
                    Line::Quit => Some(Code::KeyQ),
                    _ => None,
                };
                let key = key.map(|key| Accelerator::new(Modifiers::META, key));
                let item = CheckMenuItem::with_id(line.id(), "", true, false, key);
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
            }
        }
        self.tray.set_menu(Some(Box::new(menu)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        demo,
        state::{Now, Permission},
    };

    fn texts(state: &State) -> Vec<String> {
        groups(None, state).concat().iter().map(|line| line.shown(state).text).collect()
    }

    fn choose(state: &mut State, text: &str) {
        let lines = groups(None, state).concat();
        let line = lines.iter().find(|line| line.shown(state).text == text).expect("a line");
        state.apply(line.action(state).unwrap());
    }

    #[test]
    fn every_line_says_what_is_true_now() {
        let mut state = demo::state();
        let start = [
            "Talk: Ready, Hold 🌐",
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
        for line in groups(None, &before).concat() {
            let mut state = before.clone();
            for _ in 0..2 {
                if let Some(action) = line.action(&state) {
                    state.apply(action);
                }
            }
            assert_eq!(texts(&state), texts(&before), "{line:?}");
        }
    }

    fn of(icon: Mode, state: &State) -> Vec<String> {
        groups(Some(icon), state).concat().iter().map(|line| line.shown(state).text).collect()
    }

    #[test]
    fn every_mode_that_is_on_has_an_icon_when_the_owner_wants_that() {
        use Mode::*;
        let set = |state: &mut State, switch, is_on| state.apply(Action::Set(switch, is_on));
        let mut state = demo::state();
        assert_eq!(icons(&state), [None]);
        set(&mut state, Switch::IconForEachMode, true);
        assert_eq!(icons(&state), [Some(Talk), Some(Call), Some(Tab)]);
        set(&mut state, Switch::Mode(Talk), false);
        set(&mut state, Switch::Mode(Call), false);
        assert_eq!(icons(&state), [Some(Tab)]);
        // A Call that still runs can be ended.
        state.call = Some(demo::call_now());
        assert_eq!(icons(&state), [Some(Call), Some(Tab)]);
        state.call = None;
        set(&mut state, Switch::Mode(Tab), false);
        assert_eq!(icons(&state), [None], "one is left, or nobody reaches Steno");
        set(&mut state, Switch::Mode(Tab), true);
        state.later.insert(Tab);
        assert_eq!(icons(&state), [None], "this version doesn't have it");
        state.later.clear();
        set(&mut state, Switch::IconForEachMode, false);
        assert_eq!(icons(&state), [None]);
    }

    #[test]
    fn the_icon_of_a_mode_has_only_what_belongs_to_it() {
        let mut state = demo::state();
        assert_eq!(of(Mode::Talk, &state), ["Talk: Ready, Hold 🌐", "Open Steno", "Quit Steno"]);
        let call = ["Call: Not Recording", "Start Call with Teams", "Teams", "Safari", "Only the Microphone"];
        assert_eq!(of(Mode::Call, &state)[..5], call);
        let tab = ["Tab: Ready", "Turn Off Tab in Mail", "Open Steno", "Quit Steno"];
        assert_eq!(of(Mode::Tab, &state), tab);
        // Only a Mode that needs the permission asks for it.
        state.granted.remove(&Permission::Apps);
        assert!(of(Mode::Tab, &state).contains(&"Fix Missing Permission…".into()));
        state.granted = Mode::Tab.needs().iter().copied().collect();
        assert!(!of(Mode::Tab, &state).contains(&"Fix Missing Permission…".into()));
        state = demo::state();
        state.call = Some(demo::call_now());
        assert_eq!(of(Mode::Call, &state), ["Open Call", "Mute in Call", "End Call", "Open Steno", "Quit Steno"]);
        assert_eq!(of(Mode::Talk, &state).len(), 3);
    }

    #[test]
    fn every_icon_says_its_mode_and_what_that_does_now() {
        let mut state = demo::state();
        assert_eq!(name(None, &state), "Steno");
        assert_eq!(
            Mode::ALL.map(|mode| name(Some(mode), &state)),
            ["Talk: Ready, Hold 🌐", "Call: Not Recording", "Tab: Ready"]
        );
        assert!(Mode::ALL.iter().all(|mode| state.works(*mode) && time(Some(*mode), &state).is_none()));
        state.call = Some(demo::call_now());
        state.modes.insert(Mode::Tab, Now::Paused);
        state.modes.insert(Mode::Talk, Now::Busy);
        assert_eq!(
            Mode::ALL.map(|mode| name(Some(mode), &state)),
            ["Talk: Listening", "Call: Recording", "Tab: Paused During the Call"]
        );
        assert_eq!(Mode::ALL.map(|mode| state.works(mode)), [true, true, false]);
        // The time stands beside the Call and nowhere else.
        assert!(time(None, &state).is_some() && time(None, &state) == time(Some(Mode::Call), &state));
        assert!(time(Some(Mode::Talk), &state).is_none() && time(Some(Mode::Tab), &state).is_none());
        (state.call, state.is_shortcut_taken) = (None, true);
        assert!(!state.works(Mode::Talk));
        state.granted.clear();
        assert!(Mode::ALL.iter().all(|mode| !state.works(*mode)));
    }
}
