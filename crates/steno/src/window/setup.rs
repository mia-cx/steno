//! What macOS has to allow, and how.
use super::Main;
use crate::{
    look::{Look, push, symbol},
    models::Package,
    state::{Action, Mode, Permission, State},
};
use gpui_kit::{
    component::{Sizable, button::ButtonVariants, clipboard::Clipboard},
    *,
};
use std::path::PathBuf;
use steno_mac::permissions::Pane;

impl Permission {
    fn title(self) -> &'static str {
        match self {
            Self::Apps => "Write in other apps",
            Self::Microphone => "Microphone",
            Self::AppSound => "Record an app's sound",
            Self::Screen => "Screen Recording",
            Self::QuietMac => "macOS text suggestions",
        }
    }

    fn reason(self) -> &'static str {
        match self {
            Self::Apps => "For Talk and Tab",
            Self::Microphone => "For Talk and Call",
            Self::AppSound => "For Call",
            Self::Screen => "For Tab, when it may read text in the window",
            Self::QuietMac => "They get in the way of Tab",
        }
    }

    fn pane(self) -> &'static str {
        match self {
            Self::Apps => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
            Self::Microphone => "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
            Self::AppSound => "x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture",
            Self::Screen => "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
            Self::QuietMac => "x-apple.systempreferences:com.apple.Keyboard-Settings.extension",
        }
    }
}

impl Main {
    pub(super) fn setup(&self, cx: &mut Context<Self>) -> AnyElement {
        use Permission::*;
        let state = self.state(cx);
        let has = |mode| !state.later.contains(&mode);
        // Only what the Modes in this version need.
        let needed = [Microphone, Apps, AppSound, Screen, QuietMac].into_iter().filter(|permission| match permission {
            Microphone | Apps => true,
            AppSound => has(Mode::Call),
            Screen | QuietMac => has(Mode::Tab),
        });
        // Everything else is of no use without the first one.
        let packages = Package::ALL.into_iter().filter(|package| *package == Package::Speech || has(Mode::Call));
        let mut sections = vec![
            self.look.section("Models", packages.map(|package| self.package(package, state))),
            self.look.section("Permissions", needed.map(|one| self.permission(one, cx))),
        ];
        if !state.granted.contains(&Apps) {
            sections.push(self.look.section("Let Steno Write in Other Apps", self.steps()));
        }
        self.sections(sections)
    }

    fn package(&self, package: Package, state: &State) -> AnyElement {
        let look = self.look;
        let name = package.model();
        let has_failed = state.download_failed.contains(&package);
        let (icon, tint, detail) = match () {
            () if state.downloaded.contains(&package) => ("checkmark.circle.fill", look.green, "Ready"),
            () if state.downloading.contains_key(&package) => {
                ("arrow.down.circle.fill", look.accent_ink, "Downloading")
            }
            () if has_failed => ("exclamationmark.circle.fill", look.secondary, "The download stopped"),
            () => ("arrow.down.circle", look.secondary, "Not downloaded"),
        };
        let detail = format!("{}, {}, {}", package.purpose(), package.size(), detail.to_lowercase());
        let control = if let Some(done) = state.downloading.get(&package) {
            Some(self.downloading(package, *done).into_any_element())
        } else if state.downloaded.contains(&package) {
            None
        } else {
            let label = if has_failed { "Try Again" } else { "Download" };
            // The first model is what somebody needs to begin.
            let button = push(SharedString::from(format!("download {name}")), label);
            let button = if package == Package::Speech { button.primary() } else { button };
            let button = button.accessibility_label(format!("{label}: {name}"));
            Some(button.on_click(self.sends(Action::Download(package))).into_any_element())
        };
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(symbol(icon, 18., tint))
            .child(look.row(name, detail, control).flex_1())
            .into_any_element()
    }

    fn permission(&self, permission: Permission, cx: &App) -> AnyElement {
        let look = self.look;
        let granted = self.state(cx).granted.contains(&permission);
        let (icon, tint) = if granted {
            ("checkmark.circle.fill", look.green)
        } else {
            ("exclamationmark.circle.fill", look.secondary)
        };
        let (yes, no, ask) = match permission {
            Permission::QuietMac => ("Turned off", "Turned on", Some("Turn Off")),
            // macOS 27.3 has no pop-up for this one, so the owner adds Steno to a list.
            Permission::Apps => ("Allowed", "Not allowed", None),
            _ => ("Allowed", "Not allowed", Some("Allow")),
        };
        let title = permission.title();
        let ask = ask.filter(|_| !granted).map(|label| {
            push(SharedString::from(format!("allow {title}")), label)
                .accessibility_label(format!("{label}: {title}"))
                .on_click(self.sends(Action::Allow(permission)))
                .into_any_element()
        });
        let open = push(title, "Open Settings").accessibility_label(format!("Open Settings: {title}"));
        // Opening it through the Engine also puts Steno in the list there.
        let open = if permission == Permission::Apps && !granted {
            open.primary().on_click(self.sends(Action::Allow(permission)))
        } else {
            open.on_click(move |_, _, cx| cx.open_url(permission.pane()))
        };
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(symbol(icon, 18., tint))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(look.headline(title))
                    .child(look.caption(permission.reason()))
                    .child(
                        look.caption(if granted { yes } else { no }).font_weight(FontWeight::MEDIUM).text_color(tint),
                    ),
            )
            .children(ask)
            .child(open)
            .into_any_element()
    }

    fn steps(&self) -> Vec<AnyElement> {
        let look = self.look;
        let path = app_path();
        let copy =
            Clipboard::new("path").small().label("Copy Path").value(path.display().to_string()).into_any_element();
        // Before macOS 27.3 there is one switch for all apps.
        let chooses_apps = Pane::Control.name() != "Accessibility";
        let show = push("finder", "Show in Finder").on_click(move |_, _, cx| cx.reveal_path(&path)).into_any_element();
        [
            ("Click Open Settings above, then + under the list".to_string(), vec![]),
            (
                "Choose Steno. If it isn't there, click Choose App…, press ⇧⌘G and paste its path".into(),
                vec![copy, show],
            ),
            ("Click Choose Apps and add the apps where Steno may write".into(), vec![]),
            ("Set each app to Always".into(), vec![]),
        ]
        .into_iter()
        .take(if chooses_apps { 4 } else { 2 })
        .zip(1..)
        .map(|((text, controls), number)| step(look, number, text, controls))
        .collect()
    }
}

fn step(look: Look, number: usize, text: String, controls: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .min_h(px(24.))
        .child(
            div()
                .flex_none()
                .w(px(18.))
                .text_center()
                .font_weight(FontWeight::BOLD)
                .text_color(look.accent_ink)
                .child(number.to_string()),
        )
        .child(div().flex_1().min_w_0().child(text))
        .children(controls)
        .into_any_element()
}

/// The bundle this runs from, or the bare program during development.
fn app_path() -> PathBuf {
    let program = std::env::current_exe().unwrap_or_default();
    program
        .ancestors()
        .find(|path| path.extension().is_some_and(|kind| kind == "app"))
        .unwrap_or(&program)
        .to_path_buf()
}
