//! The owner's own cloud model, with its key. The key goes to the password store of macOS, and never comes back to this window.
use super::Main;
use crate::{
    look::{field, push},
    state::{Action, Cloud, Secret},
};
use gpui_kit::{
    component::{Disableable, button::ButtonVariants, input::InputState},
    prelude::FluentBuilder,
    *,
};

/// What the owner fills in for a new one.
pub struct Form {
    /// They picked one of the two, so the fields show.
    is_open: bool,
    is_anthropic: bool,
    address: Entity<InputState>,
    model: Entity<InputState>,
    key: Entity<InputState>,
}

impl Form {
    pub fn new(window: &mut Window, cx: &mut Context<Main>) -> Self {
        let mut input = |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let (address, model) = (input("Address, such as https://api.openai.com/v1"), input("Name of the model"));
        let key = input("Key");
        key.update(cx, |key, cx| key.set_masked(true, window, cx));
        Self { is_open: false, is_anthropic: true, address, model, key }
    }

    pub fn fields(&self) -> [&Entity<InputState>; 3] {
        [&self.address, &self.model, &self.key]
    }

    fn cloud(&self, cx: &App) -> Cloud {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let address = (!self.is_anthropic).then(|| text(&self.address).trim_end_matches('/').to_owned());
        Cloud { address, model: text(&self.model) }
    }
}

impl Main {
    pub(super) fn cloud(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        if let Some(cloud) = &self.state(cx).cloud {
            let remove = push("no cloud", "Remove").accessibility_label("Remove the cloud model and its key");
            let remove = remove.on_click(self.sends(Action::SetCloud(None))).into_any_element();
            let is_refused = self.state(cx).is_key_refused;
            let detail = if is_refused { "The Keychain didn't delete its key" } else { "Its key is in the Keychain" };
            return look.row(cloud.name(), detail, [remove]).into_any_element();
        }
        let form = &self.cloud;
        let open = |id: &'static str, label: &'static str, is_anthropic: bool| {
            let is_on = form.is_open && form.is_anthropic == is_anthropic;
            let hint: SharedString =
                if is_anthropic { "Model, such as claude-opus-5-6" } else { "Name of the model" }.into();
            push(id, label)
                .when(is_on, |button| button.primary())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.cloud.is_open = true;
                    this.cloud.is_anthropic = is_anthropic;
                    this.cloud.model.update(cx, |model, cx| model.set_placeholder(hint.clone(), window, cx));
                    let first = if is_anthropic { &this.cloud.model } else { &this.cloud.address };
                    first.update(cx, |field, cx| field.focus(window, cx));
                    cx.notify();
                }))
                .into_any_element()
        };
        let places = [open("anthropic", "Anthropic", true), open("elsewhere", "Other Address", false)];
        let row = look.row("Cloud model with your own key", "", places);
        if !form.is_open {
            return row.into_any_element();
        }
        let cloud = form.cloud(cx);
        let trouble = if cloud.address.as_ref().is_some_and(|address| !address.is_empty()) && !cloud.is_safe() {
            Some("The address has to look like https://example.com/v1")
        } else {
            self.state(cx).is_key_refused.then_some("The Keychain didn't take the key")
        };
        let is_whole = cloud.is_safe() && !cloud.model.is_empty() && !form.key.read(cx).value().trim().is_empty();
        let save = push("save cloud", "Save").primary().disabled(!is_whole);
        let save = save.on_click(cx.listener(|this, _, window, cx| this.save_cloud(window, cx)));
        let address = (!form.is_anthropic).then(|| field(&form.address, "Address"));
        let fields = div()
            .flex()
            .gap(px(8.))
            .child(div().flex_1().child(field(&form.model, "Name of the model")))
            .child(div().flex_1().child(field(&form.key, "Key")))
            .child(save);
        let all = div().flex().flex_col().gap(px(8.)).child(row).children(address).child(fields);
        all.children(trouble.map(|trouble| look.caption(trouble))).into_any_element()
    }

    pub(super) fn save_cloud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cloud = self.cloud.cloud(cx);
        let key = self.cloud.key.read(cx).value().trim().to_owned();
        if !cloud.is_safe() || cloud.model.is_empty() || key.is_empty() {
            return;
        }
        // Nobody can look at it here any more, also when the Keychain doesn't take it.
        self.cloud.key.update(cx, |field, cx| field.set_value("", window, cx));
        self.steno.clone().send(Action::SetCloud(Some((cloud, Secret(key)))), cx);
        // Otherwise the keyboard stays with a field that is no longer on the screen.
        self.tabs[self.page as usize].focus(window, cx);
        cx.notify();
    }
}
