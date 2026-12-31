//! What macOS has to allow, and how.
use super::Main;
use crate::{
    look::{Look, push, symbol},
    models::Package,
    state::{Action, Mode, OldWriting, Permission, State},
};
use gpui_kit::{
    component::{Disableable, Sizable, button::ButtonVariants, clipboard::Clipboard},
    *,
};
use std::path::PathBuf;
use steno_mac::{GlobeUse, permissions::Pane};

const KEYBOARD: &str = "x-apple.systempreferences:com.apple.Keyboard-Settings.extension";

impl Permission {
    fn title(self) -> &'static str {
        match self {
            Self::Apps => "Write in other apps",
            Self::Microphone => "Microphone",
            Self::AppSound => "Record an app's sound",
            Self::QuietMac => "macOS text suggestions",
        }
    }

    fn reason(self) -> &'static str {
        match self {
            Self::Apps => "For Talk and Tab",
            Self::Microphone => "For Talk and Call",
            Self::AppSound => "For Call",
            Self::QuietMac => "They get in the way of Tab",
        }
    }

    fn pane(self) -> &'static str {
        match self {
            Self::Apps => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
            Self::Microphone => "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
            Self::AppSound => "x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture",
            Self::QuietMac => KEYBOARD,
        }
    }
}

impl Main {
    pub(super) fn setup(&self, cx: &mut Context<Self>) -> AnyElement {
        use Permission::*;
        let state = self.state(cx);
        let has = |mode| !state.later.contains(&mode);
        // Only what the Modes in this version need.
        let needed = [Microphone, Apps, AppSound, QuietMac].into_iter().filter(|permission| match permission {
            Microphone | Apps => true,
            AppSound => has(Mode::Call),
            QuietMac => has(Mode::Tab),
        });
        // Everything else is of no use without the first one.
        let packages = Package::ALL.into_iter().filter(|package| match package {
            Package::Speech => true,
            Package::Tab => has(Mode::Tab),
            _ => has(Mode::Call),
        });
        let permissions = needed.map(|one| self.permission(one, cx));
        let mut sections = vec![
            self.look.section("Models", packages.map(|package| self.package(package, state))),
            self.look.section("Permissions", permissions.chain(state.in_the_way().map(|does| self.globe(does)))),
        ];
        if !state.granted.contains(&Apps) {
            sections.push(self.look.section("Let Steno Write in Other Apps", self.steps()));
        }
        if let Some(old) = state.old_writing.filter(|_| has(Mode::Tab)) {
            sections.push(self.look.section("StenoTab", [self.old_writing(old)]));
        }
        self.sections(sections)
    }

    /// It is one click and never comes by itself, because macOS asks for StenoTab's key then.
    fn old_writing(&self, old: OldWriting) -> AnyElement {
        let detail = match old {
            OldWriting::Waits(1) => "1 text that you typed or accepted there".into(),
            OldWriting::Waits(count) => format!("Up to {count} texts that you typed or accepted there"),
            OldWriting::Running => "Bringing it over…".into(),
            OldWriting::Done(0) => "Nothing came over that Tab may learn from".into(),
            OldWriting::Done(1) => "1 text came over".into(),
            OldWriting::Done(count) => format!("{count} texts came over"),
            OldWriting::NoKey => "Steno didn't get StenoTab's key, so nothing came over".into(),
            OldWriting::Failed => "That didn't work, so nothing came over".into(),
        };
        let button = (!matches!(old, OldWriting::Done(_))).then(|| {
            push("bring over", "Bring Over")
                .accessibility_label("Bring over your writing from StenoTab")
                .disabled(old == OldWriting::Running)
                .on_click(self.sends(Action::BringOver))
                .into_any_element()
        });
        self.look.row("Your writing from StenoTab", detail, button).into_any_element()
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
            // Only the owner changes the settings of their Mac.
            Permission::QuietMac => ("Turned off", "Turned on", None),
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

    /// macOS does something of its own with the key to talk. Only the owner changes that.
    fn globe(&self, does: GlobeUse) -> AnyElement {
        let look = self.look;
        let does = match does {
            GlobeUse::InputSource => "It changes the input source",
            GlobeUse::Emoji => "It opens Emoji & Symbols",
            GlobeUse::Dictation => "Pressing it twice starts Dictation",
        };
        let title = "macOS uses 🌐 too";
        let detail = format!("{does}. Choose Do Nothing next to “Press 🌐 key to”.");
        let open = push(title, "Open Settings").accessibility_label(format!("Open Settings: {title}"));
        let open = open.on_click(|_, _, cx| cx.open_url(KEYBOARD)).into_any_element();
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(symbol("exclamationmark.circle.fill", 18., look.secondary))
            .child(look.row(title, detail, [open]).flex_1())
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
