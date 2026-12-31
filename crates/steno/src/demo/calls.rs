//! Made-up Calls, and answers to what the owner does in their window. No names here belong to anybody.
//!
//! `--demo call` is a Call that runs. These show it at other moments: `call-start`, `call-muted`, `call-lost`,
//! `call-forbidden`, `call-full`, `call-small`, `call-ending`, `call-tidying`, `call-done`, `call-unfinished`, `call-draft`, `call-long-draft`, `call-writing`,
//! `call-failed`, `call-no-key`, `call-project`, `call-no-project`, `call-board`, `call-studio`, `call-drawing` and `call-no-model`. `call-long` has two hours, and more words every moment.
use crate::{
    calls::{self, Change, Page, Paper, Sheet, Wish, Work},
    change_call,
    models::Job,
    search::{Found, What},
    state::{self, State},
};
use gpui_kit::{App, Entity};
use serde_json::json;
use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime},
};
use steno_board::{Board, Drawing};
use steno_core::word_lists::WordLists;
use steno_core::{
    SAMPLE_RATE,
    call::{Lost, MutedBy, Phase, Room, Status, Trouble},
    transcript::{Checkpoint, SourceId, SpeakerId, Turn, TurnChange, TurnId, Update},
};
use steno_notes::{Draft, Kind, Notes, Said, Sketch};
use steno_store::{CallId, Gap, Source, Speakers, find_words};

const OWNER: u32 = 0;
const APP: u32 = 1;

/// Who (0 is the owner), when in seconds, what was heard, and what it became.
type Line = (u32, u64, &'static str, &'static str);

const GARDEN: [Line; 9] = [
    (
        1,
        14,
        "so if we uh if we put the beds along the wall we keep the path free",
        "So if we put the beds along the wall, we keep the path free.",
    ),
    (2, 25, "yeah and the and the compost goes behind the shed", "Yeah, and the compost goes behind the shed."),
    (0, 33, "then i'll order wood for three beds before friday", "Then I'll order wood for three beds before Friday."),
    (
        1,
        41,
        "make it larch um it lasts longer than pine and it's not that much more expensive",
        "Make it larch. It lasts longer than pine, and it's not that much more expensive.",
    ),
    (
        1,
        52,
        "oh and measure the wall again because last time we were ten centimeters off",
        "Oh, and measure the wall again, because last time we were ten centimeters off.",
    ),
    (2, 64, "what about the pond though", "What about the pond, though?"),
    (
        0,
        68,
        "i'd say next year uh first see how much sun that corner gets",
        "I'd say next year. First see how much sun that corner gets.",
    ),
    (
        2,
        79,
        "okay then i'll keep track of the sun there every weekend and write it down",
        "Okay, then I'll keep track of the sun there every weekend and write it down.",
    ),
    (
        1,
        93,
        "and who takes care of the watering in july when we're all away",
        "And who takes care of the watering in July, when we're all away?",
    ),
];

fn at(seconds: u64) -> u64 {
    seconds * u64::from(SAMPLE_RATE)
}

fn who(speaker: u32) -> SpeakerId {
    match speaker {
        0 => SpeakerId { source: SourceId(OWNER), number: 0 },
        other => SpeakerId { source: SourceId(APP), number: other - 1 },
    }
}

/// A finished turn, which takes a second for every three words.
fn turn(page: &Page, speaker: u32, start: u64, text: &str) -> Turn {
    let speaker = who(speaker);
    let there = page.transcripts.get(&speaker.source);
    let number = there.map_or(0, |there| there.turns.len() + usize::from(there.growing.is_some())) as u32;
    let end = at(start) + at(text.split(' ').count() as u64) / 3;
    Turn { id: TurnId { source: speaker.source, number }, speaker, start: at(start), end, text: text.into() }
}

fn heard(turn: Turn, is_finished: bool, pending: &str) -> Change {
    let (source, id) = (turn.id.source, turn.id);
    let mut changes = vec![TurnChange::Started(turn)];
    changes.extend(is_finished.then_some(TurnChange::Finished(id)));
    Change::Heard(source, Update { changes, pending: pending.into(), resume_from: Checkpoint::default() })
}

fn status(phase: Phase) -> Status {
    let trouble = if phase == Phase::Recording { vec![Trouble::MuteUnknown] } else { vec![] };
    Status { phase, muted_by: None, offers_mute: true, reminds: false, room: Room::Everything, trouble }
}

fn empty(id: CallId, title: &str, took: u64) -> Page {
    let source = |id, key: &str, name: &str, is_owner| Source {
        id: SourceId(id),
        key: key.into(),
        name: name.into(),
        is_owner,
        is_steady: true,
        resume_from: Checkpoint::default(),
    };
    Page {
        id,
        title: title.into(),
        started_at: SystemTime::now() - Duration::from_secs(took),
        sources: vec![
            source(OWNER, "microphone", "Microphone", true),
            source(APP, "com.microsoft.teams2", "Teams", false),
        ],
        transcripts: [(SourceId(OWNER), Default::default()), (SourceId(APP), Default::default())].into(),
        cleaned: Default::default(),
        speakers: Speakers::default(),
        gaps: Vec::new(),
        notes: Notes::default(),
        papers: Vec::new(),
        unread: Vec::new(),
        status: None,
        is_late: false,
        wants_notes: false,
        people: Vec::new(),
        opens_at: None,
        notes_failed: None,
        project: None,
    }
}

/// A conversation about a garden, with its Notes.
fn garden(id: CallId, title: &str) -> Page {
    let mut page = empty(id, title, 12 * 60 + 41);
    for (speaker, start, raw, cleaned) in GARDEN {
        let turn = turn(&page, speaker, start, raw);
        let id = turn.id;
        page.apply(heard(turn, true, ""));
        page.apply(Change::Cleaned(id, cleaned.into()));
    }
    page.speakers = named(&page.speakers, 1, "Noor");
    page.apply(Change::Gap(Gap { source: None, gap: at(108)..at(231) }));
    let mut notes = Notes::default();
    notes.summary =
        "They plan the garden: beds along the wall, the compost behind the shed, and no pond this year.".into();
    let lines = [
        (Kind::ToDo, "Order larch for three beds", "You", "before Friday", 0, 0),
        (Kind::ToDo, "Measure the wall again", "", "", 1, 2),
        (Kind::ToDo, "Keep track of the sun in the corner", "Speaker 2", "every weekend", 1, 4),
        (Kind::Decision, "The beds go along the wall, so the path stays free", "", "", 1, 0),
        (Kind::Decision, "The pond waits until next year", "", "", 0, 1),
        (Kind::Question, "Who waters the plants in July?", "", "", 1, 5),
    ];
    for (kind, text, who, when, source, number) in lines {
        let id = notes.add(kind, text);
        let mut line = notes.lines().iter().find(|line| line.id == id).expect("just added").clone();
        let turn = page.turn(TurnId { source: SourceId(source), number }).expect("a turn");
        (line.who, line.when, line.turns, line.at) = (who.into(), when.into(), vec![turn.id], turn.start);
        notes.edit(line);
    }
    page.notes = notes;
    page
}

/// The garden while they still talk: one turn grows, and somebody else begins.
fn running() -> Page {
    let mut page = garden(CallId(3), "Teams");
    let said = turn(&page, 1, 232, "i think my neighbour could do that he waters");
    page.apply(heard(said, false, "his own anyway"));
    let update = Update { pending: "that would be".into(), ..Update::default() };
    page.apply(Change::Heard(SourceId(OWNER), update));
    page.status = Some(status(Phase::Recording));
    page
}

fn named(speakers: &Speakers, speaker: u32, name: &str) -> Speakers {
    speakers.clone().with_name(who(speaker), name)
}

fn paper(text: &str, work: Work) -> Paper {
    let mut draft = Draft::new("a mail to Sam");
    draft.edit(text);
    Paper {
        name: "a mail to Sam.md".into(),
        sheet: Sheet::Document(draft),
        hidden: Vec::new(),
        work,
        steps: 0,
        written: None,
        own: BTreeMap::new(),
        misses_project: false,
    }
}

/// A board of the owner's own hand, with one of everything that a model doesn't draw.
fn studio() -> Drawing {
    use steno_board::{Color, Fill, Line, Look, Pen, Rect, Weight};
    let mut drawing = Drawing::default();
    let look = |color: Color, fill: Fill| Look { color: Some(color), fill: Some(fill), ..Look::default() };
    drawing.draw("pump", steno_board::Kind::Box, Rect::new([0., 0.], [180., 80.]));
    drawing.write("pump", "Pump");
    drawing.look(&["pump".into()], look(Color::Violet, Fill::Lines));
    drawing.draw("pond", steno_board::Kind::Ellipse, Rect::new([330., 150.], [240., 130.]));
    drawing.write("pond", "The pond, one meter deep");
    drawing.look(&["pond".into()], look(Color::Blue, Fill::Lines));
    drawing.draw("dry", steno_board::Kind::Diamond, Rect::new([20., 180.], [140., 110.]));
    drawing.write("dry", "Dry?");
    drawing.look(&["dry".into()], look(Color::Orange, Fill::Solid));
    drawing.connect("hose", ["pump", "pond"]);
    drawing.corner(&["hose".into()], true);
    drawing.look(&["hose".into()], Look { weight: Some(Weight::Bold), ..Look::default() });
    drawing.connect("asks", ["pump", "dry"]);
    drawing.look(&["asks".into()], Look { line: Some(Line::Dashed), ..Look::default() });
    // Whatever is in the frame when it moves belongs to it.
    drawing.draw("shed", steno_board::Kind::Group, Rect::new([-40., -50.], [260., 380.]));
    drawing.write("shed", "Shed");
    drawing.shift(&["pump".into(), "dry".into()], [0., 0.]);
    // A wave around the pond, as a hand draws it.
    let wave = |at: usize| {
        let angle = at as f64 / 14.;
        let wobble = 8. * (angle * 7.).sin();
        [450. + (150. + wobble) * angle.cos(), 215. + (95. + wobble) * angle.sin()]
    };
    let mut pen = Pen::new(Weight::Medium, wave(0), None);
    (1..80).for_each(|at| pen.pull(wave(at), None));
    pen.lift(&mut drawing, "wave");
    drawing.look(&["wave".into()], Look { color: Some(Color::Green), ..Look::default() });
    let photo = r##"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="420"><defs><linearGradient id="a" x2="0" y2="1">
        <stop stop-color="#ffb36b"/><stop offset="1" stop-color="#7fb7e6"/></linearGradient></defs>
        <rect width="640" height="420" fill="url(#a)"/><circle cx="470" cy="150" r="46" fill="#fff3c4"/>
        <path d="M0,300 Q160,190 330,290 T640,260 V420 H0Z" fill="#3f7a52"/>
        <path d="M0,350 Q200,290 400,350 T640,330 V420 H0Z" fill="#28563a"/></svg>"##;
    if let Some(photo) = crate::picture::png(photo, 1.) {
        let _ = drawing.draw_image("photo", "The garden", &photo, [640., 420.], [820., 60.]);
        drawing.pull(&["photo".into()], steno_board::Grip::Size([1, 1]), [[0.; 2], [-200., -130.]], Default::default());
        drawing.turn(&["photo".into()], 0.12);
    }
    drawing.draw_text("note", "ask Noor about the fish", [640., 300.]);
    drawing.turn(&["note".into()], -0.15);
    drawing
}

/// A whiteboard as a model draws it, with everything in the place that the real one gets.
fn board(work: Work) -> Paper {
    let mut board = Sketch::new("how the water gets to the beds");
    let said = Said { turn: TurnId { source: SourceId(OWNER), number: 0 }, start: 0, speaker: "You", text: "Water." };
    let lists = WordLists::default();
    let call = steno_notes::Call { turns: &[said], lists: &lists, language: None, room: 4_096 };
    let boxes = [
        ("a", "Rain on the shed roof", "Shed"),
        ("b", "Two barrels, 200 litres each", "Shed"),
        ("c", "Pump on a timer", "Shed"),
        ("d", "Tap in the kitchen", ""),
        ("e", "Three larch beds along the wall", "Garden"),
        ("f", "Herbs in the corner", "Garden"),
        ("g", "Pond waits until next year", ""),
    ];
    let arrows = [
        ("a", "b", "gutter"),
        ("b", "c", ""),
        ("c", "e", "at 6:00"),
        ("c", "f", "at 6:15"),
        ("d", "b", "when it is dry"),
    ];
    let boxes: Vec<_> =
        boxes.iter().map(|(id, text, group)| json!({ "id": id, "text": text, "group": group })).collect();
    let arrows: Vec<_> =
        arrows.iter().map(|(from, to, text)| json!({ "from": from, "to": to, "text": text })).collect();
    let answer = json!({ "boxes": boxes, "arrows": arrows, "remove": [] }).to_string();
    let request = board.next(&call, &Notes::default()).expect("something was said");
    board.take(&request, &answer).expect("a good answer");
    let name = "how the water gets to the beds.excalidraw".into();
    Paper {
        name,
        sheet: Sheet::Board(Box::new(board)),
        hidden: Vec::new(),
        work,
        steps: 0,
        written: None,
        own: BTreeMap::new(),
        misses_project: false,
    }
}

const MAIL: &str = "# The garden\n\nHi Sam,\n\nThis is what we decided:\n\n- The beds go **along the wall**, so the path stays free.\n- I order larch for three beds before Friday.\n- The pond waits until next year.\n\nCould you keep track of the sun in that corner every weekend?\n";

/// One with a whiteboard and nothing else to do.
#[cfg(test)]
pub fn page_with_board() -> Page {
    let mut page = garden(CallId(1), "Garden plans");
    page.papers = vec![board(Work::Done)];
    page
}

/// The Call with this number, as Home opens it.
fn page(id: CallId) -> Page {
    match id.0 {
        1 => garden(id, "Garden plans"),
        2 => Page { speakers: Speakers::default(), ..garden(id, "Rehearsal") },
        _ => running(),
    }
}

fn open_at(call: CallId, opens_at: Option<TurnId>, cx: &mut App) {
    let page = crate::page_of(call, cx).map_or_else(|| page(call), |page| page.read(cx).clone());
    change_call(call, Change::Opened(Box::new(Page { opens_at, ..page })), cx);
}

/// What a search finds in the made-up Calls and texts.
pub fn find(words: &str, state: &State) -> Vec<Found> {
    let mut all = Vec::new();
    for entry in state.history.iter() {
        let state::Kind::Call { id: call, title, .. } = &entry.kind else {
            let text = entry.cleaned.as_ref().unwrap_or(&entry.raw).clone();
            let found = find_words(&text, words);
            all.extend(found.map(|words| Found {
                at: entry.at.clone(),
                what: What::Dictated(entry.clone()),
                text,
                words,
            }));
            continue;
        };
        let page = page(*call);
        let mut add = |at: u64, text: String, who, turn| {
            let at = entry.at.clone() + calls::time(at);
            let what = What::Said { call: *call, title: title.clone(), who, turn };
            all.extend(find_words(&text, words).map(|words| Found { at, what, text, words }));
        };
        for turn in page.turns() {
            add(turn.start, page.cleaned[&turn.id].clone(), Some(page.name(turn.speaker)), Some(turn.id));
        }
        for line in page.notes.lines() {
            add(line.at, line.to_string(), None, line.turns.first().copied());
        }
    }
    all
}

/// Opens the window of a Call for a scene that is about one.
pub fn open(scene: &str, state: &Entity<State>, cx: &mut App) -> bool {
    let Some(moment) = scene.strip_prefix("call") else { return false };
    let mut page = running();
    let now = page.status.as_mut().expect("it runs");
    match moment.trim_start_matches('-') {
        "" => {}
        "start" => {
            page = empty(CallId(3), "Teams", 4);
            page.status = Some(Status { reminds: true, ..status(Phase::Recording) });
        }
        "remind" => now.reminds = true,
        "waits" => {
            page = garden(CallId(1), "Garden plans");
            (page.notes, page.wants_notes) = (Notes::default(), true);
            state.update(cx, |state, cx| {
                state.ready(Job::CallNotes).map(|package| state.downloaded.remove(&package));
                cx.notify();
            });
        }
        "muted" => now.muted_by = Some(MutedBy::Steno),
        "dictates" => {
            now.muted_by = Some(MutedBy::Dictation);
            // Before the Speakers model was there.
            let id = TurnId { source: SourceId(APP), number: 90 };
            let speaker = SpeakerId { source: id.source, number: SpeakerId::OPEN };
            let text = "Can everybody hear me now?".to_owned();
            page.apply(heard(Turn { id, speaker, start: at(233), end: at(235), text }, true, ""));
        }
        "lost" => now.trouble.push(Trouble::Lost(SourceId(APP), Lost::NoSound)),
        "forbidden" => now.trouble.push(Trouble::Lost(SourceId(OWNER), Lost::NoPermission)),
        "full" => now.trouble.push(Trouble::DiskFull),
        "small" => {
            now.room = Room::CleanUp;
            page.notes = Notes::default();
        }
        "ending" => page.status = Some(status(Phase::Hearing)),
        "tidying" => page.status = Some(status(Phase::Tidying)),
        "unfinished" => {
            page = garden(CallId(1), "Garden plans");
            let trouble = vec![Trouble::NotesUnfinished];
            page.status = Some(Status { trouble, ..status(Phase::Complete) });
        }
        "done" => page = garden(CallId(1), "Garden plans"),
        "no-key" => page.notes_failed = Some(calls::Failure::SignIn),
        "draft" | "long-draft" | "writing" | "failed" | "project" | "no-project" => {
            page = garden(CallId(1), "Garden plans");
            page.papers = vec![match moment {
                "-draft" | "-project" | "-no-project" => paper(MAIL, Work::Done),
                "-long-draft" => paper(&MAIL.repeat(40), Work::Done),
                "-writing" => paper("", Work::Runs),
                _ => paper("", Work::Failed(calls::Failure::SignIn)),
            }];
            if moment.ends_with("project") {
                let path = "/Users/mara/garden-site".into();
                let is_missing = moment == "-no-project";
                page.project = Some(calls::Project { path, is_missing });
                page.papers[0].misses_project = is_missing;
            }
        }
        "studio" => {
            page = garden(CallId(1), "Garden plans");
            let sheet = Sheet::Board(Box::new(Sketch::on("the pond", Board::new(studio()))));
            page.papers = vec![Paper { sheet, name: "the pond.excalidraw".into(), ..board(Work::Done) }];
        }
        "board" | "drawing" => {
            page = garden(CallId(1), "Garden plans");
            let empty = Sheet::Board(Box::default());
            page.papers = vec![match moment {
                "-board" => board(Work::Done),
                _ => Paper { sheet: empty, ..board(Work::Runs) },
            }];
        }
        "no-model" => {
            page.notes = Notes::default();
            state.update(cx, |state, _| {
                state.drafts = None;
                state.ready(Job::CallNotes).map(|package| state.downloaded.remove(&package));
            });
        }
        "long" => {
            page = long();
            cx.spawn(async move |cx| {
                for step in 0..u64::MAX {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                    cx.update(|cx| grow(step, cx));
                }
            })
            .detach();
        }
        _ => return false,
    }
    if page.status.as_ref().is_some_and(|status| status.phase == Phase::Recording) {
        state.update(cx, |state, _| state.call = Some(super::call_now()));
    }
    change_call(page.id, Change::Opened(Box::new(page)), cx);
    true
}

/// Two hours in which somebody says something every three seconds.
fn long() -> Page {
    let mut page = empty(CallId(3), "Teams", 2 * 3600);
    for index in 0..2400 {
        let (speaker, _, raw, cleaned) = GARDEN[index % GARDEN.len()];
        let turn = turn(&page, speaker, index as u64 * 3, raw);
        let id = turn.id;
        page.apply(heard(turn, true, ""));
        page.apply(Change::Cleaned(id, cleaned.into()));
    }
    page.status = Some(status(Phase::Recording));
    page
}

/// Adds a word, and begins a new turn about every ten words. That is far faster than anybody speaks.
fn grow(step: u64, cx: &mut App) {
    let Some(page) = crate::page_of(CallId(3), cx) else { return };
    let page = page.read(cx);
    let words: Vec<&str> = GARDEN[(step / 10) as usize % GARDEN.len()].2.split(' ').collect();
    let word = words[step as usize % words.len()];
    let there = &page.transcripts[&SourceId(APP)];
    let mut changes = Vec::new();
    match &there.growing {
        Some(turn) if !step.is_multiple_of(10) => {
            changes.push(TurnChange::Grew { id: turn.id, end: turn.end + at(1) / 3, text: format!(" {word}") });
        }
        growing => {
            changes.extend(growing.as_ref().map(|turn| TurnChange::Finished(turn.id)));
            let number = there.turns.len() as u32 + u32::from(growing.is_some());
            let (id, start) = (TurnId { source: SourceId(APP), number }, page.end() + at(1));
            let speaker = who(1 + number % 2);
            changes.push(TurnChange::Started(Turn { id, speaker, start, end: start + at(1), text: word.into() }));
        }
    }
    let update = Update { changes, pending: "and then".into(), resume_from: Checkpoint::default() };
    change_call(CallId(3), Change::Heard(SourceId(APP), update), cx);
}

/// Does what the Engine would, as far as the window shows it.
pub fn answer(state: &Entity<State>, wish: Wish, cx: &mut App) {
    let shown = |call, cx: &App| crate::page_of(call, cx).map(|page| page.read(cx).clone());
    let live = CallId(3);
    let set = |change: fn(&mut Status, bool), is_on, cx: &mut App| {
        let Some(mut status) = shown(live, cx).and_then(|page| page.status) else { return };
        change(&mut status, is_on);
        change_call(live, Change::Status(Some(status)), cx);
    };
    match wish {
        Wish::Start(_) => {
            let mut page = empty(live, "Teams", 0);
            page.status = Some(Status { reminds: true, ..status(Phase::Recording) });
            let started_at = page.started_at;
            state.update(cx, |state, cx| {
                state.call = Some(crate::calls::Now { started_at, ..super::call_now() });
                cx.notify();
            });
            change_call(live, Change::Opened(Box::new(page)), cx);
        }
        Wish::Stop => {
            state.update(cx, |state, cx| {
                state.call = None;
                cx.notify();
            });
            change_call(live, Change::Status(Some(status(Phase::Tidying))), cx);
        }
        Wish::Mute(is_muted) => {
            let muted_by = is_muted.then_some(MutedBy::Steno);
            state.update(cx, |state, cx| {
                state.call.iter_mut().for_each(|call| call.muted_by = muted_by);
                cx.notify();
            });
            set(|status, is_on| status.muted_by = is_on.then_some(MutedBy::Steno), is_muted, cx);
        }
        Wish::Reminded => set(|status, _| status.reminds = false, true, cx),
        Wish::Open(call) => open_at(call, None, cx),
        Wish::OpenAt(call, turn) => open_at(call, Some(turn), cx),
        Wish::Close(_) => {}
        Wish::SetProject(call, folder) => change_call(call, Change::Project(folder.map(calls::Project::at)), cx),
        Wish::Title(call, title) => change_call(call, Change::Title(title), cx),
        Wish::Name(call, speaker, name) => {
            let Some(page) = shown(call, cx) else { return };
            change_call(call, Change::Speakers(page.speakers.with_name(speaker, &name)), cx);
        }
        Wish::Join(call, one, other) => {
            let Some(page) = shown(call, cx) else { return };
            change_call(call, Change::Speakers(page.speakers.with_person(one, Some(other))), cx);
        }
        Wish::Split(call, speaker) => {
            let Some(page) = shown(call, cx) else { return };
            change_call(call, Change::Speakers(page.speakers.with_person(speaker, None)), cx);
        }
        Wish::AddNote(call, kind, text) => edit_notes(call, |notes| _ = notes.add(kind, &text), cx),
        Wish::EditNote(call, line) => edit_notes(call, |notes| notes.edit(*line), cx),
        Wish::RemoveNote(call, line) => edit_notes(call, |notes| notes.remove(line), cx),
        Wish::Draft(call, asked) => {
            let new = Paper {
                name: format!("{asked}.md"),
                sheet: Sheet::Document(Draft::new(&asked)),
                hidden: Vec::new(),
                work: Work::Runs,
                steps: 0,
                own: BTreeMap::new(),
                misses_project: false,
                written: None,
            };
            change_call(call, Change::Paper(new.clone().into()), cx);
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                cx.update(|cx| {
                    change_call(call, Change::Paper(Box::new(Paper { name: new.name, ..paper(MAIL, Work::Done) })), cx)
                });
            })
            .detach();
        }
        Wish::Board(call, asked) => {
            let new = Paper { name: format!("{asked}.excalidraw"), ..board(Work::Done) };
            change_call(call, Change::Paper(new.into()), cx);
        }
        Wish::EditDraft(call, name, text) => edit_paper(
            call,
            &name,
            |paper| {
                if let Sheet::Document(draft) = &mut paper.sheet {
                    draft.type_in(&text);
                }
            },
            cx,
        ),
        Wish::EditBoard(call, name, step) => edit_paper(
            call,
            &name,
            |paper| {
                if let Sheet::Board(board) = &mut paper.sheet {
                    board.edit(&step);
                    paper.steps += 1;
                }
            },
            cx,
        ),
        Wish::Begin(call, name, id) => edit_paper(call, &name, |paper| paper.begin(&id), cx),
        Wish::End(call, name) => edit_paper(call, &name, Paper::end, cx),
        Wish::HoldBoard(call, name, ids) => edit_paper(
            call,
            &name,
            |paper| {
                if let Sheet::Board(board) = &mut paper.sheet {
                    board.hold(&ids);
                }
            },
            cx,
        ),
        Wish::OpenInT3Code(call, name) => {
            let page = shown(call, cx);
            let Some(paper) = page.iter().flat_map(|page| &page.papers).find(|paper| paper.name == name) else {
                return;
            };
            let text = calls::ForT3Code { title: name.trim_end_matches(".md").into(), text: paper.sheet.text() };
            change_call(call, Change::ForT3Code(name, Box::new(text)), cx);
        }
        Wish::DeleteDraft(call, name) => {
            let paper = shown(call, cx).and_then(|page| page.papers.into_iter().find(|paper| paper.name == name));
            paper.into_iter().for_each(|paper| change_call(call, Change::NoPaper(Box::new(paper)), cx));
        }
        Wish::KeepDraft(call, paper) => change_call(call, Change::Paper(paper), cx),
        Wish::DraftAgain(call, name) => edit_paper(call, &name, |paper| paper.work = Work::Runs, cx),
    }
}

fn edit_notes(call: CallId, edit: impl FnOnce(&mut Notes), cx: &mut App) {
    let Some(mut notes) = crate::page_of(call, cx).map(|page| page.read(cx).notes.clone()) else { return };
    edit(&mut notes);
    change_call(call, Change::Notes(Box::new(notes)), cx);
}

fn edit_paper(call: CallId, name: &str, edit: impl FnOnce(&mut Paper), cx: &mut App) {
    let page = crate::page_of(call, cx);
    let paper = page.and_then(|page| page.read(cx).papers.iter().find(|paper| paper.name == name).cloned());
    let Some(mut paper) = paper else { return };
    edit(&mut paper);
    change_call(call, Change::Paper(paper.into()), cx);
}
