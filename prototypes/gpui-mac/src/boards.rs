//! Check 3: a whiteboard, a PDF and a GPUI Kit button in one window.
use gpui_kit::{component::button::Button, *};
use gpui_pdf::{PdfStyle, PdfView};
use gpui_whiteboard::{Scene, WhiteboardStyle, WhiteboardView};
use std::{fmt::Write, path::PathBuf, rc::Rc};

/// A board as an agent would write it: plain JSON.
pub const BOARD: &str = r#"{"camera":{"x":-40,"y":-90,"zoom":1},"elements":[
{"id":1,"kind":{"round_rect":{"x":0,"y":0,"w":170,"h":90,"width":2}},"fill":4293848831,"label":"Mic","label_color":255},
{"id":2,"kind":{"ellipse":{"x":270,"y":0,"w":170,"h":90,"width":2}},"fill":3438280447,"label":"Raw Transcript","label_color":255},
{"id":3,"kind":{"sticky":{"x":130,"y":170,"w":170,"h":150,"width":2}},"label":"Notitie: één beslissing"},
{"id":4,"kind":{"arrow":{"x1":172,"y1":45,"x2":268,"y2":45,"width":2}}}]}"#;

pub struct Boards {
    pub board: Entity<WhiteboardView>,
    pub pdf: Entity<PdfView>,
}

impl Boards {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let style = Rc::new(|| WhiteboardStyle {
            bg: rgb(0xfafafa).into(),
            grid: rgb(0xd0d0d0).into(),
            text: rgb(0x555555).into(),
            ink: rgb(0x222222).into(),
            panel: rgb(0xffffff).into(),
            panel_strong: rgb(0xffffff).into(),
            accent: rgb(0xdde7ff).into(),
            selection: rgb(0x2f6fed).into(),
            swatches: vec![rgb(0x2f6fed).into(), rgb(0xd64545).into()],
        });
        Self {
            board: cx.new(|cx| WhiteboardView::new(Scene::from_json(BOARD), style, cx)),
            pdf: cx.new(|cx| PdfView::new(sample_pdf(), Rc::new(PdfStyle::default), Rc::new(|| 1.), cx)),
        }
    }
}

impl Render for Boards {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pdf = self.pdf.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(white())
            .child(div().p_2().flex().child(Button::new("next").label("Next PDF page").on_click(move |_, _, cx| pdf.update(cx, |pdf, cx| pdf.next_page(cx)))))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(div().flex_1().min_w_0().h_full().child(self.board.clone()))
                    .child(div().flex_1().min_w_0().h_full().child(self.pdf.clone())),
            )
    }
}

/// Writes a small three-page PDF, so the test needs no file from this Mac.
fn sample_pdf() -> PathBuf {
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Count 3/Kids[4 0 R 6 0 R 8 0 R]>>".to_string(),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_string(),
    ];
    for page in 1..=3 {
        let text = format!("BT /F1 34 Tf 60 700 Td (Steno test PDF, page {page}) Tj ET 0.2 0.45 0.9 rg 60 420 {} 180 re f", page * 150);
        objects.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Resources<</Font<</F1 3 0 R>>>>/Contents {} 0 R>>", page * 2 + 3));
        objects.push(format!("<</Length {}>>stream\n{text}\nendstream", text.len()));
    }
    let (mut file, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(file.len());
        let _ = writeln!(file, "{} 0 obj{object}endobj", index + 1);
    }
    let table = file.len();
    let _ = write!(file, "xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in offsets {
        let _ = write!(file, "{offset:010} 00000 n \n");
    }
    let _ = write!(file, "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{table}\n%%EOF", objects.len() + 1);
    let path = std::env::temp_dir().join("steno-prototype.pdf");
    std::fs::write(&path, file).expect("write sample PDF");
    path
}
