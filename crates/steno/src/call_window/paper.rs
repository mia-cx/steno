//! A document that the owner asked for. A model writes it, and the owner can change every word.
use super::{Look, pane};
use crate::{
    calls::{Change, ForT3Code, Page, Paper, Wish, Work},
    look::{BODY, push, symbol},
    state::{Action, Steno},
    t3_code,
};
use gpui_kit::{
    base::dock::PanelEvent,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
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
    fs::Permissions,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::Arc,
};
use steno_store::CallId;

actions!(paper, [Done]);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Done, Some("DraftText"))]);
}

pub struct PaperPane {
    steno: Steno,
    page: Entity<Page>,
    name: String,
    /// The text while the owner changes it.
    editor: Option<(Entity<TextareaState>, Subscription)>,
    /// The last PDF didn't get to its place.
    has_no_pdf: bool,
    /// The text was too long for T3 Code's link.
    is_on_clipboard: bool,
    focus: FocusHandle,
    _changes: [Subscription; 2],
}

impl PaperPane {
    pub fn new(steno: Steno, page: Entity<Page>, name: String, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(&page, |this, _, change: &Change, cx| {
            if let Change::ForT3Code(name, text) = change
                && *name == this.name
            {
                this.open_t3_code(text, cx);
            }
            if matches!(change, Change::Opened(_)) || matches!(change, Change::Paper(paper) if paper.name == this.name)
            {
                cx.notify();
            }
        });
        // Its Engine would wait for the end of the edit for ever.
        let gone = cx.on_release(|this, cx| this.finish(cx));
        let _changes = [changes, gone];
        Self {
            steno,
            page,
            name,
            editor: None,
            has_no_pdf: false,
            is_on_clipboard: false,
            focus: cx.focus_handle(),
            _changes,
        }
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

    fn wish(&self, wish: impl FnOnce(CallId, String) -> Wish, cx: &mut App) {
        self.steno.send(Action::Call(wish(self.page.read(cx).id, self.name.clone())), cx);
    }

    /// The owner is done, or the window closes.
    pub fn finish(&mut self, cx: &mut App) {
        if self.editor.take().is_some() {
            self.wish(Wish::End, cx);
        }
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text(cx);
        // From here on, no model changes the text under the editor.
        self.wish(|call, name| Wish::Begin(call, name, String::new()), cx);
        let editor = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        // Every change is kept at once, so closing the window loses nothing.
        let typed = cx.subscribe(&editor, |this, editor, event, cx| {
            if matches!(event, InputEvent::Change) {
                let text = editor.read(cx).value().to_string();
                this.wish(|call, name| Wish::EditDraft(call, name, text), cx);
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

    fn open_t3_code(&mut self, ForT3Code { title, text }: &ForT3Code, cx: &mut Context<Self>) {
        let whole = t3_code::link(text);
        self.is_on_clipboard = whole.is_none();
        cx.notify();
        // T3 Code opens nothing without a text, so then it gets the title.
        let Some(link) = whole.or_else(|| t3_code::link(&format!("{title}:"))) else { return };
        // A script that drives Steno leaves other apps and the clipboard alone.
        if crate::is_driven() {
            return;
        }
        if self.is_on_clipboard {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        }
        cx.open_url(&link);
    }

    /// Its own line at the bottom, because the one with the title has no room for a name that says what it does.
    fn t3_code(&self, cx: &mut Context<Self>) -> Div {
        let look = Look::of(cx);
        let open = push("t3 code", "Open in T3 Code").flex_none();
        let open = open.on_click(cx.listener(|this, _, _, cx| this.wish(Wish::OpenInT3Code, cx)));
        let on_clipboard = self.is_on_clipboard.then(|| {
            let text = "It's too long for a link, so paste it there from the clipboard";
            // Without this much room beside the button, it goes under that.
            let shown = div().id("on the clipboard").test_support().flex_1().min_w(px(150.));
            shown.role(Role::Status).aria_label(text).child(look.caption(text))
        });
        let line = div().flex_none().flex().flex_wrap().items_center().gap(px(8.)).px(px(12.)).py(px(8.));
        line.border_t_1().border_color(look.divider).child(open).children(on_clipboard)
    }

    fn controls(&self, cx: &mut Context<Self>) -> Option<Div> {
        let paper = self.paper(cx)?;
        let (look, text) = (Look::of(cx), self.text(cx));
        let is_writing = matches!(paper.work, Work::Waits | Work::Runs);
        let button = |id: &'static str, label| Button::new(id).xsmall().text_size(px(BODY)).label(label);
        let edit = match self.editor {
            None => button("edit", "Edit").on_click(cx.listener(|this, _, window, cx| this.edit(window, cx))),
            Some(_) => button("done", "Done").on_click(cx.listener(|this, _, _, cx| {
                this.finish(cx);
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
        // One without a text can still get one, and an editor always has its end.
        let can_edit = has_text || self.editor.is_some() || !is_writing;
        let (steno, delete) = (self.steno.clone(), Wish::DeleteDraft(self.page.read(cx).id, self.name.clone()));
        let delete = Button::new("delete draft")
            .ghost()
            .xsmall()
            .child(symbol("trash", 12., look.secondary))
            .accessibility_label("Delete the draft")
            .on_click(move |_, _, cx| steno.send(Action::Call(delete.clone()), cx));
        Some(
            controls
                .when(has_text, |all| {
                    all.child(Clipboard::new("copy draft").xsmall().accessibility_label("Copy the draft").value(text))
                })
                .when(can_edit, |all| all.child(edit))
                .when(has_text && !is_writing, |all| {
                    let save = button("pdf", "PDF").accessibility_label("Save as PDF");
                    all.child(save.on_click(cx.listener(|this, _, _, cx| this.save_pdf(cx))))
                })
                .child(delete),
        )
    }
}

/// Writes it beside the old file, which then makes room for it. So a full disk costs nothing.
pub(super) fn put(path: &Path, content: &[u8]) -> io::Result<()> {
    // Others may read it as far as the owner's own rule for new files says.
    let mut new = tempfile::Builder::new();
    let mut beside = new.permissions(Permissions::from_mode(0o666)).tempfile_in(path.with_file_name(""))?;
    beside.write_all(content)?;
    beside.as_file().sync_all()?;
    beside.persist(path)?;
    Ok(())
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
            let done = cx.listener(|this, _: &Done, window, cx| {
                this.finish(cx);
                window.focus(&this.focus, cx);
                cx.notify();
            });
            let all = all.key_context("DraftText").on_action(done);
            return all.px(px(8.)).pb(px(8.)).child(editor).into_any_element();
        }
        let Some(paper) = self.paper(cx) else { return all.into_any_element() };
        let failed = if let Work::Failed(why) = paper.work { Some(why) } else { None };
        let failed = failed.map(|why| {
            let again = Wish::DraftAgain(self.page.read(cx).id, self.name.clone());
            let steno = self.steno.clone();
            let again =
                push("again", "Try Again").on_click(move |_, _, cx| steno.send(Action::Call(again.clone()), cx));
            Look::of(cx).row("It couldn't be written", why.why(), [again.into_any_element()])
        });
        let no_project = paper
            .misses_project
            .then(|| Look::of(cx).row("The project folder can't be read", "This was made without it", []));
        let no_pdf = self.has_no_pdf.then(|| {
            let again = push("pdf again", "Try Again").on_click(cx.listener(|this, _, _, cx| this.save_pdf(cx)));
            Look::of(cx).row("The PDF couldn't be saved", "", [again.into_any_element()])
        });
        // A document can come from somebody else, and loading its pictures would tell their server something.
        let nothing = |_: &SharedUri| ImageSource::Custom(Arc::new(|_, _| None));
        let text = TextView::markdown("text", paper.sheet.text()).selectable(true).image_source(nothing);
        // A heading as large as the kit's shouts in a pane.
        let text =
            text.style(TextViewStyle::default().heading_font_size(|level, _| px(if level == 1 { 17. } else { 14. })));
        let page = div().flex().flex_col().gap(px(12.)).px(px(20.)).pt(px(10.)).pb(px(20.)).max_w(px(720.));
        let sheet = div().id("sheet").flex_1().min_h_0().overflow_y_scrollbar();
        // A thread gets nothing that isn't done.
        let is_done = paper.work == Work::Done && !paper.sheet.text().is_empty();
        let t3_code = (is_done && self.steno.state.read(cx).has_t3_code).then(|| self.t3_code(cx));
        all.flex()
            .flex_col()
            .child(sheet.child(page.children(failed).children(no_project).children(no_pdf).child(text)))
            .children(t3_code)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Running, call_window::tests::screen, calls::Sheet, made_up::Disk};
    use core::prelude::v1::test;
    use std::{
        fs,
        sync::atomic::{AtomicUsize, Ordering},
    };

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

    /// Even when somebody gives the app a way to load something one day.
    #[gpui_kit::test]
    fn a_document_on_the_screen_loads_nothing(cx: &mut TestAppContext) {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let client = http_client::FakeHttpClient::create(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            async { Ok(http_client::Response::new(Default::default())) }
        });
        cx.update(|cx| cx.set_http_client(client));
        let shown = screen("call-draft", cx);
        let (steno, page) = (cx.update(|cx| cx.global::<Running>().steno.clone()), shown.page.clone());
        let name = page.update(cx, |page, _| {
            let mut paper = page.papers[0].clone();
            let Sheet::Document(draft) = &mut paper.sheet else { panic!("no document") };
            draft.edit("Look: ![a cat](https://example.com/cat.png?who=sam)\n\n![](https://example.com/2.png)");
            page.apply(Change::Paper(paper.clone().into()));
            paper.name
        });
        cx.add_window(|_, cx| PaperPane::new(steno, page, name, cx));
        cx.run_until_parked();
        assert_eq!(asked.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_file_that_does_not_fit_costs_nothing() {
        let disk = Disk::new();
        let path = disk.path().join("plan.pdf");
        put(&path, b"the first").unwrap();
        put(&path, b"the second").unwrap();
        fs::write(disk.path().join("other"), "").unwrap();
        disk.fill();
        assert!(put(&path, &[1; 1 << 20]).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"the second");
        let names = || fs::read_dir(disk.path()).unwrap().map(|entry| entry.unwrap().file_name());
        assert!(names().all(|name| !name.to_string_lossy().starts_with(".tmp")), "nothing else is left");
        let mode = |name| fs::metadata(disk.path().join(name)).unwrap().permissions().mode();
        assert_eq!(mode("plan.pdf"), mode("other"), "others may read it like any new file");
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
