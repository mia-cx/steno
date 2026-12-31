//! What a search on Home found: each result with the words around it. The arrow keys go from the field through the list.
use super::{Main, Page, home::MOST};
use crate::{
    calls::Wish,
    look::{BODY, push, symbol},
    search::{Found, What},
    state::{Action, Kind},
};
use gpui_kit::{component::input::MoveDown, prelude::FluentBuilder, *};
use jiff::civil::Date;
use std::ops::Range;

/// How much of the text stands before the first word that was found.
const BEFORE: usize = 60;

impl Main {
    /// Looks for what is in the field now. What was found before stays until the answer is there, so nothing flickers.
    pub(super) fn find(&mut self, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value().trim().to_owned();
        let (search, number) = (self.steno.search.clone(), self.steno.search.begin());
        if words.is_empty() || self.page != Page::Home {
            (self.found, self.has_searched) = (Vec::new(), false);
            return;
        }
        let (state, most) = (self.state(cx).clone(), self.most + 1);
        self.history = state.history.clone();
        let found = cx.background_spawn(async move { search.find(number, &words, &state, most) });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(found) = found.filter(|_| this.steno.search.is_newest(number)) {
                    this.found = found;
                    this.rows.resize_with(this.found.len(), || cx.focus_handle().tab_stop(true));
                    this.has_searched = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn is_searching(&self, cx: &App) -> bool {
        !self.search.read(cx).value().trim().is_empty()
    }

    /// The field, from which the arrow key goes to the first result.
    pub(super) fn home_search(&self, cx: &mut Context<Self>) -> Div {
        div().child(self.search_field()).capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
            if this.is_searching(cx) && !this.found.is_empty() {
                this.rows[0].focus(window, cx);
                cx.stop_propagation();
            }
        }))
    }

    pub(super) fn results(&self, today: Date, cx: &mut Context<Self>) -> Vec<Div> {
        if self.found.is_empty() {
            return self.has_searched.then(|| self.nothing("magnifyingglass", "No Results", "")).into_iter().collect();
        }
        let mut days: Vec<(Date, Vec<AnyElement>)> = vec![];
        for (index, found) in self.found.iter().enumerate().take(self.most) {
            let day = found.at.date();
            if days.last().is_none_or(|(last, _)| *last != day) {
                days.push((day, vec![]));
            }
            days.last_mut().expect("pushed above").1.push(self.result(index, found, cx));
        }
        let sections = days.into_iter().map(|(day, rows)| self.look.section(super::day_name(day, today), rows));
        sections.chain((self.found.len() > self.most).then(|| self.show_more(cx))).collect()
    }

    pub(super) fn show_more(&self, cx: &mut Context<Self>) -> Div {
        let more = push("show more", "Show More").on_click(cx.listener(|this, _, _, cx| {
            this.most += MOST;
            this.find(cx);
            cx.notify();
        }));
        div().flex().justify_center().child(more)
    }

    fn result(&self, index: usize, found: &Found, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let time = found.at.strftime("%H:%M").to_string();
        let phone = || symbol("phone.fill", 22., look.secondary);
        let (icon, title, about, wish) = match &found.what {
            What::Dictated(entry) => {
                let (icon, about) = self.app_of(entry, cx);
                (icon, None, about, None)
            }
            What::Call(entry) => {
                let Kind::Call { id, title, minutes, speakers } = &entry.kind else { unreachable!("a Call") };
                let about = format!("{minutes} min, {}", speakers.join(", "));
                (phone(), Some(title.clone()), about, Some(Wish::Open(*id)))
            }
            What::Said { call, title, who, turn } => {
                let wish = turn.map_or(Wish::Open(*call), |turn| Wish::OpenAt(*call, turn));
                (phone(), Some(title.clone()), who.clone().unwrap_or_else(|| "Notes".into()), Some(wish))
            }
        };
        let entry = if let What::Dictated(entry) = &found.what { Some(entry.clone()) } else { None };
        let is_open = entry.as_ref().is_some_and(|entry| self.open.contains(&entry.id));
        let (text, words) = match &entry {
            Some(entry) if is_open || found.text.is_empty() => {
                (entry.cleaned.as_ref().unwrap_or(&entry.raw).clone(), Vec::new())
            }
            _ => around(&found.text, &found.words),
        };
        let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..HighlightStyle::default() };
        let about = format!("{time}, {about}");
        let label = [title.clone(), Some(about.clone()), Some(text.clone())];
        let label = label.into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
        let words = StyledText::new(text.clone()).with_highlights(words.into_iter().map(|place| (place, bold)));
        let (focus, up, down) = (&self.rows[index], index.checked_sub(1), index + 1);
        let id = entry.as_ref().map(|entry| entry.id);
        let row = div()
            .id(("found", index))
            .test_support()
            .role(Role::Button)
            .aria_label(label)
            .track_focus(focus)
            .flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(px(12.))
            // The ring has some room, and the text stays in its column.
            .p(px(4.))
            .m(px(-6.))
            .rounded(px(8.))
            .border_2()
            .border_color(transparent_black())
            .focus_visible(|style| style.border_color(look.accent_ink))
            .child(div().flex_none().size(px(28.)).flex().items_center().justify_center().child(icon))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .text_size(px(BODY))
                    .children(title.map(|title| div().font_weight(FontWeight::BOLD).truncate().child(title)))
                    .when(!text.is_empty(), |all| {
                        all.child(div().when(!is_open, |text| text.line_clamp(3).text_ellipsis()).child(words))
                    })
                    .child(look.caption(about).truncate()),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let to = match event.keystroke.key.as_str() {
                    "up" => up,
                    "down" if down < this.found.len().min(this.most) => Some(down),
                    _ => return,
                };
                match to {
                    Some(to) => this.rows[to].focus(window, cx),
                    None => this.search.update(cx, |search, cx| search.focus(window, cx)),
                }
                cx.stop_propagation();
            }))
            .on_click(cx.listener(move |this, _, _, cx| match (&wish, id) {
                (Some(wish), _) => this.steno.clone().send(Action::Call(wish.clone()), cx),
                (None, Some(id)) => this.toggle(id, cx),
                (None, None) => {}
            }));
        // The page scrolls along with the keyboard, but not back when the owner scrolls away.
        let (focus, shown, scroll) = (focus.clone(), self.shown_row.clone(), self.scroll.clone());
        let row = div().flex().flex_1().min_w_0().child(row).on_children_prepainted(move |bounds, window, _| {
            if !focus.is_focused(window) || shown.replace(Some(focus.clone())) == Some(focus.clone()) {
                return;
            }
            let (row, view) = (bounds[0], scroll.bounds());
            // The field and the title of a day are above the first one.
            let above = (view.top() + px(if index == 0 { 400. } else { 60. }) - row.top()).max(px(0.));
            let by = above - (row.bottom() + px(20.) - view.bottom()).max(px(0.));
            if by != px(0.) {
                scroll.set_offset(scroll.offset() + point(px(0.), by));
                window.refresh();
            }
        });
        let Some(entry) = entry else { return row.into_any_element() };
        let app = if let Kind::Dictated { app, .. } = &entry.kind { self.state(cx).app(app) } else { None };
        let raw = is_open.then(|| self.raw(&entry, &time));
        let line = div().flex().items_start().gap(px(12.)).child(row).children(self.controls(&entry, app, &time));
        div().flex().flex_col().gap(px(8.)).child(line).children(raw).into_any_element()
    }
}

/// The part of a text with the first of these words, and where they are in that.
fn around(text: &str, words: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    let first = words.first().map_or(0, |place| place.start);
    // It begins with a whole word.
    let from = text[..first].char_indices().rev().nth(BEFORE - 1).map_or(0, |(at, _)| at);
    let from = if from == 0 { 0 } else { text[from..first].find(' ').map_or(from, |at| from + at + 1) };
    let dots = if from == 0 { "" } else { "…" };
    let words = words.iter().map(|place| place.start + dots.len() - from..place.end + dots.len() - from).collect();
    (format!("{dots}{}", &text[from..]), words)
}
