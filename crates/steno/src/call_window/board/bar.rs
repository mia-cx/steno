//! The tools at the bottom of a board. Right above them is all that can be chosen for what is selected, or for what comes next.
use super::{BoardPane, paint};
use crate::{call_window::Look, look::symbol};
use gpui_kit::{
    component::{
        Selectable, Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::FluentBuilder,
    *,
};
use steno_board::{Align, Color, Drawing, Fill, Kind, Layer, Line, Look as NewLook, Thing, Weight};

const SIDE: f32 = 28.;
/// In a pane that is less wide than this, the choices stand closer together, so that all colors fit beside each other.
const NARROW: f64 = 300.;
const CLOSER: f32 = 21.;
const PAD: f32 = 4.;
/// Between a bar and whatever is beside it.
const GAP: f32 = 12.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    Hand,
    #[default]
    Select,
    Box,
    Diamond,
    Ellipse,
    Arrow,
    Line,
    Pen,
    Text,
    Image,
    Eraser,
    Group,
}

impl Tool {
    /// In the order of Excalidraw, with its letters and numbers.
    pub const ALL: [(Self, &'static str, &'static str, &'static [&'static str]); 12] = [
        (Self::Hand, "Hand", "hand.raised", &["h"]),
        (Self::Select, "Select", "cursorarrow", &["v", "1"]),
        (Self::Box, "Box", "rectangle", &["r", "2"]),
        (Self::Diamond, "Diamond", "diamond", &["d", "3"]),
        (Self::Ellipse, "Ellipse", "circle", &["o", "4"]),
        (Self::Arrow, "Arrow", "arrow.up.right", &["a", "5"]),
        (Self::Line, "Line", "line.diagonal", &["l", "6"]),
        (Self::Pen, "Pen", "scribble", &["p", "7"]),
        (Self::Text, "Text", "textformat", &["t", "8"]),
        (Self::Image, "Image", "photo", &["9"]),
        (Self::Eraser, "Eraser", "eraser", &["e", "0"]),
        (Self::Group, "Group", "rectangle.inset.topleft.filled", &["f"]),
    ];

    /// What it draws.
    pub fn kind(self) -> Option<Kind> {
        Some(match self {
            Self::Box => Kind::Box,
            Self::Diamond => Kind::Diamond,
            Self::Ellipse => Kind::Ellipse,
            Self::Arrow => Kind::Arrow,
            Self::Line => Kind::Line,
            Self::Pen => Kind::Stroke,
            Self::Text => Kind::Text,
            Self::Group => Kind::Group,
            Self::Hand | Self::Select | Self::Image | Self::Eraser => return None,
        })
    }
}

fn frame(look: Look) -> Div {
    let inside = div()
        .flex()
        .flex_wrap()
        .justify_center()
        .items_center()
        .gap(px(2.))
        .p(px(PAD))
        .rounded(px(10.))
        .bg(look.window)
        .max_w_full();
    inside.border_1().border_color(look.divider).occlude()
}

fn button(id: impl Into<ElementId>, name: impl Into<SharedString>, icon: impl IntoElement) -> Button {
    let name = name.into();
    let button = Button::new(id).ghost().small().size(px(SIDE)).p_0().tooltip(name.clone());
    button.accessibility_label(name).child(icon)
}

/// A line as it will look.
fn sample(line: Line, weight: Weight, color: Hsla) -> impl IntoElement {
    let draw = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        let mut path = PathBuilder::stroke(px(weight.width() as f32));
        path = match line {
            Line::Solid => path,
            Line::Dashed => path.dash_array(&[px(5.), px(3.)]),
            Line::Dotted => path.dash_array(&[px(2.), px(3.)]),
        };
        let y = bounds.center().y;
        path.move_to(point(bounds.left(), y));
        path.line_to(point(bounds.right(), y));
        path.build().into_iter().for_each(|path| window.paint_path(path, color));
    };
    canvas(|_, _, _| {}, draw).w(px(18.)).h(px(18.))
}

/// The lines of a hatched fill.
fn hatched(color: Hsla) -> impl IntoElement {
    let draw = move |Bounds { origin, size }: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        let mut path = PathBuilder::stroke(px(1.));
        for part in [0.6, 1.15, 1.7] {
            path.move_to(origin + point(size.width * (part - 1.), size.height));
            path.line_to(origin + point(size.width * part, px(0.)));
        }
        path.build().into_iter().for_each(|path| window.paint_path(path, color));
    };
    canvas(|_, _, _| {}, draw).size_full()
}

impl BoardPane {
    pub(super) fn bars(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tools = Tool::ALL.map(|(tool, name, icon, keys)| {
            let is_on = self.tool == tool;
            let icon = symbol(icon, 16., if is_on { white() } else { look.label });
            let keys = keys.iter().map(|key| key.to_uppercase()).collect::<Vec<_>>().join(" or ");
            button(name, format!("{name} ({keys})"), icon)
                .selected(is_on)
                .when(is_on, |button| button.primary())
                .on_click(cx.listener(move |this, _, window, cx| this.take(tool, window, cx)))
        });
        let tools = frame(look).id("tools").role(Role::Toolbar).aria_label("Tools").children(tools);
        let place = div().absolute().bottom(px(GAP)).left_0().right_0().px(px(GAP));
        place.flex().flex_col().items_center().gap(px(6.)).children(self.choices(look, cx)).child(tools)
    }

    /// After a click, the keyboard is for the board again. Whoever came to a button with the keyboard stays there.
    fn go_on(&self, event: &ClickEvent, window: &mut Window, cx: &mut App) {
        if !event.is_keyboard() {
            window.focus(&self.focus, cx);
        }
    }

    /// Everything that fits, in groups that belong together.
    fn choices(&self, look: Look, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let selected: Vec<&Thing> = self.selected.iter().filter_map(|id| self.shown.thing(id)).collect();
        // A tool that draws shows how the next thing looks.
        let next = self.tool.kind().filter(|kind| *kind != Kind::Group);
        let kinds: Vec<Kind> = match self.tool {
            Tool::Select => selected.iter().map(|thing| thing.kind()).collect(),
            _ => next.into_iter().collect(),
        };
        let first = selected.first().filter(|_| next.is_none());
        let any = |fits: fn(Kind) -> bool| kinds.iter().any(|kind| fits(*kind));
        let is_dark = self.is_dark(cx);
        let side = px(if self.room()[0] < NARROW { CLOSER } else { SIDE });
        let mut groups: Vec<Vec<Button>> = Vec::new();

        let set = |name: &str, icon: AnyElement, is_on: bool, new: NewLook| {
            let button = button(SharedString::from(name.to_owned()), name.to_owned(), icon).w(side).selected(is_on);
            button.on_click(cx.listener(move |this, event, window, cx| {
                this.set_look(new, cx);
                this.go_on(event, window, cx);
            }))
        };
        if any(|kind| !matches!(kind, Kind::Picture | Kind::Group | Kind::Other)) {
            let now = first.map_or(Some(self.look.color.unwrap_or_default()), |thing| Color::of(thing));
            let dot = |color: Color| {
                let color = paint::color(color.shades()[0], is_dark, look.window).unwrap_or(look.label);
                div().size(px(14.)).rounded_full().bg(color).into_any_element()
            };
            let one = |color: Color| {
                let new = NewLook { color: Some(color), ..NewLook::default() };
                set(&capital(color.name()), dot(color), now == Some(color), new)
            };
            groups.push(Color::ALL.map(one).into());
        }
        let is_closed = |thing: &&&Thing| thing.kind().has_points() && thing.outline().is_closed;
        if any(Kind::is_shape) || first.is_some() && selected.iter().any(|thing| is_closed(&thing)) {
            let now = first.map_or(self.look.fill.unwrap_or_default(), |thing| fill_of(thing));
            let square = |fill: Fill| {
                let square = div().size(px(15.)).rounded(px(4.)).border_1().border_color(look.label);
                match fill {
                    Fill::None => square.into_any_element(),
                    Fill::Solid => square.bg(look.label.opacity(0.45)).into_any_element(),
                    Fill::Lines => square.overflow_hidden().child(hatched(look.label)).into_any_element(),
                }
            };
            let all = [(Fill::None, "No Fill"), (Fill::Solid, "Fill"), (Fill::Lines, "Fill with Lines")];
            let one =
                |(fill, name)| set(name, square(fill), now == fill, NewLook { fill: Some(fill), ..NewLook::default() });
            groups.push(all.map(one).into());
        }
        if any(|kind| kind.is_shape() || matches!(kind, Kind::Arrow | Kind::Line)) {
            let now = first.map_or(self.look.line.unwrap_or_default(), |thing| line_of(thing));
            let all = [(Line::Solid, "Solid Line"), (Line::Dashed, "Dashed Line"), (Line::Dotted, "Dotted Line")];
            let one = |(line, name)| {
                let icon = sample(line, Weight::Medium, look.label).into_any_element();
                set(name, icon, now == line, NewLook { line: Some(line), ..NewLook::default() })
            };
            groups.push(all.map(one).into());
        }
        if any(|kind| kind.is_shape() || kind.has_points()) {
            let now = first.map_or(self.look.weight.unwrap_or_default(), |thing| weight_of(thing));
            let all = [(Weight::Thin, "Thin"), (Weight::Medium, "Medium"), (Weight::Bold, "Bold")];
            let one = |(weight, name)| {
                let icon = sample(Line::Solid, weight, look.label).into_any_element();
                set(name, icon, now == weight, NewLook { weight: Some(weight), ..NewLook::default() })
            };
            groups.push(all.map(one).into());
        }

        type Act = fn(&mut Drawing, &[String]);
        let act = |name: &'static str, icon: &'static str, is_on: bool, act: Act| {
            let button = button(name, name, symbol(icon, 16., look.label)).w(side).selected(is_on);
            button.on_click(cx.listener(move |this, event, window, cx| {
                this.change_selected(act, cx);
                this.go_on(event, window, cx);
            }))
        };
        if first.is_some() {
            if any(|kind| kind == Kind::Arrow) {
                let arrow = selected.iter().find(|thing| thing.kind() == Kind::Arrow);
                let has_corners = arrow.is_some_and(|arrow| arrow.has_corners());
                groups.push(vec![
                    act("Straight", "arrow.up.right", !has_corners, |drawing, ids| drawing.corner(ids, false)),
                    act("With Corners", "arrow.turn.right.up", has_corners, |drawing, ids| drawing.corner(ids, true)),
                ]);
            }
            groups.push(vec![
                act("Bring to Front", "arrow.up.to.line", false, |drawing, ids| {
                    drawing.layer(ids, Layer::Front);
                }),
                act("Send to Back", "arrow.down.to.line", false, |drawing, ids| {
                    drawing.layer(ids, Layer::Back);
                }),
            ]);
        }
        if first.is_some() && selected.len() > 1 {
            let ways: [(&str, &str, Act); 6] = [
                ("Align Left", "align.horizontal.left", |drawing, ids| drawing.align(ids, Align::Left)),
                ("Align Center", "align.horizontal.center", |drawing, ids| drawing.align(ids, Align::Center)),
                ("Align Right", "align.horizontal.right", |drawing, ids| drawing.align(ids, Align::Right)),
                ("Align Top", "align.vertical.top", |drawing, ids| drawing.align(ids, Align::Top)),
                ("Align Middle", "align.vertical.center", |drawing, ids| drawing.align(ids, Align::Middle)),
                ("Align Bottom", "align.vertical.bottom", |drawing, ids| drawing.align(ids, Align::Bottom)),
            ];
            groups.push(ways.map(|(name, icon, way)| act(name, icon, false, way)).into());
            if selected.len() > 2 {
                groups.push(vec![
                    act("Spread Across", "distribute.horizontal.center", false, |drawing, ids| {
                        drawing.spread(ids, false);
                    }),
                    act("Spread Down", "distribute.vertical.center", false, |drawing, ids| drawing.spread(ids, true)),
                ]);
            }
        }
        if groups.is_empty() {
            return None;
        }
        let groups =
            groups.into_iter().map(|group| div().flex().flex_wrap().justify_center().gap(px(1.)).children(group));
        let bar = frame(look).id("choices").role(Role::Toolbar).aria_label("Look");
        Some(bar.gap_x(px(10.)).gap_y(px(2.)).children(groups))
    }
}

fn capital(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}

fn fill_of(thing: &Thing) -> Fill {
    match (thing.is_filled(), thing.text_of("fillStyle")) {
        (false, _) => Fill::None,
        (true, "solid") => Fill::Solid,
        _ => Fill::Lines,
    }
}

fn line_of(thing: &Thing) -> Line {
    match thing.text_of("strokeStyle") {
        "dashed" => Line::Dashed,
        "dotted" => Line::Dotted,
        _ => Line::Solid,
    }
}

fn weight_of(thing: &Thing) -> Weight {
    match thing.number_of("strokeWidth") {
        ..1.5 => Weight::Thin,
        1.5..3. => Weight::Medium,
        _ => Weight::Bold,
    }
}
