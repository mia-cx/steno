//! The window of one Call: its transcript, its Notes and its documents, in panes that the owner can move.
//!
//! It draws from a [`Page`] of its own, which the Engine keeps up to date with every [`Change`].
mod board;
mod notes;
mod paper;
#[cfg(test)]
mod tests;
mod transcript;

use crate::{
    calls::{Change, Page, Paper, Wish},
    look::{self, Look, field, push, symbol},
    state::{Action, Steno},
    window::day_name,
};
use board::BoardPane;
use gpui_kit::{
    base::{
        Placement,
        dock::{
            DockArea, DockEvent, DockLayout, DockPlacement, InsertTarget, NodeId, PaneRef, PanelId, PanelInfo,
            PanelState, PanelView,
        },
    },
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        dock::{DockSkin, panel_handle},
        input::{Input, InputEvent, InputState},
        popover::Popover,
        theme::ActiveTheme,
    },
    prelude::FluentBuilder,
    *,
};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use notes::NotesPane;
use paper::PaperPane;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use steno_core::{
    SAMPLE_RATE,
    call::{Lost, MutedBy, Phase, Status, Trouble},
    transcript::TurnId,
};
use steno_store::CallId;
use transcript::TranscriptPane;

actions!(panes, [MoveLeft, MoveRight, MoveUp, MoveDown, Stack, NextPane]);

pub const NORMAL: Size<Pixels> = size(px(1020.), px(720.));
pub const SMALLEST: Size<Pixels> = size(px(640.), px(440.));
/// How wide the Notes are at first.
const NOTES: Pixels = px(340.);
const HEADER: Pixels = px(52.);
/// How long a deleted document can be brought back.
const UNDO: Duration = Duration::from_secs(30);

/// Asks the transcript to show where something was said.
struct Jump(TurnId);

/// What the panes have in common: a name, a title and controls beside it. None of them closes.
macro_rules! pane {
    ($type:ty, $name:literal, |$titled:ident| $title:expr, |$this:ident, $cx:ident| $controls:expr) => {
        impl gpui_kit::base::dock::Panel for $type {
            fn panel_name(&self) -> &'static str {
                $name
            }

            fn closable(&self, _: &App) -> bool {
                false
            }

            fn zoomable(&self, _: &App) -> bool {
                false
            }
        }

        impl gpui_kit::component::dock::Panel for $type {
            fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let $titled = self;
                let title = SharedString::from($title);
                // The kit gives its tabs no name for VoiceOver, so the title has it. It stands above the first letter of
                // what is in the pane.
                let label = div().id("title").test_support().role(Role::Label).aria_label(title.clone());
                label.pl(px(8.)).font_weight(FontWeight::SEMIBOLD).child(title)
            }

            fn title_suffix(&mut self, _: &mut Window, $cx: &mut Context<Self>) -> Option<impl IntoElement> {
                let $this = self;
                $controls
            }

            fn zoom_control(&self, _: &App) -> Option<gpui_kit::component::dock::PanelControl> {
                None
            }

            fn inner_padding(&self, _: &App) -> bool {
                false
            }
        }
    };
}
use pane;

impl EventEmitter<Change> for Page {}

type Finish = Box<dyn Fn(&mut App)>;

pub struct CallWindow {
    steno: Steno,
    page: Entity<Page>,
    title: Entity<InputState>,
    /// The owner typed in it, and that isn't sent yet.
    is_title_changed: bool,
    dock: Entity<DockArea>,
    pub transcript: Entity<TranscriptPane>,
    notes: Entity<NotesPane>,
    /// The documents and the whiteboards, by their names.
    papers: BTreeMap<String, (PanelId, FocusHandle)>,
    /// Lets each of those send what the owner is in the middle of.
    finishes: Vec<Finish>,
    /// What the next document or whiteboard should be, while the owner types it.
    asking: Option<Entity<InputState>>,
    saving: Option<Task<()>>,
    /// The document that Undo brings back, until the last one of these is over.
    deleted: Option<(Paper, Task<()>)>,
    _clock: Task<()>,
    _changes: Vec<Subscription>,
}

impl CallWindow {
    pub fn new(steno: Steno, page: Entity<Page>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let transcript = cx.new(|cx| TranscriptPane::new(steno.clone(), page.clone(), cx));
        let notes = cx.new(|cx| NotesPane::new(steno.clone(), page.clone(), cx));
        let (dock, skin) = DockSkin::dock_area("panes", None, window, cx);
        skin.set_toggle_button_visible(false, cx);
        let known: BTreeMap<&str, Arc<dyn PanelView>> =
            [("Transcript", panel_handle(transcript.clone())), ("Notes", panel_handle(notes.clone()))].into();
        let saved = steno.state.read(cx).call_panes.clone().and_then(|panes| layout(&panes, &known, cx));
        let panes = saved.unwrap_or_else(|| {
            let [transcript, notes] =
                ["Transcript", "Notes"].map(|name| DockLayout::tabs().panel_view(known[name].clone(), cx));
            DockLayout::h_split().child(transcript, None).child(notes, Some(NOTES))
        });
        dock.update(cx, |dock, cx| dock.set_center(panes, window, cx));
        let title = page.read(cx).title.clone();
        let title = cx.new(|cx| InputState::new(window, cx).default_value(title));
        let changes = vec![
            cx.subscribe_in(&page, window, |this, _, change: &Change, window, cx| this.changed(change, window, cx)),
            cx.observe(&steno.state, |_, _, cx| cx.notify()),
            cx.subscribe(&notes, |this, _, Jump(turn), cx| {
                this.transcript.update(cx, |transcript, cx| transcript.go_to(*turn, cx));
            }),
            cx.subscribe_in(&title, window, |this, _, event, _, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.save_title(cx),
                InputEvent::Change => this.is_title_changed = true,
                InputEvent::Focus => {}
            }),
            cx.subscribe(&dock, |this, _, event, cx| {
                if matches!(event, DockEvent::LayoutChanged) {
                    this.save_panes(cx);
                }
            }),
        ];
        // The time in the header.
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |this: &mut Self, cx| {
                        if this.is_recording(cx) {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
        });
        let focus = transcript.read(cx).focus_handle(cx);
        let mut this = Self {
            steno,
            page,
            title,
            is_title_changed: false,
            dock,
            transcript,
            notes,
            papers: BTreeMap::new(),
            finishes: Vec::new(),
            asking: None,
            saving: None,
            deleted: None,
            _clock: clock,
            _changes: changes,
        };
        this.add_papers(false, window, cx);
        this.go_to_moment(cx);
        window.focus(&focus, cx);
        this
    }

    fn changed(&mut self, change: &Change, window: &mut Window, cx: &mut Context<Self>) {
        match change {
            Change::Title(title) => {
                window.set_window_title(title);
                // What the owner types now goes before a title that comes from the Notes.
                if !self.title.read(cx).focus_handle(cx).is_focused(window) || !self.is_title_changed {
                    self.title.update(cx, |field, cx| field.set_value(title.clone(), window, cx));
                }
            }
            // A new one comes to the front, because the owner just asked for it.
            Change::Paper(_) => self.add_papers(true, window, cx),
            Change::NoPaper(paper) => self.remove_paper((**paper).clone(), window, cx),
            Change::Opened(_) => self.go_to_moment(cx),
            Change::Status(_)
            | Change::Late(_)
            | Change::WantsNotes(_)
            | Change::Project(_)
            | Change::NotesFailed(_) => {}
            _ => return,
        }
        cx.notify();
    }

    /// Shows the moment that the owner opened the Call at.
    fn go_to_moment(&self, cx: &mut Context<Self>) {
        if let Some(turn) = self.page.read(cx).opens_at {
            self.transcript.update(cx, |transcript, cx| transcript.go_to(turn, cx));
        }
    }

    /// The window closes. Whatever the owner is in the middle of goes to the Engine now.
    pub fn finish(&mut self, cx: &mut Context<Self>) {
        self.finishes.iter().for_each(|finish| finish(cx));
    }

    /// Stacks every document and whiteboard that has no pane yet on the Notes.
    fn add_papers(&mut self, is_shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        let papers = self.page.read(cx).papers.iter().map(|paper| (paper.name.clone(), paper.sheet.board().is_some()));
        for (name, is_board) in papers.collect::<Vec<_>>() {
            if self.papers.contains_key(&name) {
                continue;
            }
            let (steno, page) = (self.steno.clone(), self.page.clone());
            let (id, focus, pane) = if is_board {
                let pane = cx.new(|cx| BoardPane::new(steno, page, name.clone(), cx));
                let weak = pane.downgrade();
                self.finishes.push(Box::new(move |cx| drop(weak.update(cx, |pane, cx| pane.finish_all(cx)))));
                (PanelId::from(pane.entity_id()), focus_of(&pane, cx), panel_handle(pane))
            } else {
                let pane = cx.new(|cx| PaperPane::new(steno, page, name.clone(), cx));
                let weak = pane.downgrade();
                self.finishes.push(Box::new(move |cx| drop(weak.update(cx, |pane, cx| pane.finish(cx)))));
                (PanelId::from(pane.entity_id()), focus_of(&pane, cx), panel_handle(pane))
            };
            let notes = PanelId::from(self.notes.entity_id());
            self.dock.update(cx, |dock, cx| {
                dock.add_panel_view(pane, DockPlacement::Center, None, window, cx);
                if let Some(node) = group_of(dock, notes) {
                    dock.move_panel(id, InsertTarget::Tabs { node, ix: None, activate: is_shown }, window, cx);
                }
            });
            self.papers.insert(name, (id, focus));
        }
    }

    fn remove_paper(&mut self, paper: Paper, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _)) = self.papers.remove(&paper.name) else { return };
        self.dock.update(cx, |dock, cx| {
            let pane = dock.panel(id).and_then(|pane| pane.view().downcast::<PaperPane>().ok());
            pane.into_iter().for_each(|pane| dock.remove_panel(pane, window, cx));
        });
        // The keyboard was on its button.
        window.focus(&focus_of(&self.notes, cx), cx);
        let over = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO).await;
            let _ = this.update(cx, |this, cx| {
                this.deleted = None;
                cx.notify();
            });
        });
        self.deleted = Some((paper, over));
    }

    fn undo(&self, look: Look, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (paper, _) = self.deleted.as_ref()?;
        let what = format!("Deleted “{}”", paper.name.trim_end_matches(".md"));
        let bring_back = cx.listener(|this, _, _, cx| {
            if let Some((paper, _)) = this.deleted.take() {
                this.wish(Wish::KeepDraft(this.page.read(cx).id, Box::new(paper)), cx);
                cx.notify();
            }
        });
        Some(look::undo(look, what, bring_back))
    }

    fn save_title(&mut self, cx: &mut Context<Self>) {
        self.is_title_changed = false;
        let (title, page) = (self.title.read(cx).value().trim().to_owned(), self.page.read(cx));
        if !title.is_empty() && title != page.title {
            let wish = Wish::Title(page.id, title);
            self.wish(wish, cx);
        }
    }

    fn wish(&self, wish: Wish, cx: &mut Context<Self>) {
        self.steno.clone().send(Action::Call(wish), cx);
    }

    /// Keeps where the panes are, for every Call. The first moment of a drag isn't worth keeping.
    fn save_panes(&mut self, cx: &mut Context<Self>) {
        self.saving = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, |this, cx| {
                let panes = this.dock.read(cx).dump(cx).center;
                if this.steno.state.read(cx).call_panes.as_ref() != Some(&panes) {
                    this.steno.clone().send(Action::KeepPanes(panes), cx);
                }
            });
        }));
    }

    /// The pane that has the keyboard, or else the transcript.
    fn current(&self, window: &Window, cx: &App) -> PanelId {
        let has_focus = |handle: FocusHandle| handle.contains_focused(window, cx);
        if has_focus(focus_of(&self.notes, cx)) {
            return PanelId::from(self.notes.entity_id());
        }
        let paper = self.papers.values().find(|(_, focus)| has_focus(focus.clone()));
        paper.map_or(PanelId::from(self.transcript.entity_id()), |(id, _)| *id)
    }

    /// Puts the current pane on one side of the nearest other one.
    fn move_pane(&mut self, to: Placement, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.current(window, cx);
        self.dock.update(cx, |dock, cx| {
            let own = group_of(dock, panel);
            let groups = groups(dock);
            // One of several in its stack leaves that, and the only one goes beside another stack.
            let is_alone = groups.iter().any(|(node, panels)| Some(*node) == own && panels.len() == 1);
            let beside =
                if is_alone { groups.iter().map(|(node, _)| *node).find(|node| Some(*node) != own) } else { own };
            if let Some(node) = beside {
                dock.split_at(node, panel, to, window, cx);
            }
        });
    }

    /// Stacks the current pane on the next one.
    fn stack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.current(window, cx);
        self.dock.update(cx, |dock, cx| {
            let own = group_of(dock, panel);
            if let Some((node, _)) = groups(dock).into_iter().find(|(node, _)| Some(*node) != own) {
                dock.move_panel(panel, InsertTarget::Tabs { node, ix: None, activate: true }, window, cx);
            }
        });
    }

    fn next_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut panes = vec![
            (PanelId::from(self.transcript.entity_id()), focus_of(&self.transcript, cx)),
            (PanelId::from(self.notes.entity_id()), focus_of(&self.notes, cx)),
        ];
        panes.extend(self.papers.values().cloned());
        let current = self.current(window, cx);
        let next = panes.iter().position(|(id, _)| *id == current).map_or(0, |at| (at + 1) % panes.len());
        let (id, focus) = panes.swap_remove(next);
        self.dock.update(cx, |dock, cx| dock.select_panel(id, window, cx));
        window.focus(&focus, cx);
    }

    fn is_recording(&self, cx: &App) -> bool {
        self.page.read(cx).status.as_ref().is_some_and(|status| status.phase == Phase::Recording)
    }

    fn header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let status = self.page.read(cx).status.clone();
        let recording = status.as_ref().filter(|status| status.phase == Phase::Recording);
        let mute = recording.filter(|status| status.offers_mute).map(|status| {
            let is_muted = status.muted_by == Some(MutedBy::Steno);
            push("mute", if is_muted { "Unmute" } else { "Mute" })
                // Both words take the same room.
                .w(px(76.))
                .accessibility_label(if is_muted { "Unmute in Steno" } else { "Mute in Steno" })
                .on_click(cx.listener(move |this, _, _, cx| this.wish(Wish::Mute(!is_muted), cx)))
        });
        let end = recording.map(|_| {
            push("end", "End Call").primary().on_click(cx.listener(|this, _, _, cx| this.wish(Wish::Stop, cx)))
        });
        let title = Input::new(&self.title).small().appearance(false).aria_label("Title of the call");
        let title = title.h(px(20.)).px_0().text_size(px(look::BODY)).font_weight(FontWeight::SEMIBOLD);
        div()
            .id("header")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(HEADER)
            // The window's own buttons are on the left.
            .pl(px(84.))
            .pr(px(12.))
            .border_b_1()
            .border_color(look.divider)
            .window_control_area(WindowControlArea::Drag)
            .child(div().flex_1().min_w_0().flex().flex_col().child(title).child(self.line(status.as_ref(), cx)))
            .child(self.new_paper(cx))
            .children(mute)
            .children(end)
    }

    /// The one line under the title. It says how long the Call takes, and the most important thing that is wrong.
    fn line(&self, status: Option<&Status>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = Look::of(cx);
        let page = self.page.read(cx);
        let Shown { text, sign, button } = shown(status, page);
        let microphone = status.and_then(microphone).map(|(sign, says)| {
            let sign = symbol(sign, 12., look.secondary);
            div().id("microphone").test_support().flex_none().role(Role::Image).aria_label(says).child(sign)
        });
        let time = match status {
            Some(status) if status.phase == Phase::Recording => {
                Some(running(page.started_at.elapsed().unwrap_or_default()))
            }
            Some(status) if status.phase != Phase::Complete => None,
            _ => Some(when(page)),
        };
        let is_live = status.is_some_and(|status| status.phase == Phase::Recording);
        let button = button.map(|button| match button {
            Fix::Remind => link("sentence", "Copy Sentence", look).on_click(copy_sentence(&self.steno)),
            Fix::Permission => {
                link("permission", "Open Setup", look).on_click(|_, _, cx| crate::open(crate::Page::Setup, cx))
            }
        });
        div()
            .id("status")
            .role(Role::Status)
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(18.))
            .overflow_hidden()
            .when(is_live, |line| line.child(div().flex_none().size(px(7.)).rounded_full().bg(cx.theme().danger)))
            .children(time.map(|time| look.caption(time).flex_none()))
            .children(microphone)
            .children(sign.map(|sign| symbol(sign, 12., look.secondary)))
            .children((!text.is_empty()).then(|| look.caption(text).truncate()))
            .children(button)
    }

    /// Asks in one line what the document or whiteboard should be. Without a model for it, it leads to where that is chosen.
    fn new_paper(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let on_change = view.clone();
        Popover::new("new paper")
            .anchor(Anchor::TopRight)
            .trigger(push("new", "New"))
            .open(self.asking.is_some())
            .on_open_change(move |is_open, window, cx| {
                on_change.update(cx, |this, cx| {
                    this.asking = is_open.then(|| {
                        let field =
                            cx.new(|cx| InputState::new(window, cx).placeholder("A mail to Sam with what we decided"));
                        field.update(cx, |field, cx| field.focus(window, cx));
                        cx.subscribe_in(&field, window, |this, _, event, _, cx| {
                            if matches!(event, InputEvent::PressEnter { .. }) {
                                this.make(Wish::Draft, cx);
                            }
                        })
                        .detach();
                        field
                    });
                    cx.notify();
                });
            })
            .content(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    let Some(asked) = this.asking.clone() else { return div() };
                    let all = div().flex().items_center().gap(px(8.)).text_size(px(look::BODY));
                    let Some(agent) = this.steno.state.read(cx).drafts else {
                        let choose = push("choose", "Choose One").primary().on_click(cx.listener(|this, _, _, cx| {
                            this.asking = None;
                            crate::open(crate::Page::Settings, cx);
                        }));
                        return all
                            .child("Drafts and whiteboards need Claude Code, Codex or your own key.")
                            .child(choose);
                    };
                    let draw = push("whiteboard", "Whiteboard")
                        .on_click(cx.listener(|this, _, _, cx| this.make(Wish::Board, cx)));
                    let write = push("draft", "Draft")
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| this.make(Wish::Draft, cx)));
                    let ask = all.child(field(&asked, "What should it be?")).child(draw).child(write);
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .w(px(480.))
                        .child(ask)
                        .children(agent.is_harness().then(|| this.project(agent.name(), cx)))
                })
            })
    }

    /// The folder that drafts may read. Nothing can hide what is in its files, so it says who gets them.
    fn project(&self, agent: &str, cx: &mut Context<Self>) -> Div {
        let project = self.page.read(cx).project.clone();
        let choose = push("project", "Choose Folder…").on_click(cx.listener(|this, _, _, cx| this.choose_project(cx)));
        let detail = format!("{agent} gets its files as they are, private details too");
        let Some(project) = project else {
            return Look::of(cx).row("Let drafts read a project folder", detail, [choose.into_any_element()]);
        };
        let name = project.path.file_name().unwrap_or(project.path.as_os_str()).to_string_lossy().into_owned();
        let stop = push("no project", "Stop").accessibility_label(format!("Stop letting drafts read {name}"));
        let stop = stop.on_click(cx.listener(|this, _, _, cx| this.set_project(None, cx)));
        let detail = if project.is_missing { "It can't be read, so drafts are made without it".into() } else { detail };
        Look::of(cx).row(
            format!("Drafts can read {name}"),
            detail,
            [stop.into_any_element(), choose.into_any_element()],
        )
    }

    fn set_project(&self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        let wish = Wish::SetProject(self.page.read(cx).id, folder);
        self.wish(wish, cx);
        cx.notify();
    }

    fn choose_project(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: false, directories: true, multiple: false, prompt: None };
        // The panel of macOS can close this, and what they typed has to be there after it.
        let (folders, asked) = (cx.prompt_for_paths(options), self.asking.clone());
        cx.spawn(async move |this, cx| {
            let folders = folders.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = this.asking.take().or(asked);
                if let Ok(Ok(Some(folders))) = folders {
                    this.set_project(folders.into_iter().next(), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn make(&mut self, wish: fn(CallId, String) -> Wish, cx: &mut Context<Self>) {
        let Some(asked) = self.asking.as_ref().map(|asked| asked.read(cx).value().trim().to_owned()) else { return };
        if asked.is_empty() || self.steno.state.read(cx).drafts.is_none() {
            return;
        }
        self.asking = None;
        let wish = wish(self.page.read(cx).id, asked);
        self.wish(wish, cx);
        cx.notify();
    }
}

impl Render for CallWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        div()
            .id("call")
            .key_context("Call")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(look.window)
            .text_color(look.label)
            .text_size(px(look::BODY))
            .line_height(px(17.))
            .on_action(cx.listener(|this, _: &MoveLeft, window, cx| this.move_pane(Placement::Left, window, cx)))
            .on_action(cx.listener(|this, _: &MoveRight, window, cx| this.move_pane(Placement::Right, window, cx)))
            .on_action(cx.listener(|this, _: &MoveUp, window, cx| this.move_pane(Placement::Top, window, cx)))
            .on_action(cx.listener(|this, _: &MoveDown, window, cx| this.move_pane(Placement::Bottom, window, cx)))
            .on_action(cx.listener(|this, _: &Stack, window, cx| this.stack(window, cx)))
            .on_action(cx.listener(|this, _: &NextPane, window, cx| this.next_pane(window, cx)))
            .child(self.header(cx))
            .child(div().flex_1().min_h_0().child(self.dock.clone()))
            .children(self.undo(look, cx))
    }
}

/// What the line under the title says beside the time.
struct Shown {
    text: String,
    sign: Option<&'static str>,
    button: Option<Fix>,
}

enum Fix {
    Remind,
    Permission,
}

/// What happens to the owner's voice, whatever else there is to say. It stands beside the time.
fn microphone(status: &Status) -> Option<(&'static str, &'static str)> {
    let is_on = status.phase == Phase::Recording;
    is_on.then_some(match status.muted_by {
        None => ("mic.fill", "Your microphone is in the call"),
        Some(_) => ("mic.slash.fill", "Your microphone is not in the call"),
    })
}

/// The most important thing to know about a Call now, and nothing when all is well.
fn shown(status: Option<&Status>, page: &Page) -> Shown {
    let nothing = Shown { text: String::new(), sign: None, button: None };
    let full = "The disk is full, so nothing new is kept";
    let Some(status) = status.filter(|_| !page.is_late) else {
        let text = match () {
            () if page.is_late => full,
            () if page.wants_notes => "The Notes aren't made yet",
            () => "",
        };
        return Shown { text: text.into(), sign: page.is_late.then_some("exclamationmark.triangle"), ..nothing };
    };
    let app = page.sources.iter().find(|source| !source.is_owner).map_or("the app", |source| &source.name);
    let warning = |text: String| Shown { text, sign: Some("exclamationmark.triangle"), button: None };
    let has = |trouble: Trouble| status.trouble.contains(&trouble);
    let lost = status.trouble.iter().find_map(|trouble| match trouble {
        Trouble::Lost(source, why) => Some((page.source(*source).is_some_and(|source| source.is_owner), *why)),
        _ => None,
    });
    if has(Trouble::DiskFull) {
        return warning(full.into());
    }
    if let Some((is_owner, why)) = lost {
        return match why {
            Lost::NoPermission => Shown { button: Some(Fix::Permission), ..warning("Steno may not record".into()) },
            Lost::AppQuit => warning(format!("{app} isn't open")),
            Lost::NoSound if is_owner => warning("No sound from the microphone".into()),
            Lost::NoSound => warning(format!("No sound from {app}")),
        };
    }
    if status.phase == Phase::Complete {
        let text = if has(Trouble::NotesUnfinished) { "The Notes aren't finished" } else { "Some words are missing" };
        return warning(text.into());
    }
    if has(Trouble::WordsMissing) {
        return warning("The speech model stopped. The sound is kept, and Steno tries again.".into());
    }
    if status.phase != Phase::Recording {
        let text = match status.phase {
            Phase::Tidying => "Finishing the Notes…",
            _ => "Writing down the last words…",
        };
        return Shown { text: text.into(), ..nothing };
    }
    let button = (status.reminds && page.end() > 0).then_some(Fix::Remind);
    let muted = |text: String, button| Shown { text, button, ..nothing };
    match status.muted_by {
        Some(MutedBy::Steno) => return muted("Muted".into(), button),
        Some(MutedBy::App) => return muted(format!("Muted in {app}"), button),
        Some(MutedBy::Dictation) => return muted("Muted while you dictate".into(), button),
        None => {}
    }
    if button.is_some() {
        return muted("Tell everyone that you're writing this down".into(), button);
    }
    if has(Trouble::MuteUnknown) {
        return Shown { text: format!("Steno can't see when you're muted in {app}"), ..nothing };
    }
    nothing
}

/// The day, the time and how long it took.
fn when(page: &Page) -> String {
    let began =
        Timestamp::try_from(page.started_at).unwrap_or(Timestamp::UNIX_EPOCH).to_zoned_datetime(TimeZone::system());
    let day = day_name(began.date(), ZonedDateTime::now().date());
    let minutes = (page.end() / u64::from(SAMPLE_RATE) + 30) / 60;
    format!("{day} {}, {} min", began.strftime("%H:%M"), minutes.max(1))
}

/// A moment in a Call.
pub fn clock(moment: u64) -> String {
    running(Duration::from_secs(moment / u64::from(SAMPLE_RATE)))
}

pub fn running(time: Duration) -> String {
    let (hours, minutes, seconds) = (time.as_secs() / 3600, time.as_secs() / 60 % 60, time.as_secs() % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

fn focus_of(pane: &impl Focusable, cx: &App) -> FocusHandle {
    pane.focus_handle(cx)
}

/// Blue words that do something.
fn link(id: impl Into<ElementId>, label: impl Into<SharedString>, look: Look) -> Button {
    let label = label.into();
    let words = look.caption(label.clone()).text_color(look.accent_ink);
    Button::new(id).text().xsmall().h(px(17.)).px_0().flex_none().accessibility_label(label).child(words)
}

/// Copies the sentence about the recording. That is all that the reminder is for, so then it is gone.
fn copy_sentence(steno: &Steno) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let steno = steno.clone();
    move |_, _, cx| {
        let sentence = steno.state.read(cx).sentence().to_owned();
        cx.write_to_clipboard(ClipboardItem::new_string(sentence));
        steno.send(Action::Call(Wish::Reminded), cx);
    }
}

/// The stack of tabs that holds this pane.
fn group_of(dock: &DockArea, panel: PanelId) -> Option<NodeId> {
    dock.layout(DockPlacement::Center)?.find_panel_node(panel)
}

fn groups(dock: &DockArea) -> Vec<(NodeId, Vec<PanelId>)> {
    let Some(tree) = dock.layout(DockPlacement::Center) else { return Vec::new() };
    let nodes = tree.node_ids().into_iter().filter_map(|id| match tree.find_node(id)?.kind() {
        PaneRef::Tabs { panels, .. } => Some((id, panels.to_vec())),
        PaneRef::Split { .. } => None,
    });
    nodes.collect()
}

/// The panes as they were kept. Those that this Call doesn't have are left out, and nothing comes when one is missing.
fn layout(kept: &PanelState, known: &BTreeMap<&str, Arc<dyn PanelView>>, cx: &App) -> Option<DockLayout> {
    fn build(
        kept: &PanelState,
        known: &BTreeMap<&str, Arc<dyn PanelView>>,
        found: &mut usize,
        cx: &App,
    ) -> Option<DockLayout> {
        match &kept.info {
            PanelInfo::Stack { sizes, axis } => {
                let split = if *axis == 0 { DockLayout::h_split() } else { DockLayout::v_split() };
                let children: Vec<_> = kept
                    .children
                    .iter()
                    .enumerate()
                    .filter_map(|(at, child)| Some((build(child, known, found, cx)?, sizes.get(at).copied())))
                    .collect();
                (!children.is_empty())
                    .then(|| children.into_iter().fold(split, |split, (child, size)| split.child(child, size)))
            }
            PanelInfo::Tabs { active_index } => {
                let panels: Vec<_> =
                    kept.children.iter().filter_map(|child| known.get(child.panel_name.as_str())).collect();
                *found += panels.len();
                let tabs = |tabs: DockLayout, panel: &Arc<dyn PanelView>| tabs.panel_view(panel.clone(), cx);
                (!panels.is_empty())
                    .then(|| panels.into_iter().fold(DockLayout::tabs(), tabs).active_index(*active_index))
            }
            PanelInfo::Panel(_) => None,
        }
    }
    let mut found = 0;
    build(kept, known, &mut found, cx).filter(|_| found == known.len())
}

pub fn bind_keys(cx: &mut App) {
    transcript::bind_keys(cx);
    board::bind_keys(cx);
    paper::bind_keys(cx);
    let here = Some("Call");
    cx.bind_keys([
        KeyBinding::new("ctrl-cmd-left", MoveLeft, here),
        KeyBinding::new("ctrl-cmd-right", MoveRight, here),
        KeyBinding::new("ctrl-cmd-up", MoveUp, here),
        KeyBinding::new("ctrl-cmd-down", MoveDown, here),
        KeyBinding::new("ctrl-cmd-s", Stack, here),
        KeyBinding::new("ctrl-tab", NextPane, here),
    ]);
}
