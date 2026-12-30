//! Who said what. It grows while people talk, and a selection in it lives in our own data, over any number of turns.
use super::{Look, clock, pane};
use crate::{
    calls::{Change, Page, Wish},
    look::{BODY, field, push},
    state::{Action, Steno},
};
use gpui_kit::{
    base::dock::PanelEvent,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        input::{Copy, InputEvent, InputState, SelectAll},
        popover::Popover,
        scroll::ScrollableElement,
        tab::TabBar,
        theme::ActiveTheme,
    },
    prelude::FluentBuilder,
    *,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    rc::Rc,
};
use steno_core::{
    SAMPLE_RATE,
    transcript::{SourceId, SpeakerId, TurnChange, TurnId},
};
use steno_store::Gap;

actions!(transcript, [ScrollUp, ScrollDown, PageUp, PageDown, ToStart, ToEnd, SelectUp, SelectDown]);

/// How near to the edge a drag scrolls, and how far at most in one frame.
const EDGE: Pixels = px(24.);
const FASTEST: Pixels = px(60.);
const MARGIN: Pixels = px(20.);
/// Longer lines are hard to read.
const WIDEST: Pixels = px(720.);

/// A place in the text: a turn and a byte in what is shown of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub turn: TurnId,
    pub byte: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Turn(u64, TurnId),
    Gap(Gap),
    /// Words of a Source whose turn hasn't begun yet. These are always the last rows.
    Pending(SourceId),
}

impl Row {
    fn start(&self) -> u64 {
        match self {
            Self::Turn(start, _) => *start,
            Self::Gap(gap) => gap.gap.start,
            Self::Pending(_) => u64::MAX,
        }
    }
}

pub struct TranscriptPane {
    steno: Steno,
    page: Entity<Page>,
    rows: Vec<Row>,
    pub list: ListState,
    shows_raw: bool,
    pub anchor: Option<Place>,
    pub head: Option<Place>,
    /// Turns that keep their raw text while the selection ends in them, although the cleaned one is there. Otherwise the
    /// selection would jump.
    held: BTreeSet<TurnId>,
    /// Where the rows of the last frame have their text. GPUI also measures rows that it doesn't paint, and panics when one
    /// of those is asked for a position, so a row is in here only once it is painted.
    painted: Rc<RefCell<BTreeMap<usize, TextLayout>>>,
    is_dragging: bool,
    mouse: Point<Pixels>,
    naming: Option<Naming>,
    focus: FocusHandle,
    _changes: Subscription,
}

/// The Speaker that the owner names now, and the turn where they clicked.
struct Naming {
    turn: TurnId,
    speaker: SpeakerId,
    name: Entity<InputState>,
    _enter: Subscription,
}

impl TranscriptPane {
    pub fn new(steno: Steno, page: Entity<Page>, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(&page, |this, _, change: &Change, cx| this.changed(change, cx));
        let mut pane = Self {
            steno,
            page,
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(300.)),
            shows_raw: false,
            anchor: None,
            head: None,
            held: BTreeSet::new(),
            painted: Rc::default(),
            is_dragging: false,
            mouse: Point::default(),
            naming: None,
            focus: cx.focus_handle().tab_stop(true),
            _changes: changes,
        };
        pane.reset(cx);
        pane
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        let page = self.page.read(cx);
        let turns = page.transcripts.values().flat_map(|there| there.turns.iter().chain(&there.growing));
        self.rows = turns.map(|turn| Row::Turn(turn.start, turn.id)).collect();
        self.rows.extend(page.gaps.iter().cloned().map(Row::Gap));
        self.rows.sort_by_key(order);
        // Rows that were never drawn count as this high, so the scrollbar is right from the start.
        self.list.reset_with_uniform_height(self.rows.len(), px(48.));
        let is_live = page.status.is_some();
        self.clear_selection();
        self.show_pending(cx);
        self.list.set_follow_mode(if is_live { FollowMode::Tail } else { FollowMode::Normal });
        cx.notify();
    }

    fn changed(&mut self, change: &Change, cx: &mut Context<Self>) {
        match change {
            Change::Opened(_) => return self.reset(cx),
            Change::Heard(source, update) => {
                for change in &update.changes {
                    match change {
                        TurnChange::Started(turn) => self.insert(Row::Turn(turn.start, turn.id)),
                        TurnChange::Grew { id, .. } | TurnChange::Finished(id) => self.remeasure(*id, cx),
                    }
                }
                let growing = self.page.read(cx).transcripts.get(source).and_then(|there| there.growing.as_ref());
                if let Some(id) = growing.map(|turn| turn.id) {
                    self.remeasure(id, cx);
                }
                self.show_pending(cx);
            }
            Change::Cleaned(id, _) => {
                // Both ends are places in the text that was shown when the owner clicked.
                if [self.anchor, self.head].iter().flatten().any(|end| end.turn == *id) {
                    self.held.insert(*id);
                }
                self.remeasure(*id, cx);
            }
            Change::Speakers(_) => self.list.remeasure(),
            Change::Gap(gap) => self.insert(Row::Gap(gap.clone())),
            _ => return,
        }
        cx.notify();
    }

    fn insert(&mut self, row: Row) {
        let place = self.rows.partition_point(|there| order(there) < order(&row));
        self.rows.insert(place, row);
        self.list.splice(place..place, 1);
        // Whether the next one still needs a name.
        if place + 1 < self.rows.len() {
            self.list.remeasure_items(place + 1..place + 2);
        }
    }

    fn remeasure(&self, turn: TurnId, cx: &App) {
        if let Some(row) = self.row_of(turn, cx) {
            self.list.remeasure_items(row..row + 1);
        }
    }

    /// Puts the words that have no turn yet at the end.
    fn show_pending(&mut self, cx: &App) {
        let page = self.page.read(cx);
        let waits = page.transcripts.iter().filter(|(_, there)| there.growing.is_none() && !there.pending.is_empty());
        let waits: Vec<_> = waits.map(|(source, _)| Row::Pending(*source)).collect();
        let place = self.rows.partition_point(|row| !matches!(row, Row::Pending(_)));
        let before = self.rows.splice(place.., waits.iter().cloned()).count();
        if before == waits.len() {
            self.list.remeasure_items(place..place + before);
        } else {
            self.list.splice(place..place + before, waits.len());
        }
    }

    fn row_of(&self, turn: TurnId, cx: &App) -> Option<usize> {
        let start = self.page.read(cx).turn(turn)?.start;
        let row = Row::Turn(start, turn);
        self.rows.binary_search_by_key(&order(&row), order).ok()
    }

    /// What is certain in this turn, as it is shown.
    fn text<'a>(&self, turn: TurnId, cx: &'a App) -> &'a str {
        let page = self.page.read(cx);
        let cleaned = page.cleaned.get(&turn).filter(|_| !self.shows_raw && !self.held.contains(&turn));
        cleaned.or_else(|| page.turn(turn).map(|turn| &turn.text)).map_or("", String::as_str)
    }

    /// Whether this row begins with a name: when somebody else talked before.
    fn has_name(&self, row: usize, page: &Page) -> bool {
        let person = |row: usize| match self.rows.get(row)? {
            Row::Turn(_, id) => Some(page.speakers.person(page.turn(*id)?.speaker)),
            _ => None,
        };
        row == 0 || person(row).is_none() || person(row) != person(row - 1)
    }

    fn clear_selection(&mut self) {
        (self.anchor, self.head) = (None, None);
        self.let_go();
    }

    /// Shows the cleaned text of the turns that kept their raw one.
    fn let_go(&mut self) {
        if !std::mem::take(&mut self.held).is_empty() {
            self.list.remeasure();
        }
    }

    /// Both ends of the selection, in order, as a row and a byte.
    fn selection(&self, cx: &App) -> Option<Range<(usize, usize)>> {
        let place = |place: Place| Some((self.row_of(place.turn, cx)?, place.byte));
        let (a, b) = (place(self.anchor?)?, place(self.head?)?);
        (a != b).then(|| a.min(b)..a.max(b))
    }

    fn selected_in(&self, row: usize, length: usize, cx: &App) -> Option<Range<usize>> {
        let Range { start, end } = self.selection(cx)?;
        if row < start.0 || row > end.0 {
            return None;
        }
        let from = if row == start.0 { start.1 } else { 0 };
        let until = if row == end.0 { end.1.min(length) } else { length };
        (from < until).then_some(from..until)
    }

    /// Whether the name above this row is selected too: when the selection goes over it.
    fn is_name_selected(&self, row: usize, cx: &App) -> bool {
        let over = |Range { start, end }: Range<(usize, usize)>| start.0 != end.0 && start <= (row, 0) && row <= end.0;
        self.selection(cx).is_some_and(over)
    }

    /// Exactly what is highlighted, read from the data and never from the screen.
    pub fn selected_text(&self, cx: &App) -> String {
        let Some(Range { start, end }) = self.selection(cx) else { return String::new() };
        let page = self.page.read(cx);
        let mut lines = Vec::new();
        for row in start.0..=end.0 {
            let Some(Row::Turn(_, id)) = self.rows.get(row) else { continue };
            let text = self.text(*id, cx);
            let part = self.selected_in(row, text.len(), cx).and_then(|part| text.get(part)).unwrap_or_default();
            let name = (self.has_name(row, page) && self.is_name_selected(row, cx))
                .then(|| page.turn(*id).map(|turn| page.name(turn.speaker) + ": "))
                .flatten();
            lines.push(name.unwrap_or_default() + part);
        }
        lines.join("\n")
    }

    /// Goes to where something was said, and selects it.
    pub fn go_to(&mut self, turn: TurnId, cx: &mut Context<Self>) {
        let Some(row) = self.row_of(turn, cx) else { return };
        self.let_go();
        self.anchor = Some(Place { turn, byte: 0 });
        self.head = Some(Place { turn, byte: self.text(turn, cx).len() });
        self.list.pause_following_tail();
        // One row above it, so it is clear what came before.
        self.list.scroll_to(ListOffset { item_ix: row.saturating_sub(1), offset_in_item: px(0.) });
        cx.notify();
    }

    /// The window position of a place, when it is painted.
    #[cfg(test)]
    pub fn position_of(&self, place: Place, cx: &App) -> Option<Point<Pixels>> {
        let painted = self.painted.borrow();
        let layout = painted.get(&self.row_of(place.turn, cx)?)?;
        Some(layout.position_for_index(place.byte)? + point(px(0.5), layout.line_height() / 2.))
    }

    #[cfg(test)]
    pub fn painted_turns(&self) -> Vec<TurnId> {
        let rows = self.painted.borrow().keys().copied().collect::<Vec<_>>();
        rows.into_iter().filter_map(|row| if let Row::Turn(_, id) = self.rows[row] { Some(id) } else { None }).collect()
    }

    /// The place under the pointer, judged by the last painted frame: what the owner sees.
    fn place_at(&self, mut position: Point<Pixels>, cx: &App) -> Option<Place> {
        let view = self.list.viewport_bounds();
        position.y = position.y.clamp(view.top(), view.bottom() - px(1.));
        let painted = self.painted.borrow();
        let below = painted.iter().find(|(_, layout)| position.y < layout.bounds().bottom());
        let (row, layout) = below.or_else(|| painted.iter().next_back())?;
        let Some(Row::Turn(_, turn)) = self.rows.get(*row) else { return None };
        let (Ok(byte) | Err(byte)) = layout.index_for_position(position);
        // The grey words after it can still change, so they can't be selected.
        Some(Place { turn: *turn, byte: byte.min(self.text(*turn, cx).len()) })
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.list.pause_following_tail();
        let Some(place) = self.place_at(event.position, cx) else { return };
        if !event.modifiers.shift || self.anchor.is_none() {
            // The place was found in the text that is shown now, so this turn keeps that text.
            let is_held = self.held.remove(&place.turn);
            self.let_go();
            self.held.extend(is_held.then_some(place.turn));
            self.anchor = Some(place);
        }
        self.head = Some(place);
        if event.click_count > 1 {
            let part = around(self.text(place.turn, cx), place.byte, event.click_count > 2);
            self.anchor = Some(Place { byte: part.start, ..place });
            self.head = Some(Place { byte: part.end, ..place });
        } else {
            self.mouse = event.position;
            self.is_dragging = true;
            cx.on_next_frame(window, Self::drag_frame);
        }
        cx.notify();
    }

    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.mouse = position;
        if let Some(place) = self.place_at(position, cx) {
            self.head = Some(place);
            cx.notify();
        }
    }

    /// Runs once per frame during a drag, and scrolls while the pointer is at an edge.
    pub(super) fn drag_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_dragging {
            return;
        }
        self.drag_to(self.mouse, cx);
        let view = self.list.viewport_bounds();
        let below = self.mouse.y - (view.bottom() - EDGE);
        let above = view.top() + EDGE - self.mouse.y;
        if below > px(0.) {
            self.list.scroll_by(below.min(FASTEST));
        } else if above > px(0.) {
            self.list.scroll_by(-above.min(FASTEST));
        }
        cx.on_next_frame(window, Self::drag_frame);
    }

    fn scroll(&mut self, distance: Pixels, cx: &mut Context<Self>) {
        self.list.pause_following_tail();
        self.list.scroll_by(distance);
        cx.notify();
    }

    /// The last row that is shown comes to the top. New rows below it have no height yet, so pixels would skip them.
    fn page_down(&mut self, cx: &mut Context<Self>) {
        let bottom = self.list.viewport_bounds().bottom();
        let last =
            self.painted.borrow().iter().rfind(|(_, text)| text.bounds().top() < bottom).map_or(0, |(row, _)| *row);
        if last <= self.list.logical_scroll_top().item_ix {
            return self.scroll(self.list.viewport_bounds().size.height * 0.9, cx);
        }
        self.list.scroll_to(ListOffset { item_ix: last, offset_in_item: px(0.) });
        cx.notify();
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let turns = || self.rows.iter().filter_map(|row| if let Row::Turn(_, id) = row { Some(*id) } else { None });
        let (Some(first), Some(last)) = (turns().next(), turns().next_back()) else { return };
        self.anchor = Some(Place { turn: first, byte: 0 });
        self.head = Some(Place { turn: last, byte: self.text(last, cx).len() });
        cx.notify();
    }

    /// Moves the end of the selection by one turn. Without a selection it begins at the top of what is shown.
    fn select_by_turn(&mut self, is_down: bool, cx: &mut Context<Self>) {
        let turn_at = |row: usize| match self.rows.get(row) {
            Some(Row::Turn(_, id)) => Some((row, *id)),
            _ => None,
        };
        let next = match self.head.and_then(|head| self.row_of(head.turn, cx)) {
            None => (self.list.logical_scroll_top().item_ix..self.rows.len()).find_map(turn_at),
            Some(row) if is_down => (row + 1..self.rows.len()).find_map(turn_at),
            Some(row) => (0..row).rev().find_map(turn_at),
        };
        let Some((row, turn)) = next else { return };
        let end = Place { turn, byte: self.text(turn, cx).len() };
        self.anchor.get_or_insert(Place { turn, byte: 0 });
        self.head = Some(if is_down { end } else { Place { byte: 0, ..end } });
        self.list.pause_following_tail();
        self.list.scroll_to_reveal_item(row);
        cx.notify();
    }

    fn copy(&self, cx: &mut App) {
        let text = self.selected_text(cx);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn row(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let look = Look::of(cx);
        let page = self.page.read(cx);
        let line = |text: String| {
            let line = look.caption(text).px(MARGIN).pt(px(14.)).text_center();
            line.max_w(WIDEST).into_any_element()
        };
        let text = |firm: SharedString, waits: &str, selected: Option<Range<usize>>| {
            let end = firm.len();
            let whole = if waits.is_empty() { firm } else { format!("{firm} {waits}").trim_start().to_owned().into() };
            let chosen = HighlightStyle { background_color: Some(cx.theme().selection), ..Default::default() };
            // A highlight is painted over the usual ink, so a see-through grey would only make it darker.
            let grey = HighlightStyle { color: Some(look.window.blend(look.secondary)), ..Default::default() };
            let grey = (whole.len() > end).then_some((end..whole.len(), grey));
            StyledText::new(whole).with_highlights(selected.map(|part| (part, chosen)).into_iter().chain(grey))
        };
        let (source, turn) = match &self.rows[index] {
            Row::Gap(gap) => return line(missing(gap, page)),
            Row::Pending(source) => (*source, None),
            Row::Turn(_, id) => (id.source, page.turn(*id)),
        };
        let there = &page.transcripts[&source];
        let Some(turn) = turn else {
            // Who it is comes with the first certain word. Beside an app, the owner is alone at the microphone.
            let known = page.source(source).filter(|source| page.is_alone(source));
            let name = known.map(|known| page.name(SpeakerId { source: known.id, number: 0 }));
            let name = name.or_else(|| Some(page.source(source)?.name.clone())).unwrap_or_default();
            let name = div().h(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(look.secondary).child(name);
            let text = text("".into(), &there.pending, None);
            return div().px(MARGIN).pt(px(14.)).max_w(WIDEST).child(name).child(text).into_any_element();
        };
        let firm = self.text(turn.id, cx);
        let waits =
            if there.growing.as_ref().is_some_and(|growing| growing.id == turn.id) { &there.pending } else { "" };
        let selected = self.selected_in(index, firm.len(), cx);
        let shown = text(firm.to_owned().into(), waits, selected);
        let (painted, layout) = (self.painted.clone(), shown.layout().clone());
        let has_name = self.has_name(index, page);
        let name = page.name(turn.speaker);
        let says = format!("{name}, {}: {firm}", clock(turn.start));
        let (id, speaker, start) = (turn.id, turn.speaker, turn.start);
        let head = has_name.then(|| {
            let is_selected = self.is_name_selected(index, cx);
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(20.))
                // Nobody knows who that is, and one name would be for everybody who isn't known.
                .child(if speaker.is_open() {
                    div().font_weight(FontWeight::SEMIBOLD).text_color(look.secondary).child(name).into_any_element()
                } else {
                    self.speaker(id, speaker, name, is_selected, cx).into_any_element()
                })
                .child(look.caption(clock(start)))
        });
        div()
            .id(("turn", u64::from(id.source.0) << 32 | u64::from(id.number)))
            .role(Role::Paragraph)
            .aria_label(says)
            .px(MARGIN)
            .pt(px(if has_name { 14. } else { 4. }))
            .max_w(WIDEST)
            .children(head)
            .child(shown)
            // It comes after the text, so it runs once the text knows its place.
            .child(canvas(move |_, _, _| drop(painted.borrow_mut().insert(index, layout)), |_, _, _, _| {}))
            .into_any_element()
    }

    /// The name above a turn. It opens what the owner can say about this person.
    fn speaker(
        &self,
        turn: TurnId,
        speaker: SpeakerId,
        name: String,
        is_selected: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let number = u64::from(turn.source.0) << 32 | u64::from(turn.number);
        let (view, is_open) = (cx.entity(), self.naming.as_ref().is_some_and(|naming| naming.turn == turn));
        let trigger = Button::new(("name", number))
            .ghost()
            .xsmall()
            .h(px(20.))
            .px(px(5.))
            .when(is_selected, |button| button.bg(cx.theme().selection))
            .accessibility_label(format!("Who is {name}?"))
            .child(div().text_size(px(BODY)).font_weight(FontWeight::SEMIBOLD).child(name));
        let on_change = view.clone();
        div().ml(px(-5.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
            Popover::new(("who", number))
                .trigger(trigger)
                .open(is_open)
                .on_open_change(move |is_open, window, cx| {
                    on_change.update(cx, |this, cx| this.name(is_open.then_some((turn, speaker)), window, cx));
                })
                .content(move |_, _, cx| view.update(cx, |this, cx| this.who(cx))),
        )
    }

    fn name(&mut self, whom: Option<(TurnId, SpeakerId)>, window: &mut Window, cx: &mut Context<Self>) {
        self.naming = whom.map(|(turn, speaker)| {
            let page = self.page.read(cx);
            let now = page.speakers.name(speaker).unwrap_or_default().to_owned();
            let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name").default_value(now));
            name.update(cx, |name, cx| name.focus(window, cx));
            let enter = cx.subscribe_in(&name, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_name(window, cx);
                }
            });
            Naming { turn, speaker, name, _enter: enter }
        });
        if whom.is_none() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn save_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Naming { speaker, name, .. }) = &self.naming else { return };
        let (speaker, name) = (*speaker, name.read(cx).value().trim().to_owned());
        self.say(|call| Wish::Name(call, speaker, name), window, cx);
    }

    fn say(&mut self, wish: impl FnOnce(steno_store::CallId) -> Wish, window: &mut Window, cx: &mut Context<Self>) {
        let wish = wish(self.page.read(cx).id);
        self.steno.clone().send(Action::Call(wish), cx);
        self.name(None, window, cx);
    }

    fn who(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(Naming { speaker, name, .. }) = &self.naming else { return div().into_any_element() };
        let (look, page, speaker) = (Look::of(cx), self.page.read(cx), *speaker);
        let person = page.speakers.person(speaker);
        let mut others: Vec<_> = page.people.iter().map(|other| page.speakers.person(*other)).collect();
        let mut seen = BTreeSet::from([person]);
        others.retain(|other| seen.insert(*other));
        let line = |id: String, label: String, wish: fn(steno_store::CallId, SpeakerId, SpeakerId) -> Wish, other| {
            let words = div().w_full().text_size(px(BODY)).child(label.clone());
            Button::new(SharedString::from(id))
                .ghost()
                .small()
                .w_full()
                .accessibility_label(label)
                .child(words)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.say(|call| wish(call, speaker, other), window, cx)),
                )
        };
        let same = others.into_iter().map(|other| {
            let name = page.name(other);
            line(format!("same {name}"), name, Wish::Join, other).into_any_element()
        });
        let same: Vec<_> = same.collect();
        let apart = (person != speaker).then(|| {
            let label = format!("Not {}", page.name(person));
            line("apart".into(), label, |call, speaker, _| Wish::Split(call, speaker), person)
        });
        let save =
            push("save name", "Save").primary().on_click(cx.listener(|this, _, window, cx| this.save_name(window, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .w(px(240.))
            .text_size(px(BODY))
            .child(div().flex().gap(px(8.)).child(field(name, "Name")).child(save))
            .when(!same.is_empty(), |all| {
                all.child(look.caption("Same person as"))
                    .child(div().id("same").flex().flex_col().max_h(px(180.)).overflow_y_scroll().children(same))
            })
            .children(apart)
            .into_any_element()
    }

    /// Before anybody says something.
    fn nothing(&self, cx: &App) -> impl IntoElement + use<> {
        let look = Look::of(cx);
        let status = self.page.read(cx).status.as_ref();
        let copy = push("sentence", "Copy Sentence").primary().on_click(super::copy_sentence(&self.steno));
        let reminder = status.is_some_and(|status| status.reminds).then_some(copy);
        div().size_full().flex().flex_col().items_center().justify_center().gap(px(12.)).px(MARGIN).map(|all| {
            match reminder {
                Some(copy) => all
                    .child(look.headline("Tell everyone that you're writing this down"))
                    .child(
                        div()
                            .max_w(px(360.))
                            .text_center()
                            .text_color(look.secondary)
                            .child(self.steno.state.read(cx).sentence().to_owned()),
                    )
                    .child(copy),
                None => all,
            }
        })
    }

    fn show_text(&mut self, shows_raw: bool, cx: &mut Context<Self>) {
        self.shows_raw = shows_raw;
        self.clear_selection();
        self.list.remeasure();
        cx.notify();
    }
}

fn order(row: &Row) -> (u64, Option<TurnId>) {
    (row.start(), if let Row::Turn(_, id) = row { Some(*id) } else { None })
}

/// The word around this byte, or everything.
fn around(text: &str, byte: usize, is_all: bool) -> Range<usize> {
    if is_all {
        return 0..text.len();
    }
    let is_break = |char: char| !(char.is_alphanumeric() || matches!(char, '\'' | '’'));
    let start = text[..byte].rfind(is_break).map_or(0, |at| at + text[at..].chars().next().map_or(0, char::len_utf8));
    let end = text[byte..].find(is_break).map_or(text.len(), |at| byte + at);
    start..end
}

fn missing(gap: &Gap, page: &Page) -> String {
    let seconds = (gap.gap.end - gap.gap.start) / u64::from(SAMPLE_RATE);
    let time = match seconds {
        0..60 => format!("{} s", seconds.max(1)),
        _ => format!("{} min", (seconds + 30) / 60),
    };
    match gap.source.and_then(|source| page.source(source)) {
        Some(source) => format!("No sound from {} for {time}", source.name),
        None => format!("Nothing recorded for {time}"),
    }
}

impl EventEmitter<PanelEvent> for TranscriptPane {}

impl Focusable for TranscriptPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pane!(TranscriptPane, "Transcript", |_this| "Transcript", |this, cx| {
    let view = cx.entity();
    // Raw and Cleaned are the same until something was cleaned.
    (!this.page.read(cx).cleaned.is_empty()).then(|| {
        TabBar::new("text")
            .segmented()
            .xsmall()
            .children(["Cleaned", "Raw"])
            .selected_index(usize::from(this.shows_raw))
            .on_click(move |index: &usize, _, cx| view.update(cx, |this, cx| this.show_text(*index == 1, cx)))
    })
});

impl Render for TranscriptPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.painted.borrow_mut().clear();
        let view = cx.entity();
        let rows = list(self.list.clone(), move |index, _, cx| view.update(cx, |this, cx| this.row(index, cx)))
            .size_full()
            .pb(px(16.));
        let view = cx.entity();
        // Listening on the window keeps a drag going after the pointer leaves the list.
        let drag = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let on_move = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && on_move.read(cx).is_dragging {
                        on_move.update(cx, |this, cx| this.drag_to(event.position, cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                    view.update(cx, |this, _| this.is_dragging = false)
                });
            },
        );
        let page_height = self.list.viewport_bounds().size.height * 0.9;
        let nothing = self.rows.is_empty().then(|| self.nothing(cx));
        div()
            .id("transcript")
            .key_context("Transcript")
            .role(Role::Log)
            .aria_label("Transcript")
            .track_focus(&self.focus)
            .size_full()
            .line_height(px(19.))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &ScrollUp, _, cx| this.scroll(px(-57.), cx)))
            .on_action(cx.listener(|this, _: &ScrollDown, _, cx| this.scroll(px(57.), cx)))
            .on_action(cx.listener(move |this, _: &PageUp, _, cx| this.scroll(-page_height, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.page_down(cx)))
            .on_action(cx.listener(|this, _: &ToStart, _, cx| {
                this.list.pause_following_tail();
                this.list.scroll_to(ListOffset::default());
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToEnd, _, cx| {
                this.list.scroll_to_end();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.select_by_turn(false, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.select_by_turn(true, cx)))
            .map(|all| match nothing {
                Some(nothing) => all.child(nothing),
                None => all
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
                    .child(rows)
                    .vertical_scrollbar(&self.list)
                    .child(drag),
            })
    }
}

pub fn bind_keys(cx: &mut App) {
    let here = Some("Transcript");
    cx.bind_keys([
        KeyBinding::new("cmd-c", Copy, here),
        KeyBinding::new("cmd-a", SelectAll, here),
        KeyBinding::new("up", ScrollUp, here),
        KeyBinding::new("down", ScrollDown, here),
        KeyBinding::new("pageup", PageUp, here),
        KeyBinding::new("pagedown", PageDown, here),
        KeyBinding::new("home", ToStart, here),
        KeyBinding::new("cmd-up", ToStart, here),
        KeyBinding::new("end", ToEnd, here),
        KeyBinding::new("cmd-down", ToEnd, here),
        KeyBinding::new("shift-up", SelectUp, here),
        KeyBinding::new("shift-down", SelectDown, here),
    ]);
}
