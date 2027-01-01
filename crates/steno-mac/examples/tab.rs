//! Tries Tab with the real keyboard, the real screen and other apps, which no test may touch:
//!
//! scripts/cargo run -p steno-mac --example tab -- <a model, such as Qwen3-1.7B-Base.Q4_K_M.gguf>
//!
//! Type in any app and stop for a moment. Tab takes the grey text, and Option+Tab its next word. The terminal needs
//! control over other apps, because macOS counts this as part of it. It prints times and never the text. Stop it with
//! Control+C.
use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use steno_mac::{
    App, Around, Destination, FieldWatch, Insertion, Press, Refusal, Shortcut, Shortcuts, Suggestion, Take, WebCursor,
};
use steno_tab::{
    Context, Field, Focus, MAX_TOKENS, PAUSE, Place, PromptSettings, Question, Role, Step, Style, Tab, clean,
    field_kind, prompt,
};
use steno_text::{Event, Llama, Model, Prompt, Request, Tools};
use tokio::{runtime::Runtime, time::sleep};

struct State {
    suggestion: Suggestion,
    watch: FieldWatch,
    tab: Tab,
    around: Option<Around>,
    web: Option<(App, WebCursor)>,
    runtime: Runtime,
    model: Model,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs something with the state on the main thread, soon.
fn later(work: impl FnOnce(&mut State) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        STATE.with_borrow_mut(|state| {
            if let Some(state) = state {
                work(state);
            }
        })
    });
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).expect("after 1970").as_secs_f64()
}

fn read() -> Result<(App, Around), Refusal> {
    let place = Destination::at_cursor()?;
    Ok((place.app().clone(), place.around()?))
}

fn focus(app: &App, around: &Around) -> Option<Focus> {
    let role = match around.role {
        steno_mac::Role::TextArea => Role::TextArea,
        steno_mac::Role::TextField => Role::TextField,
        steno_mac::Role::SearchField => Role::SearchField,
        steno_mac::Role::ComboBox => Role::ComboBox,
        steno_mac::Role::Editable => Role::Editable,
        steno_mac::Role::Other => Role::Other,
    };
    let hints: Vec<&str> = around.hints.iter().map(String::as_str).collect();
    let kind = field_kind(role, around.is_web_page, &hints)?;
    let (app, app_name, website) = (Some(app.id.clone()), app.name(), around.website.clone());
    let place = Place { app, app_name, website, kind, is_private: around.is_private };
    let (before, selected, after) = (around.before.clone(), around.selected.clone(), around.after.clone());
    let composing = around.is_composing == Some(true);
    Some(Focus { id: around.field.clone(), place, field: Field { before, selected, after }, composing })
}

impl State {
    fn take_in(&mut self, seen: Result<(App, Around), Refusal>) {
        let seen = seen.ok().and_then(|(app, around)| Some((focus(&app, &around)?, app, around)));
        let Some((focus, app, around)) = seen else {
            self.around = None;
            self.tab.read_failed(now());
            return self.show();
        };
        if self.web.as_ref().is_some_and(|(open, _)| *open != app) {
            self.web = None;
        }
        if self.web.is_none() && around.is_web_page && around.caret.is_none() && around.selected.is_empty() {
            self.web = Some((app.clone(), WebCursor::of(&app)));
        }
        let place = focus.place.clone();
        self.around = Some(around);
        let step = self.tab.read(focus, now());
        self.go_on(step, place);
    }

    fn go_on(&mut self, step: Step, place: Place) {
        if let Some(question) = step.ask {
            self.ask(question, place);
        }
        self.show();
    }

    fn show(&mut self) {
        let is_shown = match (self.tab.suggestion(), &self.around) {
            (Some(text), Some(around)) => self.suggestion.show(text, around),
            _ => {
                self.suggestion.hide();
                false
            }
        };
        self.watch.set_shown(is_shown);
    }

    fn ask(&self, question: Question, place: Place) {
        let (model, started) = (self.model.clone(), Instant::now());
        self.runtime.spawn(async move {
            sleep(PAUSE).await;
            // One more look, so that nothing from a password field ever reaches the model.
            let looked = tokio::task::spawn_blocking(read).await.expect("no panic");
            let (send, wants) = tokio::sync::oneshot::channel();
            let id = question.id;
            later(move |state| {
                state.take_in(looked);
                let _ = send.send(state.tab.wants(id));
            });
            if !wants.await.unwrap_or(false) {
                return;
            }
            let context = Context { place, ..Context::default() };
            let prompt = prompt(&PromptSettings::default(), &context, &question.before, &question.after);
            let mut reply = model.ask(Request { prompt: Prompt::Continue(prompt), max_tokens: MAX_TOKENS });
            let (mut raw, mut is_first, mut finished) = (String::new(), true, false);
            while !finished {
                match reply.next().await {
                    Some(Event::Text(text)) => raw += &text,
                    Some(Event::End(Err(error))) => return println!("the model: {error}"),
                    _ => finished = true,
                }
                let text = clean(&raw, finished, &question.before, &[], Style::Base);
                if is_first && !text.is_empty() {
                    is_first = false;
                    println!("first letters {} ms after the change was read", started.elapsed().as_millis());
                }
                let (send, wants) = tokio::sync::oneshot::channel();
                later(move |state| {
                    state.tab.answer(id, &text, finished, now());
                    state.show();
                    let _ = send.send(state.tab.wants(id));
                });
                if !wants.await.unwrap_or(false) {
                    return;
                }
            }
        });
    }

    fn press(&mut self, shortcut: Shortcut, press: Press) {
        let Some(taken) = self.suggestion.pressed(shortcut, press) else { return };
        let step = match taken.take {
            Take::All => self.tab.take_all(now()),
            Take::Word => self.tab.take_word(now()),
        };
        let Some(step) = step else { return self.suggestion.give_back(taken) };
        self.show();
        std::thread::spawn(move || {
            let started = Instant::now();
            let result = Destination::at_cursor().map_or_else(Insertion::Refused, |place| place.insert(&step.text));
            println!("{:?}, {} ms: {result:?}", taken.take, started.elapsed().as_millis());
            later(move |state| {
                if result != Insertion::Confirmed {
                    state.tab.write_failed();
                    state.show();
                }
                if matches!(result, Insertion::Refused(_)) {
                    state.suggestion.give_back(taken);
                }
            });
        });
    }
}

fn main() {
    let model = std::env::args().nth(1).expect("the path of a model");
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let runtime = Runtime::new().expect("a runtime");
    let model = runtime.block_on(async {
        let folder = std::env::temp_dir();
        let llama = Llama { model: model.into(), adapter: None, context: 4096, running: vec![], start: true, folder };
        llama.open(&Tools::read().await).await.unwrap_or_else(|error| panic!("{error}"))
    });
    let on_press = |shortcut, press| later(move |state| state.press(shortcut, press));
    let shortcuts = Rc::new(Shortcuts::new(on_press, mtm));
    let [all, word] = ["Tab", "alt+Tab"].map(|keys| keys.parse().expect("a shortcut"));
    let watch = FieldWatch::new(
        |_| true,
        || {
            let seen = read();
            later(move |state| state.take_in(seen));
        },
    );
    let mut tab = Tab::default();
    tab.reads_only = true;
    let suggestion = Suggestion::new(shortcuts, all, word, mtm);
    STATE.set(Some(State { suggestion, watch, tab, around: None, web: None, runtime, model }));
    println!("Type in any app. Tab takes everything, Option+Tab one word.\n");
    app.run();
}
