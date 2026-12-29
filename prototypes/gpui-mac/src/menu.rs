//! StenoTab's menu, with every item saying how things are now.
use crate::{access::PANE_NAME, results::Pass, steno::{Event, Steno}};
use futures::channel::mpsc::UnboundedSender;
use std::sync::Arc;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, accelerator::{Accelerator, Code, Modifiers}}};

pub struct StenoMenu {
    pub menu: Menu,
    pub tray: TrayIcon,
    pub status: MenuItem,
    pub completions: CheckMenuItem,
    pub app: MenuItem,
    pub permission: MenuItem,
}

/// The menu library drops a single `&`, which Windows uses to mark a letter.
fn literal(text: &str) -> String {
    text.replace('&', "&&")
}

fn icon() -> Icon {
    const SIDE: usize = 36;
    let pixels = (0..SIDE * SIDE).flat_map(|i| {
        let (x, y) = (i % SIDE, i / SIDE);
        let line = [8, 16, 24].iter().any(|top| (*top..top + 4).contains(&y)) && (6..if y < 24 { 30 } else { 20 }).contains(&x);
        [0, 0, 0, if line { 255 } else { 0 }]
    });
    Icon::from_rgba(pixels.collect(), SIDE as u32, SIDE as u32).expect("square icon")
}

impl StenoMenu {
    pub fn new(send: UnboundedSender<Event>) -> Self {
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = send.unbounded_send(Event::Menu(event.id.0));
        })));
        let command = |key| Some(Accelerator::new(Modifiers::META, key));
        let menu = Menu::new();
        let status = MenuItem::new("", false, None);
        let completions = CheckMenuItem::with_id("completions", "Completions Enabled", true, false, None);
        let app = MenuItem::with_id("app", "", false, None);
        let permission = MenuItem::with_id("permission", "", false, None);
        menu.append_items(&[
            &status,
            &completions,
            &app,
            &PredefinedMenuItem::separator(),
            &permission,
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id("settings", "Settings…", true, command(Code::Comma)),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id("quit", "Quit", true, command(Code::KeyQ)),
        ])
        .expect("menu items");
        let tray = TrayIconBuilder::new().with_icon_templated(icon()).with_tooltip("Steno Prototype").with_menu(Box::new(menu.clone())).build().expect("menu bar item");
        Self { menu, tray, status, completions, app, permission }
    }

    pub fn refresh(&self, steno: &Steno) {
        let pass = steno.pass();
        self.status.set_text(match pass {
            Pass::NoPermission => literal(&format!("{PANE_NAME} ✗")),
            _ => literal(&format!("{PANE_NAME} ✓ {}", pass.name())),
        });
        self.completions.set_checked(steno.completions_are_on());
        match &steno.status.front {
            Some(app) if steno.is_disabled(&app.id) => self.app.set_text(literal(&format!("Enable Steno in {}", app.name))),
            Some(app) => self.app.set_text(literal(&format!("Disable Steno in {}", app.name))),
            None => self.app.set_text("No Other App in Front"),
        }
        self.app.set_enabled(steno.status.front.is_some());
        self.permission.set_text(if pass == Pass::NoPermission { "Fix Missing Permission…" } else { "Permissions Granted" });
        self.permission.set_enabled(pass == Pass::NoPermission);
    }
}
