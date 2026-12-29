//! What each Mode does, where text models run, and what is on in which app.
use super::Main;
use crate::{
    look::{app_icon, choice, field, push, symbol, toggle},
    state::{Action, AppRule, AppSwitch, Mode, Server, Switch},
};
use gpui_kit::*;

/// The widths of the two columns with switches.
const COLUMN: f32 = 84.;

impl Main {
    pub(super) fn settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let state = self.state(cx);
        let modes = Mode::ALL.map(|mode| {
            let switch = Switch::Mode(mode);
            look.row(
                mode.name(),
                state.status(mode),
                [toggle(mode.name(), state.is_on(switch), &self.steno, move |on| Action::Set(switch, on))],
            )
            .into_any_element()
        });
        let lengths = [4, 8, 12, 20, 32].map(|words| (format!("{words} words"), Action::SetLongestSuggestion(words)));
        let longest =
            choice("Longest suggestion", format!("{} words", state.longest_suggestion), &self.steno, lengths.into());
        self.sections(vec![
            look.section("General", [self.switch("Launch automatically at login", "", Switch::LaunchAtLogin, cx)]),
            look.section("Modes", modes),
            look.section("Talk", [self.switch("Clean up what I say", "", Switch::CleanUp, cx)]),
            look.section(
                "Call",
                [
                    self.switch("Remind me to tell people about the recording", "", Switch::RemindInCall, cx),
                    self.call_folder(cx),
                ],
            ),
            look.section(
                "Tab",
                [
                    look.row("Longest suggestion", "", [longest]).into_any_element(),
                    self.switch("Suggest my usual phrases without the model", "", Switch::OftenUsedPhrases, cx),
                ],
            ),
            look.section("Text Models", [self.server(cx)]),
            self.apps(cx),
        ])
    }

    fn call_folder(&self, cx: &mut Context<Self>) -> AnyElement {
        let folder = &self.state(cx).call_folder;
        let mut controls = vec![];
        if folder.is_some() {
            controls.push(
                push("no folder", "Stop")
                    .accessibility_label("Stop saving Calls as Markdown")
                    .on_click(self.sends(Action::SetCallFolder(None)))
                    .into_any_element(),
            );
        }
        controls.push(
            push("folder", "Choose Folder…")
                .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx)))
                .into_any_element(),
        );
        let detail = folder.as_ref().map(|folder| folder.display().to_string()).unwrap_or_default();
        self.look.row("Save Calls as Markdown", detail, controls).into_any_element()
    }

    fn choose_folder(&self, cx: &mut Context<Self>) {
        let steno = self.steno.clone();
        let paths =
            cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(folder))) = paths.await {
                cx.update(|cx| steno.send(Action::SetCallFolder(folder.into_iter().next()), cx));
            }
        })
        .detach();
    }

    fn server(&self, cx: &mut Context<Self>) -> AnyElement {
        let server = &self.state(cx).server;
        let address = self.server.read(cx).value().to_string();
        let name = |server: &Server| match server {
            Server::Automatic => "Automatic",
            Server::Own => "Steno's Own",
            Server::Other(_) => "Another Server",
        };
        let options = [Server::Automatic, Server::Own, Server::Other(address)]
            .map(|server| (name(&server).to_string(), Action::SetServer(server)));
        let row = self.look.row("Server", "", [choice("Server", name(server), &self.steno, options.into())]);
        let address = matches!(server, Server::Other(_)).then(|| field(&self.server, "Server address"));
        div().flex().flex_col().gap(px(8.)).child(row).children(address).into_any_element()
    }

    pub(super) fn save_server(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let address = self.server.read(cx).value().trim().to_string();
        if matches!(self.state(cx).server, Server::Other(_)) {
            self.steno.clone().send(Action::SetServer(Server::Other(address)), cx);
        }
    }

    /// Every app that Steno met, and what it does there.
    fn apps(&self, cx: &mut Context<Self>) -> Div {
        let look = self.look;
        let state = self.state(cx);
        let search = self.searched(cx);
        let column =
            |child: AnyElement| div().flex_none().w(px(COLUMN)).flex().justify_center().child(child).into_any_element();
        let title = |text: &'static str| column(look.caption(text).into_any_element());
        let head = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(self.search_field())
            .child(title("Suggestions"))
            .child(title("Clean-Up"));
        let switches =
            |name: &str, on: [bool; 2], action: fn(Option<String>, AppSwitch, bool) -> Action, id: Option<String>| {
                let [suggest, clean_up] = on;
                [(AppSwitch::Suggest, "Suggestions", suggest), (AppSwitch::CleanUp, "Clean-up", clean_up)].map(
                    |(switch, what, on)| {
                        let id = id.clone();
                        column(toggle(format!("{what} in {name}"), on, &self.steno, move |on| {
                            action(id.clone(), switch, on)
                        }))
                    },
                )
            };
        let set: fn(Option<String>, AppSwitch, bool) -> Action = |id, switch, on| match id {
            Some(id) => Action::SetApp(id, switch, on),
            None => Action::Set(Switch::OtherApps(switch), on),
        };
        let row = |icon: Div, name: &str, controls: [AnyElement; 2]| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(icon)
                .child(look.headline(name.to_string()).flex_1().min_w_0().truncate())
                .children(controls)
                .into_any_element()
        };
        let others = [AppSwitch::Suggest, AppSwitch::CleanUp].map(|switch| state.is_on(Switch::OtherApps(switch)));
        let others = search.is_empty().then(|| {
            row(
                symbol("app.dashed", 28., look.secondary),
                "All other apps",
                switches("all other apps", others, set, None),
            )
        });
        let apps = state.apps.iter().filter(|app| app.name.to_lowercase().contains(&search)).map(|app: &AppRule| {
            let on = [AppSwitch::Suggest, AppSwitch::CleanUp].map(|switch| state.app_does(app, switch));
            row(app_icon(&app.path, 28.), &app.name, switches(&app.name, on, set, Some(app.id.clone())))
        });
        look.section("Applications", std::iter::once(head.into_any_element()).chain(others).chain(apps))
    }
}
