//! Fields, a model and an owner that the test plays. Every look at a field is counted, so a test can say that nothing
//! was read.
use super::{
    eyes::{Eyes, Fields},
    parts::{Closed, KeyPress, Parts, Rules, Settings, Update},
    *,
};
use crate::{
    engine,
    made_up::Keys,
    models::Job,
    state::{Action, AppRule, Mode, Permission, State, Switch},
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};
use steno_mac::{App, Caret, Line, Refusal, Role, Take, Writing};
use steno_tab::Time;

/// One text field, with the cursor behind `before`, or with a selection there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paper {
    pub id: String,
    pub before: String,
    pub selected: String,
    pub after: String,
    pub is_password: bool,
}

/// Something that happens while an app answers.
pub type Act = Box<dyn FnMut(&mut Screen) + Send>;

/// What is on the screen, and what was asked about it.
#[derive(Default)]
pub struct Screen {
    pub app: Option<AppRule>,
    pub paper: Option<Paper>,
    pub website: Option<String>,
    /// The title of the window, as the app gives it for VoiceOver.
    pub title: Option<String>,
    /// How often somebody looked for a field, and how often text was read.
    pub searches: usize,
    pub reads: usize,
    /// The text in the window with the field, and how often somebody took a picture of it.
    pub window: Vec<Line>,
    pub pictures: usize,
    /// Happens while a picture is made.
    pub during: Option<Act>,
    /// Happens while somebody looks for the field.
    pub first: Option<Act>,
    /// Happens after its text was read, and before anybody has it.
    pub meanwhile: Option<Act>,
}

#[derive(Clone, Default)]
pub struct Played(pub Arc<Mutex<Screen>>);

impl Played {
    pub fn screen(&self) -> MutexGuard<'_, Screen> {
        self.0.lock().unwrap()
    }
}

impl Fields for Played {
    type Field = (App, Paper);

    fn front(&self) -> Option<AppRule> {
        self.screen().app.clone()
    }

    fn find(&self) -> Result<(App, Paper), Refusal> {
        let mut screen = self.screen();
        screen.searches += 1;
        let first = screen.first.take();
        let paper = screen.paper.clone().ok_or(Refusal::NoField)?;
        if paper.is_password {
            return Err(Refusal::Password);
        }
        let id = screen.app.as_ref().expect("a field is in an app").id.clone();
        first.into_iter().for_each(|mut act| act(&mut screen));
        Ok((App { id, pid: 1 }, paper))
    }

    fn app_of(&self, field: &(App, Paper)) -> App {
        field.0.clone()
    }

    fn name(&self, (_, paper): &(App, Paper)) -> String {
        paper.id.clone()
    }

    fn is_private(&self, (app, _): &(App, Paper)) -> bool {
        steno_mac::is_private(&app.id, self.screen().title.as_deref())
    }

    fn read_window(&self, _: &(App, Paper)) -> Result<Vec<Line>, Refusal> {
        let mut screen = self.screen();
        screen.pictures += 1;
        let lines = screen.window.clone();
        if let Some(mut act) = screen.during.take() {
            act(&mut screen);
        }
        Ok(lines)
    }

    fn read(&self, (app, paper): &mut (App, Paper)) -> Result<Around, Refusal> {
        let mut screen = self.screen();
        let is_secret =
            |screen: &Screen| screen.paper.as_ref().is_some_and(|now| now.id == paper.id && now.is_password);
        // What the real one does too: it asks before it reads and again at the end.
        if is_secret(&screen) {
            return Err(Refusal::Password);
        }
        screen.reads += 1;
        if let Some(mut act) = screen.meanwhile.take() {
            act(&mut screen);
        }
        if is_secret(&screen) {
            return Err(Refusal::Password);
        }
        let writing = Writing { font: None, size: 13., spacing: 0., is_right_to_left: false, room: 500. };
        Ok(Around {
            field: paper.id.clone(),
            before: paper.before.clone(),
            selected: paper.selected.clone(),
            after: paper.after.clone(),
            is_composing: Some(false),
            role: Role::TextArea,
            is_web_page: screen.website.is_some(),
            hints: Vec::new(),
            website: screen.website.clone(),
            is_private: steno_mac::is_private(&app.id, screen.title.as_deref()),
            caret: Some(Caret { x: 10., y: 10., height: 16. }),
            writing: Some(writing),
        })
    }
}

/// What the test answers to a question. A real model can stand here as well.
pub enum Model {
    /// It always goes on like this, as soon as it is asked.
    Says(&'static str),
    /// Every answer has words of its own.
    Counts,
    Hangs,
    Real(mac::Thinker),
}

pub struct Fake {
    pub answers: VecDeque<Input<(App, Paper)>>,
    pub time: Time,
    pub eyes: Eyes<Played>,
    pub is_followed: bool,
    pub model: Model,
    /// Every prompt that went to the model, with its number and how many tokens it may write.
    pub asked: Vec<(u64, String, u32)>,
    pub stopped: Vec<u64>,
    pub unloads: usize,
    pub shown: Option<String>,
    /// Which text it is for.
    pub number: u64,
    /// When the grey text appeared or changed.
    pub shown_at: Option<Instant>,
    pub result: Insertion,
    /// Looks and writes wait until the test lets them go on.
    pub is_slow: bool,
    pub wants_look: bool,
    /// A picture was asked for, and the test lets it come.
    pub wants_window: bool,
    /// What the model says next. It has a pace of its own.
    pub words: VecDeque<Input<(App, Paper)>>,
    pub on_its_way: Option<(String, (App, Paper), KeyPress)>,
    /// The write that is on its way lost its permission.
    pub is_off: bool,
    pub written: Vec<String>,
    pub given_back: usize,
    pub clipboard: Option<String>,
    pub is_clipboard_closed: bool,
    pub clipboard_looks: usize,
    pub servers: Vec<String>,
    pub is_short: bool,
    pub has_rival: bool,
    pub updates: Vec<Update>,
}

impl Fake {
    /// The one reader does its work.
    pub fn see(&mut self) {
        if std::mem::take(&mut self.wants_look) {
            self.answers.extend(self.eyes.look().map(Input::Seen));
        }
    }

    /// The picture comes, which takes longer than anything else.
    pub fn see_window(&mut self) {
        if std::mem::take(&mut self.wants_window) {
            self.answers.extend(self.eyes.look_around().map(|(field, lines)| Input::Window { field, lines }));
        }
    }

    /// The write that is out arrives, and is refused when its place isn't the same any more, as on a real Mac.
    pub fn land(&mut self) {
        let Some((text, (app, place), key)) = self.on_its_way.take() else { return };
        let mut screen = self.eyes.fields.screen();
        let is_there = screen.app.as_ref().is_some_and(|front| front.id == app.id) && self.eyes.may_see(&app.id);
        // By the same rule as on a real Mac: the place of the cursor, and the text on both sides of it.
        let is_same = |now: &Paper| {
            let at = |paper: &Paper| [&paper.before, &paper.selected].map(|text| text.encode_utf16().count());
            let stretch = |paper: &Paper| steno_mac::stretch(&paper.before, &paper.after);
            now.id == place.id && !now.is_password && at(now) == at(&place) && stretch(now) == stretch(&place)
        };
        let paper = screen.paper.as_mut().filter(|paper| is_there && !self.is_off && is_same(paper));
        let result = match paper {
            None => Insertion::Refused(Refusal::TextChanged),
            Some(paper) => {
                if !matches!(self.result, Insertion::Refused(_)) {
                    // As every field, it puts the text in place of the selection.
                    paper.selected.clear();
                    paper.before += &text;
                }
                self.result
            }
        };
        self.written.push(text);
        self.answers.push_back(Input::Written { result, key });
    }
}

impl Parts for Fake {
    type Place = (App, Paper);

    fn time(&self) -> Time {
        self.time
    }

    fn follow(&mut self, rules: Option<Rules>) -> u64 {
        self.is_followed = rules.is_some();
        let number = self.eyes.allow(rules);
        self.look();
        number
    }

    fn look(&mut self) -> u64 {
        let number = self.eyes.next();
        self.wants_look = true;
        if !self.is_slow {
            self.see();
        }
        number
    }

    fn look_around(&mut self) {
        self.wants_window = true;
    }

    fn show(&mut self, text: Option<(String, Box<Around>)>, number: u64) {
        let text = text.map(|(text, _)| text);
        self.number = number;
        if text != self.shown {
            (self.shown, self.shown_at) = (text, Some(Instant::now()));
        }
    }

    fn write(&mut self, text: String, place: (App, Paper), key: KeyPress) {
        assert!(self.on_its_way.is_none(), "one write at a time");
        self.on_its_way = Some((text, place, key));
        self.is_off = false;
        if !self.is_slow {
            self.land();
        }
    }

    fn call_off(&mut self) {
        self.is_off = true;
    }

    fn give_back(&mut self, _: KeyPress) {
        self.given_back += 1;
    }

    fn ask(&mut self, ask: u64, model: PathBuf, prompt: String, most: u32) {
        self.asked.push((ask, prompt.clone(), most));
        match &mut self.model {
            Model::Says(text) => {
                let pieces = [(ask != READY).then(|| (*text).to_owned()), None];
                self.answers.extend(pieces.into_iter().map(|piece| Input::Answer { ask, piece }));
            }
            Model::Counts => {
                let word: String = ask.to_string().bytes().map(|digit| char::from(digit - b'0' + b'k')).collect();
                // Word by word, so a suggestion can get longer while somebody looks at it.
                let pieces = ["leaf", "tree", "root"].map(|kind| Some(format!(" {kind}{word}")));
                let pieces = pieces.into_iter().filter(|_| ask != READY).chain([None]);
                let pieces = pieces.map(|piece| Input::Answer { ask, piece });
                if self.is_slow { self.words.extend(pieces) } else { self.answers.extend(pieces) }
            }
            Model::Hangs => {}
            Model::Real(thinker) => thinker.ask(ask, model, prompt, most),
        }
    }

    fn stop(&mut self, ask: u64) {
        self.stopped.push(ask);
        if let Model::Real(thinker) = &mut self.model {
            thinker.stop(ask);
        }
    }

    fn unload(&mut self) {
        self.unloads += 1;
        if let Model::Real(thinker) = &mut self.model {
            thinker.unload();
        }
    }

    fn use_servers(&mut self, servers: Vec<String>) {
        self.servers = servers;
    }

    fn clipboard(&mut self) -> Result<Option<String>, Closed> {
        self.clipboard_looks += 1;
        if self.is_clipboard_closed { Err(Closed) } else { Ok(self.clipboard.clone()) }
    }

    fn words(&mut self, half: String) {
        self.answers.push_back(Input::Words { half, words: Vec::new() });
    }

    fn is_short_of_memory(&self) -> bool {
        self.is_short
    }

    fn has_rival(&self) -> bool {
        self.has_rival
    }

    fn tell(&mut self, update: Update) {
        self.updates.push(update);
    }
}

pub fn app(id: &str, name: &str) -> AppRule {
    AppRule { id: id.into(), name: name.into(), path: String::new(), set: Default::default() }
}

/// Somebody who writes, with everything that they can set.
pub struct Desk {
    pub tabs: Tabs<Fake>,
    pub state: State,
    pub now: Duration,
    pub folder: tempfile::TempDir,
    pub models: PathBuf,
}

impl Desk {
    /// Tab is on and has its model, and the cursor is in an empty field of Notes.
    pub fn new() -> Self {
        let mut state = engine::new_installation(16);
        state.apply(Action::Set(Switch::Mode(Mode::Tab), true));
        state.downloaded = state.package(Job::Tab).into_iter().collect();
        state.granted = [Permission::Apps, Permission::Screen].into();
        state.apps = vec![app("com.apple.Notes", "Notes"), app("com.apple.mail", "Mail")];
        Self::with(state)
    }

    pub fn with(state: State) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("store"), &Keys::new(folder.path().join("keys"))).unwrap();
        let fields = Played::default();
        fields.screen().app = Some(app("com.apple.Notes", "Notes"));
        fields.screen().paper = Some(Paper { id: "1".into(), ..Paper::default() });
        let fake = Fake {
            answers: VecDeque::new(),
            time: 1_780_000_000.,
            eyes: Eyes::new(fields),
            is_followed: false,
            model: Model::Says(" good answer to all of this"),
            asked: Vec::new(),
            stopped: Vec::new(),
            unloads: 0,
            shown: None,
            number: 0,
            shown_at: None,
            result: Insertion::Confirmed,
            is_slow: false,
            wants_look: false,
            wants_window: false,
            words: VecDeque::new(),
            on_its_way: None,
            is_off: false,
            written: Vec::new(),
            given_back: 0,
            clipboard: None,
            is_clipboard_closed: false,
            clipboard_looks: 0,
            servers: Vec::new(),
            is_short: false,
            has_rival: false,
            updates: Vec::new(),
        };
        let models = PathBuf::from("/models");
        let settings = Settings::of(&state, &models);
        let log = Log::to(folder.path().join("steno.log"));
        let tabs = Tabs::new(fake, store, settings, log);
        let mut desk = Self { tabs, state, now: Duration::from_secs(1), folder, models };
        desk.tabs.start(desk.now);
        desk.settle();
        desk
    }

    pub fn fake(&mut self) -> &mut Fake {
        &mut self.tabs.parts
    }

    pub fn screen(&self) -> MutexGuard<'_, Screen> {
        self.tabs.parts.eyes.fields.0.lock().unwrap()
    }

    /// How often the text of a field was read.
    pub fn reads(&self) -> usize {
        self.screen().reads
    }

    /// The owner changes something in the window.
    pub fn set(&mut self, action: Action) {
        self.state.apply(action);
        let settings = Settings::of(&self.state, &self.models);
        self.send(Input::Settings(Box::new(settings)));
    }

    pub fn send(&mut self, input: Input<(App, Paper)>) {
        self.tabs.parts.answers.push_back(input);
        self.settle();
    }

    /// This comes at once, and what else is on its way stays there.
    pub fn hears(&mut self, input: Input<(App, Paper)>) {
        self.tabs.hear(input, self.now);
    }

    pub fn settle(&mut self) {
        while let Some(input) = self.tabs.parts.answers.pop_front() {
            self.tabs.hear(input, self.now);
        }
    }

    pub fn wait(&mut self, milliseconds: u64) {
        let until = self.now + Duration::from_millis(milliseconds);
        while let Some(wake_at) = self.tabs.wake_at().filter(|wake_at| *wake_at <= until) {
            self.pass(wake_at.max(self.now) - self.now);
            self.send(Input::Tick);
        }
        self.pass(until - self.now);
    }

    pub fn pass(&mut self, time: Duration) {
        self.now += time;
        self.tabs.parts.time += time.as_secs_f64();
    }

    /// An app only gives notice when somebody follows it.
    pub fn notice(&mut self) {
        if self.tabs.parts.is_followed {
            self.tabs.parts.look();
        }
        self.settle();
    }

    /// Letter by letter, at the pace of a quick typist.
    pub fn types(&mut self, text: &str) {
        for letter in text.chars() {
            self.screen().paper.as_mut().expect("a field").before.push(letter);
            self.notice();
            self.wait(80);
        }
    }

    pub fn goes_to(&mut self, paper: Paper) {
        self.screen().paper = Some(paper);
        self.notice();
    }

    pub fn opens(&mut self, app: AppRule, field: &str) {
        self.screen().app = Some(app);
        self.goes_to(Paper { id: field.into(), ..Paper::default() });
    }

    /// A key for what shows now.
    pub fn key(&mut self, take: Take) -> KeyPress {
        let (number, text) = (self.fake().number, self.fake().shown.clone().unwrap_or_default());
        KeyPress { take, number, text, real: None }
    }

    /// Presses a key for what shows now.
    pub fn press(&mut self, take: Take) {
        let key = self.key(take);
        self.send(Input::Pressed(Pressed::new(key)));
    }

    pub fn text(&self) -> String {
        self.screen().paper.as_ref().map(|paper| paper.before.clone()).unwrap_or_default()
    }

    /// The last prompt of a question.
    pub fn prompt(&self) -> String {
        self.tabs.parts.asked.iter().rfind(|(ask, ..)| *ask != READY).expect("a question").1.clone()
    }

    /// What the store has to learn from.
    pub fn learned(&self) -> Vec<Learned> {
        let keys = Keys::new(self.folder.path().join("keys"));
        let store = Store::open(&self.folder.path().join("store"), &keys).unwrap();
        store.learned().unwrap().into_iter().map(|(_, learned)| learned).collect()
    }
}
