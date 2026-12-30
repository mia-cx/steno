//! What VoiceOver says about a board. The things on it are only painted, so while somebody listens, each gets an element of its
//! own that can't be seen.
use super::{BoardPane, NEAR, Spot};
use gpui_kit::{accesskit::Action, *};
use steno_board::{Drawing, Kind, Thing};

fn kind(thing: &Thing) -> &'static str {
    match thing.kind() {
        Kind::Box => "Box",
        Kind::Ellipse => "Ellipse",
        Kind::Diamond => "Diamond",
        Kind::Text => "Text",
        Kind::Arrow => "Arrow",
        Kind::Line => "Line",
        Kind::Stroke => "Drawing",
        Kind::Picture => "Image",
        Kind::Group => "Group",
        Kind::Other => "Something from another program",
    }
}

/// How something is called when it is only named: by its words, and otherwise by what it is.
fn name(drawing: &Drawing, id: &str) -> String {
    let words = drawing.words(id).split_whitespace().collect::<Vec<_>>().join(" ");
    let kind = || drawing.thing(id).map_or("nothing", kind).to_lowercase();
    if words.is_empty() { format!("an empty {}", kind()) } else { words }
}

/// What it is, what it says, and what its arrows go to.
pub fn describe(drawing: &Drawing, thing: &Thing) -> String {
    let words = drawing.words(thing.id()).split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text = kind(thing).to_owned();
    if thing.kind() == Kind::Arrow {
        for (word, end) in ["from", "to"].into_iter().zip(thing.ends()) {
            text += &end.map_or(String::new(), |end| format!(" {word} {}", name(drawing, end)));
        }
    }
    if !words.is_empty() {
        text += &format!(": {words}");
    }
    if let Some(group) = thing.group() {
        text += &format!(", in {}", name(drawing, group));
    }
    for arrow in drawing.arrows(thing.id()) {
        let [from, to] = arrow.ends();
        match (from, to) {
            (Some(from), Some(to)) if from == thing.id() => text += &format!(", arrow to {}", name(drawing, to)),
            (Some(from), Some(_)) => text += &format!(", arrow from {}", name(drawing, from)),
            _ => {}
        }
    }
    text
}

impl BoardPane {
    /// The driver and the tests find things by these too.
    pub(super) fn spoken(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !(window.is_a11y_active() || cfg!(any(test, feature = "driver"))) {
            return Vec::new();
        }
        let view = self.now();
        let one = |thing: &Thing| {
            let (id, bounds) = (thing.id().to_owned(), thing.bounds());
            let least = |length: f64| (length * view.scale).max(2. * NEAR) as f32;
            let [left, top]: Spot = view.to_screen([bounds.x, bounds.y]);
            let [width, height] = bounds.size().map(least);
            let is_selected = self.selected.contains(&id);
            let element = div()
                .id(SharedString::from(format!("thing {id}")))
                .test_support()
                .role(Role::Button)
                .aria_label(describe(&self.shown, thing))
                .aria_selected(is_selected)
                .absolute()
                .left(px(left as f32))
                .top(px(top as f32))
                .w(px(width))
                .h(px(height));
            let choose = cx.listener(move |this, _: &(), window, cx| {
                window.focus(&this.focus, cx);
                this.selected = vec![id.clone()];
                cx.notify();
            });
            let element = element.on_a11y_action(Action::Click, move |_, window, cx| choose(&(), window, cx));
            // The board has the keyboard, and VoiceOver follows what is selected on it.
            if self.selected.last().is_some_and(|last| last == thing.id()) {
                element.aria_active_descendant().into_any_element()
            } else {
                element.into_any_element()
            }
        };
        self.shown.things().filter(|thing| thing.holder().is_none()).map(one).collect()
    }
}
