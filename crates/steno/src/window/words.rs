//! The dictionary, corrections and text replacements. All three Modes use the first two.
use super::Main;
use crate::{
    look::{field, push},
    state::{Action, Pairs},
};
use gpui_kit::{
    component::{
        Disableable, IconName, Sizable,
        button::{Button, ButtonVariants},
        input::InputState,
    },
    *,
};

/// The fields of one list of pairs, for a new pair or the one being edited.
pub(super) struct Form {
    pub from: Entity<InputState>,
    pub to: Entity<InputState>,
    /// What the edited pair was called.
    editing: Option<String>,
}

impl Form {
    pub fn new(list: Pairs, window: &mut Window, cx: &mut Context<Main>) -> Self {
        let [from, to] = hints(list).map(|hint| cx.new(|cx| InputState::new(window, cx).placeholder(hint)));
        Self { from, to, editing: None }
    }
}

fn hints(list: Pairs) -> [&'static str; 2] {
    match list {
        Pairs::Corrections => ["Steno writes", "Should be"],
        Pairs::Replacements => ["You say", "Steno writes"],
    }
}

impl Main {
    pub(super) fn words(&self, cx: &mut Context<Self>) -> AnyElement {
        self.sections(vec![
            self.look.section("Dictionary", [self.dictionary(cx)]),
            self.pair_section("Corrections", Pairs::Corrections, cx),
            self.pair_section("Text Replacements", Pairs::Replacements, cx),
        ])
    }

    fn dictionary(&self, cx: &mut Context<Self>) -> AnyElement {
        let words = self.state(cx).dictionary.iter().map(|word| self.chip(word, Action::DeleteWord(word.clone())));
        let add = push("add word", "Add")
            .accessibility_label("Add to dictionary")
            .disabled(self.word.read(cx).value().trim().is_empty())
            .on_click(cx.listener(|this, _, window, cx| this.add_word(window, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex().gap(px(8.)).child(field(&self.word, "Name or term")).child(add))
            .child(div().flex().flex_wrap().gap(px(6.)).children(words))
            .into_any_element()
    }

    /// A word that can be deleted.
    pub(super) fn chip(&self, word: &str, action: Action) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .pl(px(10.))
            .pr(px(3.))
            .h(px(26.))
            .rounded(px(8.))
            .bg(self.look.button)
            .child(word.to_owned())
            .child(delete(format!("Delete {word}")).on_click(self.sends(action)))
    }

    pub(super) fn add_word(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let word = self.word.read(cx).value().trim().to_string();
        if !word.is_empty() {
            self.word.update(cx, |field, cx| field.set_value("", window, cx));
            self.steno.clone().send(Action::AddWord(word), cx);
        }
    }

    fn pair_section(&self, title: &'static str, list: Pairs, cx: &mut Context<Self>) -> Div {
        let form = &self.pairs[&list];
        let ready = [&form.from, &form.to].iter().all(|field| !field.read(cx).value().trim().is_empty());
        let label = if form.editing.is_some() { "Save" } else { "Add" };
        let [from, to] = hints(list);
        let named = |state: &Entity<InputState>, name| field(state, format!("{title}: {name}"));
        let fields = div()
            .flex()
            .gap(px(8.))
            .child(div().w(relative(0.32)).flex_none().child(named(&form.from, from)))
            .child(div().flex_1().min_w_0().child(named(&form.to, to)))
            .child(
                push(title, label)
                    .accessibility_label(format!("{label}: {title}"))
                    .disabled(!ready)
                    .on_click(cx.listener(move |this, _, window, cx| this.save_pair(list, window, cx))),
            );
        let saved = self.state(cx).pairs.get(&list).into_iter().flatten().map(|(from, to)| {
            let (old, new) = (from.clone(), to.clone());
            let edit = Button::new(SharedString::from(format!("edit {from}")))
                .ghost()
                .small()
                .label("Edit")
                .accessibility_label(format!("Edit {from}"))
                .on_click(cx.listener(move |this, _, window, cx| this.edit_pair(list, &old, &new, window, cx)));
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(div().w(relative(0.32)).flex_none().child(from.clone()))
                .child(div().flex_1().min_w_0().line_clamp(3).child(to.clone()))
                .child(edit)
                .child(delete(format!("Delete {from}")).on_click(self.sends(Action::DeletePair(list, from.clone()))))
                .into_any_element()
        });
        self.look.section(title, std::iter::once(fields.into_any_element()).chain(saved))
    }

    fn edit_pair(&mut self, list: Pairs, from: &str, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        let form = self.pairs.get_mut(&list).expect("a form per list");
        form.editing = Some(from.into());
        form.from.update(cx, |field, cx| field.set_value(from.to_string(), window, cx));
        form.to.update(cx, |field, cx| {
            field.set_value(to.to_string(), window, cx);
            field.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn save_pair(&mut self, list: Pairs, window: &mut Window, cx: &mut Context<Self>) {
        let form = self.pairs.get_mut(&list).expect("a form per list");
        let [from, to] = [&form.from, &form.to].map(|field| field.read(cx).value().trim().to_string());
        if from.is_empty() || to.is_empty() {
            return;
        }
        for field in [&form.from, &form.to] {
            field.update(cx, |field, cx| field.set_value("", window, cx));
        }
        form.from.update(cx, |field, cx| field.focus(window, cx));
        let action = Action::SavePair(list, form.editing.take(), from, to);
        self.steno.clone().send(action, cx);
    }
}

fn delete(name: String) -> Button {
    Button::new(SharedString::from(name.clone())).ghost().xsmall().icon(IconName::Close).accessibility_label(name)
}
