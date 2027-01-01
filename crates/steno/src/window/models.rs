//! One table of the supported models, for one job in a Mode at a time.
use super::Main;
use crate::{
    look::{CAPTION, Look, TOP, push, symbol},
    models::{self, BUILT_IN, Job, Package, Row, size},
    state::{Action, Mode, NotThere, State},
};
use gpui_kit::{
    base::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
    component::{
        IconName, Sizable,
        button::{Button, ButtonVariants},
        progress::Progress,
        tab::TabBar,
    },
    prelude::FluentBuilder,
    *,
};

const SCORE: f32 = 100.;
const MEMORY: f32 = 72.;
const CONTROL: f32 = 128.;

impl Job {
    pub(super) fn mode(self) -> Mode {
        match self {
            Self::TalkSpeech | Self::TalkCleanup => Mode::Talk,
            Self::CallLive | Self::CallSecondPass | Self::CallVoices | Self::CallNotes => Mode::Call,
            Self::Tab => Mode::Tab,
        }
    }
}

fn jobs(mode: Mode) -> Vec<Job> {
    Job::ALL.into_iter().filter(|job| job.mode() == mode).collect()
}

impl Main {
    pub(super) fn models(&self, cx: &mut Context<Self>) -> AnyElement {
        let (look, job) = (self.look, self.job);
        let search = self.searched(cx);
        let mut rows = models::rows(job, self.state(cx).memory);
        rows.retain(|row| models::matches(&row.model.name, &search));
        rows.sort_by_key(|row| Some(&row.model.name) != self.first_model.as_ref());
        let heads = [
            Some(div().flex_1().child("Model")),
            job.score_name().map(|name| div().w(px(SCORE)).text_right().child(name)),
            Some(div().w(px(MEMORY)).text_right().child("Memory")),
            Some(div().w(px(CONTROL))),
        ];
        let heads: Vec<_> = heads.into_iter().flatten().collect();
        let columns = heads.len();
        let header = TableHeader::new("head").child(
            TableRow::new("titles", 1)
                .flex()
                .gap(px(12.))
                .pb(px(6.))
                .text_size(px(CAPTION))
                .text_color(look.secondary)
                .children(heads.into_iter().enumerate().map(|(index, head)| {
                    TableHead::new(("title", index), index + 1)
                        .when(index == 0, |cell| cell.flex_1())
                        .when(index > 0, |cell| cell.flex_none())
                        .child(head)
                })),
        );
        let count = rows.len();
        let body = TableBody::new("models")
            .children(rows.into_iter().enumerate().map(|(index, row)| self.model(index, row, cx)));
        let modes = Mode::ALL;
        let of_mode = jobs(job.mode());
        let filters = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(
                TabBar::new("modes")
                    .segmented()
                    .small()
                    .children(modes.map(Mode::name))
                    .selected_index(modes.iter().position(|mode| *mode == job.mode()).unwrap_or_default())
                    .on_click(cx.listener(move |this, index: &usize, _, cx| this.open_job(jobs(modes[*index])[0], cx))),
            )
            .when(of_mode.len() > 1, |filters| {
                let names: Vec<_> = of_mode.iter().map(|job| job.name()).collect();
                filters.child(
                    TabBar::new("jobs")
                        .segmented()
                        .small()
                        .children(names)
                        .selected_index(of_mode.iter().position(|one| *one == job).unwrap_or_default())
                        .on_click(cx.listener(move |this, index: &usize, _, cx| this.open_job(of_mode[*index], cx))),
                )
            });
        let search = div()
            .flex()
            .gap(px(8.))
            .child(self.search_field())
            .child(push("pick", "Choose for This Mac").on_click(self.sends(Action::PickModels)));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .max_w(px(900.))
            .px(px(28.))
            .pt(px(TOP))
            .pb(px(36.))
            .child(filters)
            .child(search)
            .child(if count > 0 {
                Table::new("table")
                    .accessibility_label("Models")
                    .row_count(count + 1)
                    .column_count(columns)
                    .child(header)
                    .child(body)
                    .into_any_element()
            } else {
                self.nothing("magnifyingglass", "No Results", "").into_any_element()
            })
            .into_any_element()
    }

    fn model(&self, index: usize, row: Row, cx: &App) -> impl IntoElement + use<> {
        let look = self.look;
        let usable = row.fits && row.model.supported;
        let ink = if usable { look.label } else { look.secondary };
        let mut about: Vec<String> = vec![];
        if row.recommended {
            about.push("recommended".into());
        }
        if row.model.languages > 0 {
            about.push(if row.model.languages == 1 {
                "1 language".into()
            } else {
                format!("{} languages", row.model.languages)
            });
        }
        if row.after_pauses {
            about.push("text comes after each pause".into());
        }
        let state = self.state(cx);
        if let Some(package) = row.package.filter(|_| usable) {
            let is_there = state.downloaded.contains(&package);
            let failed = state.download_failed.get(&package).map(|why| why_not(package, *why));
            let size = || format!("{} {}", package.size(), if is_there { "on this Mac" } else { "to download" });
            about.push(failed.unwrap_or_else(size));
        }
        let name = &row.model.name;
        let page = row.model.url.clone().map(|url| {
            Button::new(SharedString::from(format!("page {name}")))
                .ghost()
                .xsmall()
                .child(symbol("arrow.up.right", 9., look.secondary))
                .accessibility_label(format!("{name} on Hugging Face"))
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        let score = row.score.map_or("–".into(), |score| {
            if self.job.counts_errors() { format!("{score:.1}%") } else { format!("{score:.0}") }
        });
        let has_score = self.job.score_name().is_some();
        let memory = if row.gb > 0. { format!("{:.1} GB", row.gb) } else { "–".into() };
        let cell = |column: usize| TableCell::new(("cell", index * 4 + column), column + 1).flex_none();
        TableRow::new(("model", index), index + 2)
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(44.))
            .py(px(6.))
            .border_t_1()
            .border_color(look.divider)
            .text_color(ink)
            .child(
                cell(0).flex_1().min_w_0().child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(look.headline(name.clone()).min_w_0())
                                .children(page),
                        )
                        .when(!about.is_empty(), |text| text.child(look.caption(sentence(about)))),
                ),
            )
            .children(has_score.then(|| cell(1).w(px(SCORE)).text_right().child(score)))
            .child(cell(1 + usize::from(has_score)).w(px(MEMORY)).text_right().child(memory))
            .child(
                cell(2 + usize::from(has_score))
                    .w(px(CONTROL))
                    .flex()
                    .justify_end()
                    .child(self.model_control(&row, usable, state)),
            )
    }

    /// One button that says what a click does, and beside it a way to give the room back.
    fn model_control(&self, row: &Row, usable: bool, state: &State) -> AnyElement {
        let (look, job) = (self.look, self.job);
        let name = &row.model.name;
        let is_built_in = name == BUILT_IN;
        let Some(package) = row.package.filter(|_| !state.later.contains(&job.mode())) else {
            return match is_built_in {
                true if state.chosen.get(&job) == Some(name) => in_use(look),
                true => self.use_model("Use", name),
                false => look.caption("Comes later").into_any_element(),
            };
        };
        if let Some(done) = state.downloading.get(&package) {
            return self.downloading(package, *done).into_any_element();
        }
        let is_there = state.downloaded.contains(&package);
        let button = match () {
            () if state.ready(job) == Some(package) => in_use(look),
            () if !row.model.supported => look.caption("Not supported yet").into_any_element(),
            () if !usable => look.caption("Too big for this Mac").into_any_element(),
            () if is_there => self.use_model("Use", name),
            () if state.download_failed.contains_key(&package) => self.use_model("Try Again", name),
            () => self.use_model("Download", name),
        };
        let delete = state.can_delete(package).then(|| {
            Button::new(SharedString::from(format!("delete {name}")))
                .ghost()
                .xsmall()
                .child(symbol("trash", 11., look.secondary))
                .accessibility_label(format!("Delete {name}"))
                .on_click(self.sends(Action::DeleteModel(package)))
        });
        div().flex().items_center().gap(px(6.)).children(delete).child(button).into_any_element()
    }

    fn use_model(&self, label: &'static str, name: &str) -> AnyElement {
        push(SharedString::from(format!("{label} {name}")), label)
            .accessibility_label(format!("{label} {name}"))
            .on_click(self.sends(Action::UseModel(self.job, name.into())))
            .into_any_element()
    }

    pub(super) fn downloading(&self, package: Package, done: f32) -> Div {
        let name = package.model();
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.look.caption(format!("{:.0}%", done * 100.)))
            .child(
                div().w(px(64.)).child(
                    Progress::new(SharedString::from(format!("progress {name}")))
                        .value(done * 100.)
                        .accessibility_label(format!("Downloading {name}")),
                ),
            )
            .child(
                Button::new(SharedString::from(format!("stop {name}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Close)
                    .accessibility_label(format!("Stop downloading {name}"))
                    .on_click(self.sends(Action::StopDownload(package))),
            )
    }
}

fn in_use(look: Look) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .child(symbol("checkmark.circle.fill", 14., look.green))
        .child("In Use")
        .into_any_element()
}

/// Why a model isn't there, and what would help.
pub(super) fn why_not(package: Package, why: NotThere) -> String {
    match why {
        NotThere::NoRoom(free) => format!("needs {}, and {} is free", package.size(), size(free)),
        NotThere::BrokeOff => "the download stopped".into(),
    }
}

/// Joins facts with commas, and starts with a capital.
fn sentence(facts: Vec<String>) -> String {
    let text = facts.join(", ");
    text[..1].to_uppercase() + &text[1..]
}
