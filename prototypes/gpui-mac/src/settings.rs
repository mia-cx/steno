//! StenoTab's settings window in GPUI: a sidebar, sections and rows. Sizes come from `look.rs`.
use crate::{
    access::{self, PANE_NAME}, ax::Reply, clipboard::{Kind, Returned}, insert::{Landing, Reason, Route}, look::{self, BODY, CAPTION, Look, app_icon, symbol},
    overlay::REFUSED, results::{Hold, Insertion, Pass, PassResults}, steno::{self, Page, Row, Steno},
};
use gpui_kit::{component::{Selectable, Sizable, button::{Button, ButtonVariants}, scroll::ScrollableElement, switch::Switch}, prelude::FluentBuilder, *};
use std::path::PathBuf;

pub struct Settings {
    pub steno: Entity<Steno>,
    pub page: Page,
    look: Look,
    _changes: [Subscription; 2],
}

/// How a state line looks.
#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Good,
    Bad,
    Open,
}

impl Settings {
    pub fn new(steno: Entity<Steno>, page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let changes = [
            cx.observe(&steno, |_, _, cx| cx.notify()),
            cx.observe_window_activation(window, |_, _, cx| cx.notify()),
        ];
        steno.update(cx, |steno, cx| steno.show(Some(page), cx));
        Self { steno, page, look: Look::of(cx), _changes: changes }
    }

    pub fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.steno.update(cx, |steno, cx| steno.show(Some(page), cx));
        cx.notify();
    }

    fn color(&self, tone: Tone) -> Hsla {
        match tone {
            Tone::Good => self.look.green,
            Tone::Bad => self.look.red,
            Tone::Open => self.look.secondary,
        }
    }

    fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let steno = self.steno.read(cx);
        let look = self.look;
        let front = window.is_window_active();
        let state = [
            ("Permission", steno.pass().name().to_string()),
            ("In front", steno.status.front.as_ref().map_or("Steno".into(), |app| app.name.clone())),
            ("Option+Space", steno.held.as_ref().map(|(since, _)| since.elapsed()).or(steno.last_hold).map_or("Not pressed".into(), |time| seconds(time.as_secs_f32()))),
        ];
        let pages = [(Page::Setup, "Setup", "checkmark.shield"), (Page::Apps, "App Settings", "app.badge.checkmark"), (Page::Clipboard, "Clipboard", "clipboard"), (Page::Tab, "Tab Key", "arrow.right.to.line")];
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(look::SIDEBAR_WIDTH))
            .h_full()
            .pt(px(look::SIDEBAR_TOP))
            .px(px(10.))
            .pb(px(16.))
            .bg(look.sidebar)
            .children(pages.map(|(page, name, icon)| {
                let selected = page == self.page;
                let bright = selected && front;
                let ink = if bright { white() } else { look.label };
                div()
                    .id(name)
                    .role(Role::Tab)
                    .aria_label(name)
                    .aria_selected(selected)
                    .focusable()
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(look::SIDEBAR_ROW))
                    .px(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(transparent_black())
                    .focus_visible(|style| style.border_color(look.accent))
                    .text_color(ink)
                    .when(selected, |row| row.bg(if bright { look.accent } else { look.selected }).font_weight(FontWeight::SEMIBOLD))
                    .child(symbol(icon, 16., if bright { white() } else { look.accent }))
                    .child(div().flex_1().child(name))
                    .child(div().text_size(px(11.)).when(!bright, |count| count.text_color(look.secondary)).child(progress(steno, page)))
                    .on_click(cx.listener(move |this, _, _, cx| this.go(page, cx)))
            }))
            .child(div().flex_1())
            .child(div().flex().flex_col().gap(px(5.)).px(px(10.)).text_size(px(11.)).children(state.map(|(name, value)| {
                div().flex().justify_between().gap(px(8.)).child(div().flex_none().text_color(look.secondary).child(name)).child(div().truncate().child(value))
            })))
    }

    fn section(&self, title: &'static str, rows: Vec<AnyElement>) -> Div {
        let count = rows.len();
        div().flex().flex_col().gap(px(10.)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(self.look.secondary).child(title)).child(
            div().flex().flex_col().gap(px(14.)).px(px(12.)).children(
                rows.into_iter().enumerate().flat_map(|(index, row)| [Some(row), (index + 1 < count).then(|| div().h(px(1.)).bg(self.look.divider).into_any_element())]).flatten(),
            ),
        )
    }

    fn headline(&self, text: impl Into<SharedString>) -> Div {
        div().font_weight(FontWeight::BOLD).child(text.into())
    }

    fn caption(&self, text: impl Into<SharedString>) -> Div {
        div().text_size(px(CAPTION)).line_height(px(14.)).text_color(self.look.secondary).child(text.into())
    }

    fn state(&self, tone: Tone, text: impl Into<SharedString>) -> Div {
        self.caption(text).font_weight(FontWeight::MEDIUM).text_color(self.color(tone))
    }

    fn mark(&self, tone: Tone) -> Div {
        let name = match tone {
            Tone::Good => "checkmark.circle.fill",
            Tone::Bad => "xmark.circle.fill",
            Tone::Open => "exclamationmark.circle.fill",
        };
        symbol(name, 16., self.color(tone))
    }

    /// Icon, title, detail, state and buttons, as in StenoTab's permission rows.
    fn row(&self, lead: Option<Div>, title: impl Into<SharedString>, detail: impl Into<SharedString>, states: Vec<Div>, controls: Vec<AnyElement>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .py(px(3.))
            .children(lead)
            .child(div().flex().flex_col().flex_1().min_w_0().gap(px(3.)).child(self.headline(title)).child(self.caption(detail)).children(states))
            .children(controls)
            .into_any_element()
    }

    fn step(&self, number: usize) -> Div {
        div().flex_none().w(px(16.)).text_center().font_weight(FontWeight::BOLD).text_color(self.look.accent).child(number.to_string())
    }

    fn setup(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let steno = self.steno.read(cx);
        let status = &steno.status;
        let pass = steno.pass();
        let names = |allowed: bool| steno.rows.iter().filter(|row| status.allowed.contains(&row.id) == allowed).map(|row| row.name.as_str()).collect::<Vec<_>>().join(", ");
        let granted = match pass {
            Pass::NoPermission => self.state(Tone::Open, "Not granted"),
            Pass::ChosenApps if status.allowed.is_empty() => self.state(Tone::Good, "Granted for chosen apps. macOS doesn't say which ones."),
            Pass::ChosenApps => self.state(Tone::Good, format!("Granted for chosen apps: {}", names(true))),
            Pass::AllApps => self.state(Tone::Good, "Granted for all apps"),
        };
        let mark = self.mark(if pass == Pass::NoPermission { Tone::Open } else { Tone::Good });
        let restart = push("restart").label("Restart Steno").on_click(|_, _, cx| steno::restart(cx)).into_any_element();
        let open = push("open").when(pass == Pass::NoPermission, |button| button.primary()).label("Open Settings").on_click(|_, _, _| access::open_pane()).into_any_element();
        let mut sections = vec![self.section(
            "Permissions",
            vec![self.row(Some(mark), PANE_NAME, "Required to find the text field, write into it and check that the text landed.", vec![granted], vec![restart, open])],
        )];
        if pass == Pass::NoPermission {
            let path = app_path().display().to_string();
            let copied = path.clone();
            sections.push(self.section(
                "Allow Steno in Chosen Apps",
                vec![
                    self.row(Some(self.step(1)), "Click Open Settings, then + under the list", format!("It opens Privacy & Security > {PANE_NAME}."), vec![], vec![]),
                    self.row(
                        Some(self.step(2)),
                        "Pick Steno Prototype under Recently Requested",
                        "Open Settings asks macOS to list Steno there. Whether macOS does that is unconfirmed. If it isn't there, click Choose App…, press ⇧⌘G and paste this path:",
                        vec![self.caption(path).font_family("Menlo").text_color(self.look.label)],
                        vec![
                            push("path").label("Copy Path").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))).into_any_element(),
                            push("finder").label("Show in Finder").on_click(|_, _, cx| cx.reveal_path(&app_path())).into_any_element(),
                        ],
                    ),
                    self.row(Some(self.step(3)), "Click Choose Apps and add the apps to test", format!("{}. Leave one out, to see what happens in an app that isn't allowed.", names(false)), vec![], vec![]),
                    self.row(Some(self.step(4)), "Set each app to Always", "With Ask First, macOS interrupts the first insertion in every app.", vec![], vec![]),
                    self.row(Some(self.step(5)), "Come back here", "This page changes by itself. If it still says Not granted after a few seconds, click Restart Steno.", vec![], vec![]),
                ],
            ));
        }
        if pass == Pass::ChosenApps {
            sections.push(self.section(
                "Compare with All Apps",
                vec![self.row(
                    None,
                    "Allow Steno everywhere",
                    "Finish the other pages with chosen apps first. Then click Open Settings, click the info button next to Steno Prototype and turn on “Control Your Entire Mac and All Apps”. If that isn't there, remove Steno with −, add it again and click Override System Protections. Both sets of results stay visible.",
                    vec![],
                    vec![],
                )],
            ));
        }
        let holds = |pick: fn(&PassResults) -> &Option<Hold>| -> Vec<Div> {
            let lines = steno.results.passes.iter().filter_map(|(pass, results)| {
                let hold = pick(results).as_ref()?;
                let apps = if hold.apps.len() == 1 { "1 app".into() } else { format!("{} apps", hold.apps.len()) };
                Some(self.state(Tone::Good, format!("{}: held {} and released, in {apps}", pass.name(), seconds(hold.longest_ms as f32 / 1e3))))
            });
            lines.collect()
        };
        let key_state = match &steno.key_error {
            Some(error) => vec![self.state(Tone::Bad, format!("Another app may use this key. {error}"))],
            None => holds(|results| &results.hold),
        };
        let secure = match &status.secure_input {
            Some(app) => self.state(Tone::Open, format!("On now, by {app}")),
            None => self.state(Tone::Open, "Off now"),
        };
        sections.push(self.section(
            "Hold Key",
            vec![
                self.row(
                    Some(self.mark(if key_state.is_empty() || steno.key_error.is_some() { Tone::Open } else { Tone::Good })),
                    "Option+Space",
                    "Hold it for ten seconds in a few apps. Nothing is inserted while this page is open.",
                    key_state,
                    vec![div().flex_none().child(hold_state(steno)).into_any_element()],
                ),
                {
                    let results = holds(|results| &results.hold_with_secure_input);
                    self.row(
                        Some(self.mark(if results.is_empty() { Tone::Open } else { Tone::Good })),
                        "Option+Space with Secure Keyboard Entry",
                        "In Terminal, choose Terminal > Secure Keyboard Entry and hold Option+Space there. Turn it off again afterwards.",
                        std::iter::once(secure).chain(results).collect(),
                        vec![],
                    )
                },
            ],
        ));
        let yes = |yes: bool| if yes { "Yes" } else { "No" };
        let front = match (&status.front, status.reply) {
            (Some(app), Some(Reply::Answers)) => format!("{} answers", app.name),
            (Some(app), Some(Reply::Refused)) => format!("macOS blocks {}", app.name),
            (Some(app), Some(Reply::Silent)) => format!("{} gives no answer yet", app.name),
            _ => "No other app in front".into(),
        };
        let answers = [
            ("Steno may control something", yes(status.trusted).to_string()),
            ("Steno may control all apps", status.everywhere.map_or("macOS doesn't say".into(), |all| yes(all).into())),
            ("Steno may send keys to all apps", yes(status.keys).into()),
            ("The app in front", front),
        ];
        sections.push(self.section(
            "What macOS Says",
            vec![div().flex().flex_col().gap(px(6.)).children(answers.map(|(question, answer)| div().flex().justify_between().child(div().text_color(self.look.secondary).child(question)).child(answer))).into_any_element()],
        ));
        sections
    }

    fn apps(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let steno = self.steno.read(cx);
        let entity = self.steno.clone();
        let sight = match (&steno.sight.answer, self.app_name(steno, steno.sight.app.as_ref().map(|(_, id)| id.as_str()))) {
            (Ok(_), app) => self.state(Tone::Good, format!("Showing in {app}")),
            (Err(reason), app) => self.state(Tone::Open, hidden_because(reason, &app)),
        };
        let toggle = Switch::new("completions")
            .small()
            .accessibility_label("Enable completions")
            .checked(steno.completions_are_on())
            .on_change(move |on, _, cx| entity.update(cx, |steno, cx| steno.set_completions(*on, cx)))
            .into_any_element();
        let (tone, latest) = match &steno.latest {
            _ if steno.busy => (Tone::Open, "Inserting…".to_string()),
            None => (Tone::Open, "Not tried yet".into()),
            Some((app, Ok(insertion))) => {
                let (tone, text) = told(insertion);
                (tone, format!("{app}: {text}"))
            }
            Some((app, Err(why))) => (Tone::Bad, format!("{app}: {why}")),
        };
        let copy = steno.kept.is_some().then(|| {
            let entity = self.steno.clone();
            push("copy").primary().label("Copy Text").on_click(move |_, _, cx| entity.update(cx, |steno, cx| steno.copy_kept(cx))).into_any_element()
        });
        let insertion = self.row(
            Some(self.mark(tone)),
            "Click in a text field, hold Option+Space and release it",
            "Steno inserts three lines at the cursor, checks them and fills in the app's row below.",
            vec![self.state(tone, latest)],
            copy.into_iter().collect(),
        );
        vec![
            self.section("Completion Defaults", vec![self.row(None, "Enable completions", "Shows grey text at the cursor of the app in front.", vec![sight], vec![toggle])]),
            self.section("Insertion", vec![insertion]),
            self.section("Applications", steno.rows.iter().map(|row| self.app_row(row, steno)).collect()),
        ]
    }

    fn app_name(&self, steno: &Steno, id: Option<&str>) -> String {
        let Some(id) = id else { return "Steno".into() };
        let known = steno.rows.iter().find(|row| row.id == id).map(|row| row.name.clone());
        known.or_else(|| steno.status.front.as_ref().filter(|app| app.id == id).map(|app| app.name.clone())).unwrap_or_else(|| id.into())
    }

    fn app_row(&self, row: &Row, steno: &Steno) -> AnyElement {
        let disabled = steno.is_disabled(&row.id);
        let blocked = steno.pass() == Pass::ChosenApps && !steno.status.allows(&row.id);
        let mut lines = Vec::new();
        for pass in Pass::ALL {
            let Some(result) = steno.results.passes.get(&pass).and_then(|results| results.apps.get(&row.id)) else { continue };
            if let Some(insertion) = &result.insertion {
                let (tone, text) = told(insertion);
                lines.push(self.judged(row, pass, false, tone, text, result.insertion_right));
            }
            if let Some(grey) = &result.grey_text {
                let text = if grey.in_full_screen { "Grey text showed at the cursor, also in full screen." } else { "Grey text showed at the cursor." };
                lines.push(self.judged(row, pass, true, Tone::Good, text.into(), result.grey_text_right));
            }
        }
        let note = match () {
            _ if disabled => Some("Steno is disabled here"),
            _ if blocked => Some("Not in your chosen apps"),
            _ if lines.is_empty() => Some("Not tried yet"),
            _ => None,
        };
        let (entity, id) = (self.steno.clone(), row.id.clone());
        let enable = disabled.then(|| push(SharedString::from(format!("enable {}", row.id))).label("Enable").on_click(move |_, _, cx| entity.update(cx, |steno, cx| steno.toggle_app(&id, cx))));
        div()
            .flex()
            .gap(px(12.))
            .child(app_icon(&row.path, 32.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h(px(32.))
                    .justify_center()
                    .gap(px(3.))
                    .child(div().flex().items_baseline().gap(px(8.)).child(self.headline(row.name.clone())).children(note.map(|note| self.caption(note))))
                    .children(lines),
            )
            .children(enable)
            .into_any_element()
    }

    /// One result with the permission it belongs to, and the owner's own verdict.
    fn judged(&self, row: &Row, pass: Pass, grey: bool, tone: Tone, text: String, verdict: Option<bool>) -> Div {
        let button = |right: bool| {
            let (entity, id) = (self.steno.clone(), row.id.clone());
            let name = if right { "Right" } else { "Wrong" };
            Button::new(SharedString::from(format!("{name} {} {} {grey}", row.id, pass.name())))
                .xsmall()
                .label(name)
                .accessibility_label(format!("{name}: {} in {}", if grey { "grey text" } else { "insertion" }, row.name))
                .selected(verdict == Some(right))
                .when(verdict == Some(right), |button| button.primary())
                .on_click(move |_, _, cx| {
                    entity.update(cx, |steno, cx| {
                        let Some(result) = steno.results.passes.get_mut(&pass).and_then(|results| results.apps.get_mut(&id)) else { return };
                        let verdict = if grey { &mut result.grey_text_right } else { &mut result.insertion_right };
                        // A second click takes the verdict back.
                        *verdict = (*verdict != Some(right)).then_some(right);
                        steno.save();
                        cx.notify();
                    });
                })
        };
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.caption(pass.name()).flex_none().w(px(66.)))
            .child(self.state(tone, text).flex_1().min_w_0())
            .child(button(true))
            .child(button(false))
    }

    fn clipboard(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let steno = self.steno.read(cx);
        let results = |kind: Kind| steno.results.passes.iter().filter_map(move |(pass, results)| Some((*pass, results.clipboard.get(&kind)?)));
        let mut rows = vec![];
        for (kind, name, example) in [
            (Kind::FormattedText, "Formatted text", "For example, a few bold words from Notes."),
            (Kind::Image, "Image", "For example, a picture copied from a web page."),
            (Kind::File, "File", "Any file, copied in Finder."),
        ] {
            let told: Vec<_> = results(kind).map(|(pass, returned)| (pass, came_back(returned))).collect();
            let tone = told.last().map_or(Tone::Open, |(_, (tone, _))| *tone);
            let states = if told.is_empty() { vec![self.state(Tone::Open, "Not tried yet")] } else { told.into_iter().map(|(pass, (tone, text))| self.state(tone, format!("{}: {text}", pass.name()))).collect() };
            rows.push(self.row(Some(self.mark(tone)), name, example, states, vec![]));
        }
        let slowest = steno.results.passes.values().flat_map(|results| results.clipboard.values()).map(|returned| returned.read_ms).max();
        /// Nobody reads and answers a question faster than this.
        const TOO_FAST_TO_ANSWER: u64 = 400;
        let (tone, asked) = match slowest {
            None => (Tone::Open, "Not tried yet".to_string()),
            Some(time) if time < TOO_FAST_TO_ANSWER => (Tone::Good, format!("macOS didn't ask. Reading took {time} ms at most.")),
            Some(time) => (Tone::Bad, format!("macOS probably asked. Reading took {}.", seconds(time as f32 / 1e3))),
        };
        vec![
            self.section(
                "How to Check",
                vec![self.row(None, "Copy one of these, click in a text field and hold Option+Space", "On this page Steno always pastes, so it borrows your clipboard. A second later it puts the old contents back and compares them.", vec![], vec![])],
            ),
            self.section("Clipboard Return", rows),
            self.section("Question from macOS", vec![self.row(Some(self.mark(tone)), "Reading your clipboard", "Steno reads the old contents before it pastes, and macOS may ask you first.", vec![self.state(tone, asked)], vec![])]),
        ]
    }

    fn tab(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let steno = self.steno.read(cx);
        let entity = self.steno.clone();
        let toggle = Switch::new("accept")
            .small()
            .accessibility_label("Accept grey text with Tab")
            .checked(steno.accepts_with_tab)
            .on_change(move |on, _, cx| entity.update(cx, |steno, cx| steno.set_accepts_with_tab(*on, cx)))
            .into_any_element();
        let app = self.app_name(steno, steno.sight.app.as_ref().map(|(_, id)| id.as_str()));
        let mut states = vec![match &steno.sight.answer {
            _ if !steno.accepts_with_tab => self.state(Tone::Open, "Tab is a normal key now"),
            _ if steno.tab_is_ours => self.state(Tone::Good, format!("Tab accepts the grey text in {app} now")),
            Err(reason) => self.state(Tone::Open, format!("Tab is a normal key now. {}", hidden_because(reason, &app))),
            Ok(_) => self.state(Tone::Bad, "Tab couldn't be taken over"),
        }];
        for (pass, results) in steno.results.passes.iter().filter(|(_, results)| results.accept.accepted > 0 || results.accept.error.is_some()) {
            states.push(match &results.accept.error {
                Some(error) => self.state(Tone::Bad, format!("{}: {error}", pass.name())),
                None => self.state(Tone::Good, format!("{}: accepted {}", pass.name(), times(results.accept.accepted as usize))),
            });
            states.extend(results.accept.insertions.iter().map(|(id, insertion)| {
                let (tone, text) = told(insertion);
                self.state(tone, format!("{}: {text}", self.app_name(steno, Some(id))))
            }));
        }
        let mut heard = vec![self.row(None, "Type in another app while this page is open", "Apps tell Steno about each change. The delay runs from your key press to the first notice.", vec![], vec![])];
        for (pass, results) in &steno.results.passes {
            for (id, notices) in &results.notices {
                let text = if notices.presses == 0 {
                    format!("{}: {} notices, none within a second of a key press", pass.name(), notices.notices)
                } else {
                    format!("{}: usually {:.0} ms after a key press, at most {:.0} ms, over {} presses", pass.name(), notices.median_ms, notices.worst_ms, notices.presses)
                };
                heard.push(self.row(steno.rows.iter().find(|row| row.id == *id).map(|row| app_icon(&row.path, 32.)), self.app_name(steno, Some(id)), text, vec![], vec![]));
            }
        }
        vec![
            self.section("Accept Key", vec![self.row(None, "Accept grey text with Tab", "Tab belongs to Steno only while grey text shows. This also turns completions on.", states, vec![toggle])]),
            self.section("Change Notices", heard),
        ]
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.look = Look::of(cx);
        let sections = match self.page {
            Page::Setup => self.setup(cx),
            Page::Apps => self.apps(cx),
            Page::Clipboard => self.clipboard(cx),
            Page::Tab => self.tab(cx),
        };
        div()
            .flex()
            .size_full()
            .bg(self.look.window)
            .text_color(self.look.label)
            .text_size(px(BODY))
            .line_height(px(16.))
            .child(self.sidebar(window, cx))
            .child(
                div().flex_1().min_w_0().h_full().child(
                    div().id(("page", self.page as usize)).size_full().overflow_y_scrollbar().child(
                        div().flex().flex_col().gap(px(20.)).w_full().max_w(px(900.)).px(px(28.)).pt(px(54.)).pb(px(36.)).children(sections),
                    ),
                ),
            )
    }
}

/// A button in the size of StenoTab's.
fn push(id: impl Into<ElementId>) -> Button {
    Button::new(id).small().h(px(24.)).px(px(12.)).text_size(px(BODY))
}

/// How much of a page is done with the current permission.
fn progress(steno: &Steno, page: Page) -> String {
    let here = steno.results.passes.get(&steno.pass());
    let held = |pick: fn(&PassResults) -> bool| steno.results.passes.values().any(pick) as usize;
    let (done, all) = match page {
        Page::Setup => ((steno.pass() != Pass::NoPermission) as usize + held(|results| results.hold.is_some()) + held(|results| results.hold_with_secure_input.is_some()), 3),
        Page::Apps => (steno.rows.iter().filter(|row| here.is_some_and(|here| here.apps.get(&row.id).is_some_and(|app| app.insertion.is_some()))).count(), steno.rows.len()),
        Page::Clipboard => ([Kind::FormattedText, Kind::Image, Kind::File].iter().filter(|kind| here.is_some_and(|here| here.clipboard.contains_key(kind))).count(), 3),
        Page::Tab => (here.map_or(0, |here| (here.accept.accepted > 0) as usize + !here.notices.is_empty() as usize), 2),
    };
    format!("{done}/{all}")
}

pub fn app_path() -> PathBuf {
    let binary = std::env::current_exe().unwrap_or_default();
    binary.ancestors().find(|path| path.extension().is_some_and(|e| e == "app")).unwrap_or(&binary).to_path_buf()
}

fn seconds(time: f32) -> String {
    format!("{time:.1} s")
}

fn times(count: usize) -> String {
    if count == 1 { "1 time".into() } else { format!("{count} times") }
}

fn hold_state(steno: &Steno) -> String {
    match (&steno.held, steno.last_hold) {
        (Some((since, _)), _) => format!("Down, {}", seconds(since.elapsed().as_secs_f32())),
        (None, Some(time)) => format!("Released after {}", seconds(time.as_secs_f32())),
        (None, None) => "Not pressed yet".into(),
    }
}

/// An insertion in one or two short sentences.
fn told(insertion: &Insertion) -> (Tone, String) {
    let why = match insertion.reason {
        Some(Reason::WebPage) => "it's a web page",
        Some(Reason::WriteRefused(_)) => "the field refused a direct write",
        Some(Reason::WriteIgnored) => "the field ignored a direct write",
        Some(Reason::NoField) => "no text field was found",
        Some(Reason::AlwaysPaste) => "the Clipboard page was open",
        Some(Reason::Password) => "it's a password field",
        Some(Reason::NoPermission) => "macOS hasn't allowed Steno here",
        Some(Reason::OtherApp) => "another app came to the front",
        Some(Reason::NoClipboard) => "the clipboard couldn't be used",
        None => "",
    };
    let route = match insertion.route {
        Route::Kept => return (Tone::Bad, format!("Nothing was inserted, because {why}.")),
        Route::Pasted if insertion.read_after_ms.is_none() => return (Tone::Bad, format!("Pasted, because {why}, but no app took the text.")),
        Route::Pasted => format!("Pasted, because {why}."),
        Route::Written => "Written straight into the field.".into(),
    };
    match insertion.landing {
        Landing::Landed => (Tone::Good, format!("{route} The text landed.")),
        Landing::Missing => (Tone::Bad, format!("{route} The text isn't in the field.")),
        Landing::Unknown => (Tone::Open, format!("{route} Steno can't read this field to check.")),
    }
}

fn came_back(returned: &Returned) -> (Tone, String) {
    let formats = if returned.formats == 1 { "1 format".into() } else { format!("{} formats", returned.formats) };
    match returned {
        _ if returned.newer_copy => (Tone::Open, "you copied something new meanwhile, so that stayed".into()),
        _ if returned.unreadable > 0 => (Tone::Bad, format!("{} of {formats} couldn't be saved", returned.unreadable)),
        _ if returned.same => (Tone::Good, format!("came back the same, in {formats}")),
        _ => (Tone::Bad, format!("came back different, out of {formats}")),
    }
}

fn hidden_because(reason: &str, app: &str) -> String {
    match reason {
        "off" => "Hidden: completions are disabled".into(),
        "Steno in front" => "Hidden: click in a text field in another app".into(),
        "disabled" => format!("Hidden: Steno is disabled in {app}"),
        "typing" => "Hidden: Steno just inserted text".into(),
        "password field" => format!("Hidden: this is a password field in {app}"),
        "empty field" => format!("Hidden: the field in {app} is empty"),
        "text is selected" => format!("Hidden: text is selected in {app}"),
        reason if reason.contains(REFUSED) => format!("Hidden: macOS hasn't allowed Steno in {app}"),
        reason if reason.starts_with("no focused field") => format!("Hidden: no text field has the cursor in {app}"),
        _ => format!("Hidden: {app} doesn't say where its cursor is"),
    }
}
