//! Steno's window: a sidebar and one page.
use crate::{
    look::{self, Look, symbol},
    models::Job,
    search::Found,
    state::{Action, Deleted, Entry, Pairs, Server, State, Steno},
};
use gpui_kit::{
    base::ScrollBounce,
    component::{
        input::{Input, InputEvent, InputState, TextareaState},
        scroll::ScrollableElement,
    },
    prelude::FluentBuilder,
    *,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::Arc,
};

mod cloud;
mod home;
mod key_row;
mod models;
mod privacy;
mod search;
mod settings;
mod setup;
mod words;

pub use home::day_name;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Words,
    Models,
    Privacy,
    Settings,
    Setup,
}

impl Page {
    pub const ALL: [Self; 6] = [Self::Home, Self::Words, Self::Models, Self::Privacy, Self::Settings, Self::Setup];

    fn name(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Words => "Words",
            Self::Models => "Models",
            Self::Privacy => "Privacy",
            Self::Settings => "Settings",
            Self::Setup => "Setup",
        }
    }

    fn symbol(self) -> &'static str {
        match self {
            Self::Home => "house",
            Self::Words => "character.book.closed",
            Self::Models => "shippingbox",
            Self::Privacy => "hand.raised",
            Self::Settings => "gearshape",
            Self::Setup => "checkmark.shield",
        }
    }

    fn search_hint(self) -> &'static str {
        match self {
            Self::Models => "Search models",
            Self::Settings => "Search apps",
            Self::Privacy => "Search words",
            _ => "Search what you said",
        }
    }
}

pub struct Main {
    steno: Steno,
    pub page: Page,
    look: Look,
    /// Shared by the pages that search, and emptied when the page changes.
    search: Entity<InputState>,
    /// Entries on Home that show their raw text.
    open: BTreeSet<u64>,
    /// The most entries that Home shows.
    most: usize,
    /// What the search on Home found, in this list, and where the keyboard can be in that.
    found: Vec<Found>,
    history: Arc<Vec<Entry>>,
    rows: Vec<FocusHandle>,
    /// An answer came, also when nothing was found.
    has_searched: bool,
    /// The row that the page scrolled to last.
    shown_row: Rc<RefCell<Option<FocusHandle>>>,
    scroll: ScrollHandle,
    word: Entity<InputState>,
    pairs: BTreeMap<Pairs, words::Form>,
    job: Job,
    /// The model in use when this list opened. It stays on top, so rows never move under the pointer.
    first_model: Option<String>,
    server: Entity<InputState>,
    cloud: cloud::Form,
    about_me: Entity<TextareaState>,
    sentence: Entity<InputState>,
    talk_key: Entity<key_row::KeyRow>,
    tabs: [FocusHandle; Page::ALL.len()],
    _changes: Vec<Subscription>,
}

impl Main {
    pub fn new(steno: Steno, page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |hint: &str, window: &mut Window, cx: &mut Context<Self>| {
            let hint = hint.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let search = input(page.search_hint(), window, cx);
        let word = input("Name or term", window, cx);
        let server = input("http://localhost:8080/v1", window, cx);
        if let Server::Other(address) = steno.state.read(cx).server.clone() {
            server.update(cx, |server, cx| server.set_value(address, window, cx));
        }
        let about_me = steno.state.read(cx).about_me.clone();
        let about_me = cx.new(|cx| TextareaState::new(window, cx).default_value(about_me));
        let sentence = steno.state.read(cx).sentence().to_owned();
        let sentence = cx.new(|cx| InputState::new(window, cx).default_value(sentence));
        let pairs: BTreeMap<_, _> =
            [Pairs::Corrections, Pairs::Replacements].map(|list| (list, words::Form::new(list, window, cx))).into();
        let mut changes = vec![
            cx.observe(&steno.state, |this, state, cx| {
                // What was found can be gone by now, and there can be more.
                let history = &state.read(cx).history;
                if this.is_searching(cx) && !Arc::ptr_eq(&this.history, history) {
                    this.find(cx);
                }
                cx.notify();
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.talk_key.update(cx, |row, cx| row.stop(cx));
                }
                cx.notify();
            }),
            cx.subscribe(&search, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.most = home::MOST;
                    this.find(cx);
                }
                cx.notify();
            }),
            cx.subscribe_in(&word, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.add_word(window, cx),
                _ => cx.notify(),
            }),
            cx.subscribe(&about_me, |this, field, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = field.read(cx).value().to_string();
                    this.steno.clone().send(Action::SetAboutMe(text), cx);
                }
            }),
            cx.subscribe_in(&sentence, window, |this, field, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let text = field.read(cx).value().trim().to_owned();
                    if text != this.state(cx).sentence() {
                        this.steno.clone().send(Action::SetSentence(text), cx);
                    }
                }
                // An empty field shows what Steno says then.
                if matches!(event, InputEvent::Blur) && field.read(cx).value().trim().is_empty() {
                    let first = State { sentence: None, ..State::default() }.sentence().to_owned();
                    field.update(cx, |field, cx| field.set_value(first, window, cx));
                }
            }),
            cx.subscribe_in(&server, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.save_server(window, cx);
                }
            }),
        ];
        let cloud = cloud::Form::new(window, cx);
        for field in cloud.fields() {
            changes.push(cx.subscribe_in(field, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.save_cloud(window, cx),
                _ => cx.notify(),
            }));
        }
        for (list, form) in &pairs {
            let list = *list;
            for field in [&form.from, &form.to] {
                changes.push(cx.subscribe_in(field, window, move |this, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.save_pair(list, window, cx),
                    _ => cx.notify(),
                }));
            }
        }
        let talk_key = settings::talk_key(&steno, cx);
        let mut main = Self {
            steno,
            page,
            look: Look::of(cx),
            search,
            open: BTreeSet::new(),
            most: home::MOST,
            found: Vec::new(),
            history: Arc::default(),
            rows: Vec::new(),
            has_searched: false,
            shown_row: Rc::default(),
            scroll: ScrollHandle::new(),
            word,
            pairs,
            job: Job::TalkSpeech,
            first_model: None,
            server,
            cloud,
            about_me,
            sentence,
            talk_key: cx.new(|_| talk_key),
            tabs: Page::ALL.map(|_| cx.focus_handle().tab_stop(true)),
            _changes: changes,
        };
        main.go(page, window, cx);
        main
    }

    pub fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        (self.page, self.most) = (page, home::MOST);
        // Otherwise the keyboard stays with a field that is no longer on the screen.
        self.tabs[page as usize].focus(window, cx);
        self.search.update(cx, |search, cx| {
            search.set_value("", window, cx);
            search.set_placeholder(page.search_hint(), window, cx);
        });
        self.talk_key.update(cx, |row, cx| row.stop(cx));
        self.steno.clone().send(Action::Forget, cx);
        self.open_job(self.job, cx);
    }

    fn open_job(&mut self, job: Job, cx: &mut Context<Self>) {
        self.job = job;
        // Every list starts at the top.
        self.scroll = ScrollHandle::new();
        let state = self.state(cx);
        let built_in = state.chosen.get(&job).cloned();
        self.first_model = state.ready(job).map(|package| package.model().to_owned()).or(built_in);
        cx.notify();
    }

    fn state<'a>(&self, cx: &'a App) -> &'a State {
        self.steno.state.read(cx)
    }

    /// A handler that sends one action.
    fn sends<E: ?Sized>(&self, action: Action) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let steno = self.steno.clone();
        move |_, _, cx| steno.send(action.clone(), cx)
    }

    fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self.look;
        let front = window.is_window_active();
        let needs_setup = self.state(cx).needs_setup() || self.state(cx).in_the_way().is_some();
        div()
            .id("sidebar")
            .role(Role::TabList)
            .aria_label("Pages")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(look::SIDEBAR_WIDTH))
            .h_full()
            .pt(px(look::TOP))
            .px(px(10.))
            .bg(look.sidebar)
            .children(Page::ALL.map(|page| {
                let selected = page == self.page;
                let bright = selected && front;
                let needs_you = page == Page::Setup && needs_setup;
                let ink = |usual| if bright { white() } else { usual };
                div()
                    .id(page.name())
                    .test_support()
                    .role(Role::Tab)
                    .aria_label(if needs_you { "Setup, not finished" } else { page.name() })
                    .aria_selected(selected)
                    .track_focus(&self.tabs[page as usize])
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(9.))
                    .rounded(px(8.))
                    .border_2()
                    .border_color(transparent_black())
                    .focus_visible(|style| style.border_color(if bright { white() } else { look.accent_ink }))
                    .text_color(ink(look.label))
                    .when(selected, |row| {
                        row.bg(if bright { look.accent } else { look.selected }).font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(symbol(page.symbol(), 16., ink(look.accent_ink)))
                    .child(div().flex_1().child(page.name()))
                    .when(needs_you, |row| row.child(symbol("exclamationmark.circle.fill", 14., ink(look.secondary))))
                    .on_click(cx.listener(move |this, _, window, cx| this.go(page, window, cx)))
            }))
    }

    fn search_field(&self) -> Input {
        look::field(&self.search, self.page.search_hint()).cleanable(true).prefix(symbol(
            "magnifyingglass",
            12.,
            self.look.secondary,
        ))
    }

    fn searched(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_lowercase()
    }

    /// A page that is nothing but sections.
    fn sections(&self, sections: Vec<Div>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .w_full()
            .max_w(px(900.))
            .px(px(28.))
            .pt(px(look::TOP))
            .pb(px(36.))
            .children(sections)
            .into_any_element()
    }

    /// Floats over the page, so nothing moves when something is deleted.
    fn undo(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let look = self.look;
        let what = match self.state(cx).deleted.as_ref()? {
            Deleted::Word(word) | Deleted::LearnedWord(word) => format!("Deleted “{word}”"),
            Deleted::Pair(_, from, _) => format!("Deleted “{from}”"),
            Deleted::Entries(entries) if entries.len() == 1 => "Deleted 1 text".into(),
            Deleted::Entries(entries) => format!("Deleted {} texts", entries.len()),
        };
        Some(look::undo(look, what, self.sends(Action::Undo)).left(px(look::SIDEBAR_WIDTH)))
    }
}

impl Render for Main {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.look = Look::of(cx);
        let page = match self.page {
            Page::Home => self.home(cx),
            Page::Words => self.words(cx),
            Page::Models => self.models(cx),
            Page::Privacy => self.privacy(cx),
            Page::Settings => self.settings(cx),
            Page::Setup => self.setup(cx),
        };
        let scrolled = div().id("scroll").size_full().track_scroll(&self.scroll).overflow_y_scroll().child(page);
        div()
            .relative()
            .flex()
            .size_full()
            .bg(self.look.window)
            .text_color(self.look.label)
            .text_size(px(look::BODY))
            .line_height(px(17.))
            .child(self.sidebar(window, cx))
            .child(
                div()
                    .id("page")
                    .role(Role::TabPanel)
                    .aria_label(self.page.name())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .relative()
                    .child(ScrollBounce::new("bounce", &self.scroll, scrolled))
                    .vertical_scrollbar(&self.scroll),
            )
            .children(self.undo(cx))
    }
}

#[cfg(test)]
mod tests;
