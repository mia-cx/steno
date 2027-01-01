//! What each Mode does, where text models run, and what is on in which app.
use super::{Main, key_row::KeyRow};
use crate::{
    agents::command,
    look::{app_icon, choice, field, push, symbol, toggle},
    state::{Action, AppRule, AppSwitch, Cloud, Mode, ModelTrouble, Server, Service, Steno, Switch},
};
use gpui_kit::{
    component::{Sizable, clipboard::Clipboard},
    *,
};

/// The widths of the two columns with switches.
const COLUMN: f32 = 84.;

pub(super) fn talk_key(steno: &Steno, cx: &mut App) -> KeyRow {
    let now = |steno: &Steno, cx: &App| steno.state.read(cx).talk_key;
    KeyRow::new("Hold to talk", "Press it twice to talk without holding it", now, Action::SetTalkKey, steno.clone(), cx)
}

impl Main {
    pub(super) fn settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let state = self.state(cx);
        let modes = Mode::ALL.map(|mode| {
            let switch = Switch::Mode(mode);
            let on = state.is_on(switch);
            let is_here = !state.later.contains(&mode);
            let toggle = is_here.then(|| toggle(mode.name(), on, &self.steno, move |on| Action::Set(switch, on)));
            look.row(mode.name(), state.status(mode), toggle).into_any_element()
        });
        let model = match state.model_trouble {
            Some(ModelTrouble::NotOnThisMac) => "This Mac doesn't have Apple's model",
            Some(ModelTrouble::TurnedOff) => "Apple Intelligence is turned off",
            Some(ModelTrouble::Downloading) => "macOS is still downloading Apple's model",
            None => "",
        };
        let mut sections = vec![
            look.section(
                "General",
                [
                    self.switch("Launch automatically at login", "", Switch::LaunchAtLogin, cx),
                    self.switch("Show an icon for each Mode in the menu bar", "", Switch::IconForEachMode, cx),
                ],
            ),
            look.section("Modes", modes),
            look.section(
                "Talk",
                [
                    self.talk_key.clone().into_any_element(),
                    self.switch("Clean up what I say", model, Switch::CleanUp, cx),
                ],
            ),
        ];
        let (has_call, has_tab) = (!state.later.contains(&Mode::Call), !state.later.contains(&Mode::Tab));
        if has_call {
            let remind = self.switch("Remind me to tell people about the recording", "", Switch::RemindInCall, cx);
            let rows = [remind, self.sentence(), self.drafts(cx)].into_iter().chain(self.notes(cx));
            sections.push(look.section("Call", rows.chain([self.call_folder(cx)])));
        }
        if has_call || has_tab {
            let cloud = has_call.then(|| self.cloud(cx));
            sections.push(look.section("Text Models", [self.server(cx)].into_iter().chain(cloud)));
        }
        if has_call {
            sections.push(look.section("Agents", self.agents(cx)));
        }
        sections.push(self.apps(cx));
        self.sections(sections)
    }

    fn agents(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.switch(
            "Let my agents read Calls, add documents and draw on whiteboards",
            "",
            Switch::Agents,
            cx,
        )];
        let state = self.state(cx);
        let Some(key) = state.agent_key.as_ref().filter(|_| state.is_on(Switch::Agents)) else { return rows };
        rows.extend([Service::ClaudeCode, Service::Codex].map(|service| {
            let copy = Clipboard::new(service.name())
                .small()
                .label("Copy Command")
                .accessibility_label(format!("Copy the command for {}", service.name()))
                .value(command(service, key));
            let title = format!("Add Steno to {}", service.name());
            self.look.row(title, "", [copy.into_any_element()]).into_any_element()
        }));
        let replace = push("replace key", "Replace Key").on_click(self.sends(Action::ReplaceAgentKey));
        let detail = "Agents that have the old one can't get in any more";
        rows.push(self.look.row("Key", detail, [replace.into_any_element()]).into_any_element());
        rows
    }

    fn sentence(&self) -> AnyElement {
        let field = field(&self.sentence, "What I tell people");
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.look.headline("What I tell people"))
            .child(field)
            .into_any_element()
    }

    fn drafts(&self, cx: &App) -> AnyElement {
        let state = self.state(cx);
        let cloud = state.cloud.as_ref().map(Cloud::name);
        let name = |service: Option<Service>| match service {
            None => "Nothing".to_owned(),
            Some(Service::Cloud) => cloud.clone().unwrap_or_default(),
            Some(service) => service.name().to_owned(),
        };
        let mut options = vec![None, Some(Service::ClaudeCode), Some(Service::Codex)];
        options.extend(cloud.is_some().then_some(Some(Service::Cloud)));
        let options = options.into_iter().map(|service| (name(service), Action::SetDrafts(service))).collect();
        let choice = choice("Write drafts with", name(state.drafts), &self.steno, options);
        self.look.row("Write drafts with", "", [choice]).into_any_element()
    }

    /// Only when there is something to choose.
    fn notes(&self, cx: &App) -> Option<AnyElement> {
        let state = self.state(cx);
        let cloud = state.cloud.as_ref()?.name();
        let name = |is_cloud: bool| if is_cloud { cloud.clone() } else { "A Model on This Mac".to_owned() };
        let options = [false, true].map(|is_cloud| (name(is_cloud), Action::SetCloudNotes(is_cloud)));
        let choice = choice("Make Notes with", name(state.has_cloud_notes), &self.steno, options.into());
        Some(self.look.row("Make Notes with", "", [choice]).into_any_element())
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
            Server::Other(_) => "Another Server on This Mac",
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
        // The columns that this version has.
        let columns = [(AppSwitch::Suggest, "Suggestions", Mode::Tab), (AppSwitch::CleanUp, "Clean-Up", Mode::Talk)];
        let columns: Vec<_> = columns.into_iter().filter(|(.., mode)| !state.later.contains(mode)).collect();
        let titles = columns.iter().map(|(_, name, _)| title(name));
        let head = div().flex().items_center().gap(px(12.)).child(self.search_field()).children(titles);
        let row = |icon: Div, name: &str, app: Option<&AppRule>| {
            let switches = columns.iter().map(|&(switch, what, _)| {
                let on = app.map_or(state.is_on(Switch::OtherApps(switch)), |app| state.app_does(app, switch));
                let id = app.map(|app| app.id.clone());
                column(toggle(format!("{what} in {name}"), on, &self.steno, move |on| match &id {
                    Some(id) => Action::SetApp(id.clone(), switch, on),
                    None => Action::Set(Switch::OtherApps(switch), on),
                }))
            });
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(icon)
                .child(look.headline(name.to_string()).flex_1().min_w_0().truncate())
                .children(switches)
                .into_any_element()
        };
        let others = search.is_empty().then(|| row(symbol("app.dashed", 28., look.secondary), "All other apps", None));
        let apps = state.apps.iter().filter(|app| app.name.to_lowercase().contains(&search));
        let apps = apps.map(|app| row(app_icon(&app.path, 28.), &app.name, Some(app)));
        look.section("Applications", std::iter::once(head.into_any_element()).chain(others).chain(apps))
    }
}
