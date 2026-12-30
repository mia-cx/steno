//! A document that the owner asked for. A model writes it, and the owner can change every word.
use super::{Look, pane};
use crate::{
    calls::{Change, Page, Paper, Wish, Work},
    look::{BODY, push},
    state::{Action, Steno},
};
use gpui_kit::{
    base::dock::PanelEvent,
    component::{
        Sizable,
        button::Button,
        clipboard::Clipboard,
        input::{InputEvent, Textarea, TextareaState},
        scroll::ScrollableElement,
        text::{TextView, TextViewStyle},
    },
    prelude::FluentBuilder,
    *,
};
use objc2::MainThreadMarker;
use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
};

pub struct PaperPane {
    steno: Steno,
    page: Entity<Page>,
    name: String,
    /// The text while the owner changes it.
    editor: Option<(Entity<TextareaState>, Subscription)>,
    /// The last PDF didn't get to its place.
    has_no_pdf: bool,
    focus: FocusHandle,
    _changes: Subscription,
}

impl PaperPane {
    pub fn new(steno: Steno, page: Entity<Page>, name: String, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(&page, |this, _, change: &Change, cx| {
            if matches!(change, Change::Opened(_)) || matches!(change, Change::Paper(paper) if paper.name == this.name)
            {
                cx.notify();
            }
        });
        Self { steno, page, name, editor: None, has_no_pdf: false, focus: cx.focus_handle(), _changes: changes }
    }

    fn paper<'a>(&self, cx: &'a App) -> Option<&'a Paper> {
        self.page.read(cx).papers.iter().find(|paper| paper.name == self.name)
    }

    /// What the owner sees of it. The Engine gets the last letters a moment later.
    fn text(&self, cx: &App) -> String {
        match &self.editor {
            Some((editor, _)) => editor.read(cx).value().to_string(),
            None => self.paper(cx).map(|paper| paper.sheet.text()).unwrap_or_default(),
        }
    }

    /// The same as macOS lays it out for paper.
    fn for_paper(&self, cx: &App) -> String {
        html(&self.text(cx))
    }

    fn heading(&self) -> SharedString {
        self.name.trim_end_matches(".md").to_owned().into()
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text(cx);
        let editor = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        // Every change is kept at once, so closing the window loses nothing.
        let typed = cx.subscribe(&editor, |this, editor, event, cx| {
            if matches!(event, InputEvent::Change) {
                let (call, text) = (this.page.read(cx).id, editor.read(cx).value().to_string());
                this.steno.clone().send(Action::Call(Wish::EditDraft(call, this.name.clone(), text)), cx);
            }
        });
        self.editor = Some((editor, typed));
        cx.notify();
    }

    fn save_pdf(&mut self, cx: &mut Context<Self>) {
        let html = self.for_paper(cx);
        let home = std::env::home_dir().unwrap_or_default();
        let path = cx.prompt_for_new_path(&home, Some(&format!("{}.pdf", self.heading())));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = path.await else { return };
            // Not inside an update, because macOS lets other events in while it does this.
            let pdf = MainThreadMarker::new().and_then(|mtm| steno_mac::pdf::make(&html, mtm));
            let is_saved = pdf.is_some_and(|pdf| put(&path, &pdf).is_ok());
            let _ = this.update(cx, |this, cx| {
                this.has_no_pdf = !is_saved;
                cx.notify();
            });
        })
        .detach();
    }

    fn controls(&self, cx: &mut Context<Self>) -> Option<Div> {
        let paper = self.paper(cx)?;
        let (look, text) = (Look::of(cx), self.text(cx));
        let is_writing = matches!(paper.work, Work::Waits | Work::Runs);
        let button = |id: &'static str, label| Button::new(id).xsmall().text_size(px(BODY)).label(label);
        let edit = match self.editor {
            None => button("edit", "Edit").on_click(cx.listener(|this, _, window, cx| this.edit(window, cx))),
            Some(_) => button("done", "Done").on_click(cx.listener(|this, _, _, cx| {
                this.editor = None;
                cx.notify();
            })),
        };
        let controls = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .pr(px(4.))
            .when(is_writing, |all| all.child(look.caption("Writing…")));
        let has_text = !text.is_empty();
        (has_text || is_writing).then(|| {
            controls
                .when(has_text, |all| {
                    all.child(Clipboard::new("copy draft").xsmall().accessibility_label("Copy the draft").value(text))
                        .child(edit)
                })
                .when(has_text && !is_writing, |all| {
                    let save = button("pdf", "PDF").accessibility_label("Save as PDF");
                    all.child(save.on_click(cx.listener(|this, _, _, cx| this.save_pdf(cx))))
                })
        })
    }
}

/// Writes it beside the old file, which then makes room for it. So a full disk costs nothing.
fn put(path: &Path, content: &[u8]) -> io::Result<()> {
    let beside = path.with_file_name(format!(".steno-{}.pdf", std::process::id()));
    let written = File::create(&beside).and_then(|mut file| {
        file.write_all(content)?;
        file.sync_all()
    });
    let result = written.and_then(|()| fs::rename(&beside, path));
    if result.is_err() {
        let _ = fs::remove_file(&beside);
    }
    result
}

/// Pictures stay out, because loading one would tell its server something.
fn html(text: &str) -> String {
    let constructs = markdown::Constructs { label_start_image: false, ..markdown::Constructs::gfm() };
    let options = markdown::Options {
        parse: markdown::ParseOptions { constructs, ..markdown::ParseOptions::gfm() },
        ..markdown::Options::gfm()
    };
    markdown::to_html_with_options(text, &options).expect("only MDX can be wrong")
}

impl EventEmitter<PanelEvent> for PaperPane {}

impl Focusable for PaperPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pane!(PaperPane, "Draft", |this| this.heading(), |this, cx| this.controls(cx));

impl Render for PaperPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = div().id("draft").role(Role::Region).aria_label(self.heading()).track_focus(&self.focus).size_full();
        if let Some((editor, _)) = &self.editor {
            let editor =
                Textarea::new(editor).appearance(false).h_full().text_size(px(BODY)).aria_label("Text of the draft");
            return all.px(px(8.)).pb(px(8.)).child(editor).into_any_element();
        }
        let Some(paper) = self.paper(cx) else { return all.into_any_element() };
        let failed = (paper.work == Work::Failed).then(|| {
            let again = Wish::DraftAgain(self.page.read(cx).id, self.name.clone());
            let steno = self.steno.clone();
            let again =
                push("again", "Try Again").on_click(move |_, _, cx| steno.send(Action::Call(again.clone()), cx));
            Look::of(cx).row("It couldn't be written", "", [again.into_any_element()])
        });
        let no_pdf = self.has_no_pdf.then(|| {
            let again = push("pdf again", "Try Again").on_click(cx.listener(|this, _, _, cx| this.save_pdf(cx)));
            Look::of(cx).row("The PDF couldn't be saved", "", [again.into_any_element()])
        });
        let text = TextView::markdown("text", paper.sheet.text()).selectable(true);
        // A heading as large as the kit's shouts in a pane.
        let text =
            text.style(TextViewStyle::default().heading_font_size(|level, _| px(if level == 1 { 17. } else { 14. })));
        let page = div().flex().flex_col().gap(px(12.)).px(px(20.)).pt(px(10.)).pb(px(20.)).max_w(px(720.));
        all.overflow_y_scrollbar().child(page.children(failed).children(no_pdf).child(text)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Running, call_window::tests::screen, made_up::Disk};
    use core::prelude::v1::test;

    #[gpui_kit::test]
    fn a_pdf_has_the_letters_that_the_engine_does_not_have_yet(cx: &mut TestAppContext) {
        let shown = screen("call-draft", cx);
        shown.step(cx, |window, cx| {
            let (steno, page) = (cx.global::<Running>().steno.clone(), shown.page.clone());
            let name = page.read(cx).papers[0].name.clone();
            let pane = cx.new(|cx| PaperPane::new(steno, page, name, cx));
            pane.update(cx, |pane, cx| {
                pane.edit(window, cx);
                let (editor, _) = pane.editor.as_ref().unwrap();
                editor.update(cx, |editor, cx| editor.set_value("Bring *gloves*", window, cx));
                assert!(pane.for_paper(cx).contains("Bring <em>gloves</em>"), "{}", pane.for_paper(cx));
            });
        });
    }

    #[test]
    fn a_file_that_does_not_fit_costs_nothing() {
        let disk = Disk::new();
        let path = disk.path().join("plan.pdf");
        put(&path, b"the first").unwrap();
        put(&path, b"the second").unwrap();
        disk.fill();
        assert!(put(&path, &[1; 1 << 20]).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"the second");
        let names = || fs::read_dir(disk.path()).unwrap().map(|entry| entry.unwrap().file_name());
        let ours: Vec<_> = names().filter(|name| name.to_string_lossy().contains("pdf")).collect();
        assert_eq!(ours, ["plan.pdf"], "nothing else is left");
    }

    /// macOS loads whatever this names, so it may name nothing.
    #[test]
    fn a_document_for_paper_loads_nothing() {
        let text = "# Plan\n\n![a cat](https://example.com/cat.png?who=sam)\n\n<img src='https://example.com/x'>\n\n\
            <script src='https://example.com/x'></script>\n\n| a | b |\n| - | - |\n| 1 | **2** |\n";
        let html = html(text);
        assert!(!html.contains("<img") && !html.contains("<script"), "{html}");
        assert!(["<h1>Plan</h1>", "<table>", "<strong>2</strong>", "a cat"].iter().all(|part| html.contains(part)));
    }
}
