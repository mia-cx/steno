//! Check 2: a transcript that grows live, with a selection that lives in our own data.
use crate::log;
use gpui_kit::*;
use std::{cell::RefCell, collections::{BTreeMap, HashMap}, ops::Range, rc::Rc, time::Duration};

const EDGE: f32 = 24.;
const WORDS: [&str; 24] = [
    "we", "should", "ship", "the", "overlay", "first", "dat", "is", "één", "goed", "idee", "naïve", "maybe", "Thursday",
    "🎙️", "transcript", "because", "latency", "👩‍💻", "gezellig", "budget", "sounds", "right", "café",
];

/// A place in the transcript: a turn and a byte in its text. Turns only ever grow, so it stays valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub turn: usize,
    pub byte: usize,
}

pub struct Transcript {
    pub turns: Vec<SharedString>,
    pub list: ListState,
    pub anchor: Option<Place>,
    pub head: Option<Place>,
    pub growing: bool,
    /// The highlight each visible row was last drawn with, so a test can compare it with the data.
    pub drawn: Rc<RefCell<HashMap<usize, Range<usize>>>>,
    /// Text of the rows painted in the last frame. GPUI also measures rows it does not paint, and
    /// asking one of those for a position panics, so a row enters here only once it is painted.
    painted: Rc<RefCell<BTreeMap<usize, TextLayout>>>,
    dragging: bool,
    mouse: Point<Pixels>,
    focus: FocusHandle,
    seed: usize,
}

impl Transcript {
    pub fn new(count: usize, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            turns: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(300.)),
            anchor: None,
            head: None,
            growing: true,
            drawn: Rc::default(),
            painted: Rc::default(),
            dragging: false,
            mouse: Point::default(),
            focus: cx.focus_handle(),
            seed: 7,
        };
        for _ in 0..count {
            let words = 6 + this.next(45);
            let text = (0..words).map(|_| WORDS[this.next(WORDS.len())]).collect::<Vec<_>>().join(" ");
            this.turns.push(text.into());
        }
        this.list.reset(count);
        this.list.set_follow_mode(FollowMode::Tail);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                if this.update(cx, |this, cx| this.grow(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        this
    }

    fn next(&mut self, limit: usize) -> usize {
        self.seed = self.seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
        (self.seed >> 8) % limit
    }

    /// Adds a word 20 times a second and starts a turn about every ten words: far faster than speech.
    fn grow(&mut self, cx: &mut Context<Self>) {
        if !self.growing {
            return;
        }
        let word = WORDS[self.next(WORDS.len())];
        let last = self.turns.len() - 1;
        if self.next(10) == 0 {
            self.turns.push(word.into());
            self.list.splice(last + 1..last + 1, 1);
        } else {
            self.turns[last] = format!("{} {word}", self.turns[last]).into();
            self.list.remeasure_items(last..last + 1);
        }
        cx.notify();
    }

    pub fn selection(&self) -> Option<(Place, Place)> {
        let (a, b) = (self.anchor?, self.head?);
        (a != b).then(|| (a.min(b), a.max(b)))
    }

    fn selected_in(&self, turn: usize) -> Option<Range<usize>> {
        let (start, end) = self.selection()?;
        if turn < start.turn || turn > end.turn {
            return None;
        }
        let from = if turn == start.turn { start.byte } else { 0 };
        let to = if turn == end.turn { end.byte } else { self.turns[turn].len() };
        (from < to).then_some(from..to)
    }

    /// The selected text, read from the data and never from the screen.
    pub fn selected_text(&self) -> String {
        let Some((start, end)) = self.selection() else { return String::new() };
        (start.turn..=end.turn)
            .map(|turn| self.selected_in(turn).map_or("", |range| &self.turns[turn][range]))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The window position of a byte in a painted turn.
    pub fn position_of(&self, place: Place) -> Option<Point<Pixels>> {
        let painted = self.painted.borrow();
        let layout = painted.get(&place.turn)?;
        Some(layout.position_for_index(place.byte)? + point(px(0.5), layout.line_height() / 2.))
    }

    /// The place under the pointer, judged by the last painted frame: what the person sees.
    fn place_at(&self, mut position: Point<Pixels>) -> Option<Place> {
        let view = self.list.viewport_bounds();
        position.y = position.y.clamp(view.top(), view.bottom() - px(1.));
        let painted = self.painted.borrow();
        let (turn, layout) = painted.iter().find(|(_, layout)| position.y < layout.bounds().bottom()).or_else(|| painted.iter().next_back())?;
        let (Ok(byte) | Err(byte)) = layout.index_for_position(position);
        Some(Place { turn: *turn, byte: byte.min(self.turns[*turn].len()) })
    }

    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.mouse = position;
        if let Some(place) = self.place_at(position) {
            self.head = Some(place);
            cx.notify();
        }
    }

    /// Runs once per frame during a drag, and scrolls while the pointer is at an edge.
    fn drag_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        self.drag_to(self.mouse, cx);
        let view = self.list.viewport_bounds();
        let below = self.mouse.y - (view.bottom() - px(EDGE));
        let above = view.top() + px(EDGE) - self.mouse.y;
        if below > px(0.) {
            self.list.scroll_by(below.min(px(60.)));
        } else if above > px(0.) {
            self.list.scroll_by(-above.min(px(60.)));
        }
        cx.on_next_frame(window, Self::drag_frame);
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.list.pause_following_tail();
        let place = self.place_at(event.position);
        if !event.modifiers.shift || self.anchor.is_none() {
            self.anchor = place;
        }
        self.head = place;
        self.mouse = event.position;
        self.dragging = true;
        cx.on_next_frame(window, Self::drag_frame);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.platform && event.keystroke.key == "c" && self.selection().is_some() {
            let text = self.selected_text();
            log(&format!("transcript: copied {} characters", text.chars().count()));
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
}

impl Render for Transcript {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.painted.borrow_mut().clear();
        self.drawn.borrow_mut().clear();
        let (painted, drawn, view) = (self.painted.clone(), self.drawn.clone(), cx.entity());
        let rows = list(self.list.clone(), move |turn, _, cx| {
            let this = view.read(cx);
            let selected = this.selected_in(turn);
            if let Some(range) = &selected {
                drawn.borrow_mut().insert(turn, range.clone());
            }
            let highlight = HighlightStyle { background_color: Some(rgb(0xb3d1ff).into()), ..Default::default() };
            let text = StyledText::new(this.turns[turn].clone()).with_highlights(selected.map(|range| (range, highlight)));
            let (painted, layout) = (painted.clone(), text.layout().clone());
            div()
                .px_4()
                .py_2()
                .child(div().text_xs().text_color(rgb(0x888888)).child(format!("Speaker {} · turn {turn}", turn % 3 + 1)))
                .child(text)
                // Comes after the text, so it runs once the text knows its position.
                .child(canvas(move |_, _, _| painted.borrow_mut().insert(turn, layout), |_, _, _, _| {}))
                .into_any_element()
        })
        .size_full();
        let view = cx.entity();
        // Listening on the window keeps a drag going after the pointer leaves the list.
        let drag = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let on_move = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && on_move.read(cx).dragging {
                        on_move.update(cx, |this, cx| this.drag_to(event.position, cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| view.update(cx, |this, _| this.dragging = false));
            },
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(white())
            .text_color(rgb(0x222222))
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(div().p_2().bg(rgb(0xf2f2f2)).child(format!("{} turns", self.turns.len())))
            .child(div().flex_1().min_h_0().on_mouse_down(MouseButton::Left, cx.listener(Self::press)).child(rows))
            .child(drag)
    }
}
