//! Uses the window of a Call with the keyboard and the mouse, on a made-up Call that goes on meanwhile.
use super::{
    transcript::{Place, TranscriptPane},
    *,
};
use crate::{
    OpenCall, Running,
    calls::Work,
    demo, look,
    made_up::{Hands, has_focus, is_control},
    state::Shown as BarShown,
};
use core::prelude::v1::test;
use gpui_kit::test::{TestEventExt, TestWindowExt};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
};
use steno_core::transcript::{SourceId, Turn, TurnChange, Update};
use steno_notes::Kind;
use steno_store::CallId;

pub struct Screen {
    hands: Hands,
    call: CallId,
    view: Entity<CallWindow>,
    pub page: Entity<Page>,
}

impl std::ops::Deref for Screen {
    type Target = Hands;

    fn deref(&self) -> &Hands {
        &self.hands
    }
}

thread_local! {
    /// What the owner did while the Engine is busy with something else.
    static HELD: RefCell<Option<Vec<Action>>> = const { RefCell::new(None) };
}

fn hold(action: Action) -> Option<Action> {
    HELD.with_borrow_mut(|held| match held {
        Some(held) => {
            held.push(action);
            None
        }
        None => Some(action),
    })
}

pub fn screen(scene: &str, cx: &mut TestAppContext) -> Screen {
    cx.update(|cx| {
        gpui_kit::init(cx);
        look::apply(cx);
        bind_keys(cx);
    });
    let state = cx.new(|_| demo::state());
    let shown = cx.new(|_| BarShown::default());
    let (answers, bar) = (state.clone(), shown.clone());
    let steno = Steno::new(state.clone(), shown, move |action, cx: &mut App| {
        if let Some(action) = hold(action) {
            demo::answer(&answers, &bar, action, cx);
        }
    });
    cx.update(|cx| {
        cx.set_global(Running { steno, window: None, calls: HashMap::new() });
        assert!(demo::calls::open(scene, &state, cx));
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let (call, OpenCall { page, window }) = cx.global::<Running>().calls.iter().next().expect("a Call");
        let (window, view) = window.clone().expect("a window");
        Screen { hands: Hands(window), call: *call, view, page: page.clone() }
    })
}

impl Screen {
    fn page(&self, cx: &TestAppContext) -> Page {
        cx.read(|cx| self.page.read(cx).clone())
    }

    fn transcript<T>(&self, cx: &mut TestAppContext, look: impl FnOnce(&TranscriptPane, &App) -> T) -> T {
        cx.read(|cx| look(self.view.read(cx).transcript.read(cx), cx))
    }

    fn change(&self, change: Change, cx: &mut TestAppContext) {
        self.step(cx, |_, cx| crate::change_call(self.call, change, cx));
    }

    fn has(&self, label: &str, cx: &mut TestAppContext) -> bool {
        self.elements(cx).iter().any(|element| element.label() == Some(label))
    }
}

fn turn(source: u32, number: u32) -> TurnId {
    TurnId { source: SourceId(source), number }
}

#[gpui_kit::test]
fn every_control_has_a_name_and_takes_the_keyboard(cx: &mut TestAppContext) {
    let shown = screen("call-draft", cx);
    for scene in
        ["call", "call-start", "call-remind", "call-forbidden", "call-done", "call-draft", "call-failed", "call-board"]
    {
        cx.update(|cx| {
            let state = cx.global::<Running>().steno.state.clone();
            demo::calls::open(scene, &state, cx);
        });
        shown.step(cx, |_, _| {});
        let controls: Vec<_> = shown.elements(cx).into_iter().filter(is_control).collect();
        let mut reached = BTreeSet::new();
        for _ in 0..controls.len() + 6 {
            shown.press("tab", cx);
            let focused = shown.elements(cx).into_iter().filter(has_focus);
            reached.extend(focused.map(|element| format!("{:?}", element.path())));
        }
        for control in &controls {
            // The kit names a tab by the title in it, and Next Pane goes there.
            let is_segment = control.role() == Some(Role::Tab);
            assert!(
                is_segment || control.label().is_some_and(|name| !name.is_empty()),
                "{scene}: {:?}",
                control.path()
            );
            let is_reached = reached.contains(&format!("{:?}", control.path()));
            assert!(is_reached || is_segment, "{scene}: Tab never reaches {:?}", control.label());
        }
    }
}

#[gpui_kit::test]
fn people_get_a_name_and_become_one(cx: &mut TestAppContext) {
    let shown = screen("call-done", cx);
    shown.tab_to("Who is Speaker 2?", cx);
    shown.press("enter", cx);
    shown.step(cx, |window, cx| window.input("Robin", cx));
    shown.press("enter", cx);
    assert!(!shown.has("Who is Speaker 2?", cx) && shown.has("Who is Robin?", cx));

    shown.tab_to("Who is Robin?", cx);
    shown.press("enter", cx);
    shown.tab_to("Noor", cx);
    shown.press("enter", cx);
    assert!(!shown.has("Who is Robin?", cx));
    // Both kept their turns, so it can be undone.
    let page = shown.page(cx);
    assert_eq!(page.name(page.turn(turn(1, 1)).unwrap().speaker), "Noor");
}

#[gpui_kit::test]
fn the_owner_changes_adds_and_removes_notes(cx: &mut TestAppContext) {
    let shown = screen("call-done", cx);
    let lines = |shown: &Screen, cx: &mut TestAppContext| -> Vec<String> {
        shown
            .page(cx)
            .notes
            .lines()
            .iter()
            .filter(|line| line.kind == Kind::ToDo)
            .map(|line| line.to_string())
            .collect()
    };
    let before = lines(&shown, cx);
    assert_eq!(before[0], "Order larch for three beds (You, before Friday)");
    shown.tab_to(&format!("Edit: {}", before[0]), cx);
    shown.press("enter", cx);
    shown.press("cmd-a", cx);
    shown.step(cx, |window, cx| window.input("Order larch", cx));
    shown.press("enter", cx);
    // Who and when are gone too, because the owner took them out.
    assert_eq!(lines(&shown, cx)[0], "Order larch");

    shown.tab_to("Add a to-do", cx);
    shown.press("enter", cx);
    shown.step(cx, |window, cx| window.input("Call Robin", cx));
    shown.press("enter", cx);
    assert_eq!(lines(&shown, cx).len(), before.len() + 1);

    shown.tab_to("Edit: Call Robin", cx);
    shown.press("enter", cx);
    shown.press("tab", cx);
    shown.tab_to("Remove this line", cx);
    shown.press("enter", cx);
    assert!(!lines(&shown, cx).contains(&"Call Robin".into()));

    // A line leads to where it was said.
    shown.tab_to("Go to 1:04 in the transcript", cx);
    shown.press("enter", cx);
    let text = shown.transcript(cx, TranscriptPane::selected_text);
    assert_eq!(text, "What about the pond, though?");
}

/// What a selection from one place to another has to give: every turn on a line of its own, with a name when somebody
/// else begins.
fn expected(page: &Page, from: Place, to: Place) -> String {
    let turns: Vec<_> =
        page.turns().into_iter().chain(page.transcripts.values().filter_map(|it| it.growing.as_ref())).collect();
    let place = |id| turns.iter().position(|turn| turn.id == id).expect("a turn");
    let (first, last) = (place(from.turn), place(to.turn));
    let lines = (first..=last).map(|index| {
        let turn = turns[index];
        let text = page.cleaned.get(&turn.id).unwrap_or(&turn.text);
        let start = if index == first { from.byte } else { 0 };
        let end = if index == last { to.byte } else { text.len() };
        let is_new = index == 0 || turns[index - 1].speaker != turn.speaker;
        let name = if is_new && start == 0 { page.name(turn.speaker) + ": " } else { String::new() };
        name + &text[start..end]
    });
    lines.collect::<Vec<_>>().join("\n")
}

#[gpui_kit::test]
fn a_selection_over_many_turns_is_exact_while_the_call_goes_on(cx: &mut TestAppContext) {
    let shown = screen("call-long", cx);
    let grows = |cx: &mut TestAppContext| cx.executor().advance_clock(Duration::from_millis(50));
    for _ in 0..60 {
        grows(cx);
    }
    shown.step(cx, |_, _| {});
    // It follows what is said. The pointer goes down in a turn that isn't cleaned yet.
    let cleaned = shown.page(cx).cleaned;
    let from = shown.transcript(cx, |pane, cx| {
        let is_raw = |turn: &TurnId| !cleaned.contains_key(turn);
        let places = pane.painted_turns().into_iter().filter(is_raw).map(|turn| Place { turn, byte: 5 });
        places.filter_map(|place| Some((place, pane.position_of(place, cx)?))).next().expect("a painted turn")
    });
    shown.step(cx, |window, cx| window.pointer_down(from.1, MouseButton::Left, cx));
    let view = shown.transcript(cx, |pane, _| pane.list.viewport_bounds());
    // Then it goes up over the edge, and the transcript scrolls while words keep coming.
    let edge = point(from.1.x, view.top() - px(40.));
    shown.step(cx, |window, cx| window.pointer_move(edge, Some(MouseButton::Left), cx));
    for _ in 0..400 {
        grows(cx);
        // The test has no screen that asks for frames.
        shown.step(cx, |window, cx| {
            let pane = shown.view.read(cx).transcript.clone();
            pane.update(cx, |pane, cx| pane.drag_frame(window, cx));
        });
    }
    shown.step(cx, |window, cx| window.pointer_up(edge, MouseButton::Left, cx));
    let (anchor, head) = shown.transcript(cx, |pane, _| (pane.anchor.unwrap(), pane.head.unwrap()));
    assert_eq!(anchor, from.0);
    let page = shown.page(cx);
    let turns = page.turns();
    let place = |id| turns.iter().position(|turn| turn.id == id).unwrap();
    assert!(place(anchor.turn) - place(head.turn) > 50, "only {} turns", place(anchor.turn) - place(head.turn));
    shown.press("cmd-c", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap();
    assert_eq!(copied, expected(&page, head, anchor));

    // More words and new turns change nothing about it, and neither does the text of a turn at its end.
    for _ in 0..100 {
        grows(cx);
    }
    assert!(!page.cleaned.contains_key(&anchor.turn));
    shown.change(Change::Cleaned(anchor.turn, "Something else entirely.".into()), cx);
    assert_eq!(shown.transcript(cx, TranscriptPane::selected_text), copied);

    shown.press("cmd-a", cx);
    let all = shown.transcript(cx, TranscriptPane::selected_text);
    assert!(all.lines().count() > 2400, "{}", all.lines().count());
}

#[gpui_kit::test]
fn panes_move_by_keyboard_and_stay_there(cx: &mut TestAppContext) {
    let shown = screen("call-done", cx);
    let shape = |cx: &mut TestAppContext| {
        fn names(state: &PanelState) -> String {
            let children: Vec<_> = state.children.iter().map(names).collect();
            match &state.info {
                PanelInfo::Panel(_) => state.panel_name.clone(),
                PanelInfo::Tabs { .. } => format!("[{}]", children.join(" ")),
                PanelInfo::Stack { axis: 0, .. } => format!("({})", children.join(" | ")),
                PanelInfo::Stack { .. } => format!("({})", children.join(" / ")),
            }
        }
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let panes = cx.read(|cx| cx.global::<Running>().steno.state.read(cx).call_panes.clone());
        panes.map(|panes| names(&panes)).unwrap_or_default()
    };
    shown.press("ctrl-cmd-right", cx);
    assert_eq!(shape(cx), "([Notes] | [Transcript])");
    shown.press("ctrl-cmd-down", cx);
    assert!(shape(cx).contains("[Notes] / [Transcript]"), "{}", shape(cx));
    shown.press("ctrl-cmd-s", cx);
    let stacked = shape(cx);
    assert!(stacked.contains("[Notes Transcript]"), "{stacked}");
    shown.press("ctrl-tab", cx);
    assert!(shown.has("Add a to-do", cx), "the Notes are in front now");

    // The next Call has the same panes, and its documents stack on the Notes.
    shown.step(cx, |_, cx| crate::forget_call(shown.call, cx));
    let kept = cx.read(|cx| cx.global::<Running>().steno.state.read(cx).call_panes.clone());
    cx.update(|cx| {
        let state = cx.global::<Running>().steno.state.clone();
        demo::calls::open("call-draft", &state, cx);
    });
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.global::<Running>().steno.state.read(cx).call_panes.clone()), kept);
    let window = cx.read(|cx| cx.global::<Running>().calls.values().next().unwrap().window.clone().unwrap());
    let next = Hands(window.0);
    next.step(cx, |_, _| {});
    let titles = |label: &str, cx: &mut TestAppContext| next.elements(cx).iter().any(|it| it.label() == Some(label));
    assert!(["Transcript", "Notes", "a mail to Sam"].iter().all(|title| titles(title, cx)));
}

#[gpui_kit::test]
fn a_draft_can_be_deleted_and_brought_back(cx: &mut TestAppContext) {
    let shown = screen("call-draft", cx);
    let papers = shown.page(cx).papers;
    shown.press("ctrl-tab", cx);
    shown.press("ctrl-tab", cx);
    for _ in 0..2 {
        shown.tab_to("Delete the draft", cx);
        shown.press("enter", cx);
        assert!(shown.page(cx).papers.is_empty() && !shown.has("Delete the draft", cx), "its pane is gone too");
        assert!(shown.elements(cx).iter().any(has_focus), "the keyboard is still somewhere");
        shown.tab_to("Undo", cx);
        shown.press("enter", cx);
        assert_eq!(shown.page(cx).papers, papers);
        assert!(!shown.has("Undo", cx));
    }
    shown.tab_to("Delete the draft", cx);
    shown.press("enter", cx);
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    shown.step(cx, |_, _| {});
    assert!(!shown.has("Undo", cx));
}

#[gpui_kit::test]
fn a_draft_is_asked_for_in_one_line_and_can_be_edited(cx: &mut TestAppContext) {
    let shown = with_a_draft(cx);
    shown.tab_to("Save as PDF", cx);
    shown.press("enter", cx);
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| None);
    shown.tab_to("Edit", cx);
    shown.press("enter", cx);
    shown.press("cmd-a", cx);
    shown.step(cx, |window, cx| window.input("Bring gloves.", cx));
    assert_eq!(shown.page(cx).papers[0].sheet.text().trim(), "Bring gloves.");
}

/// The window with a document that a model just made.
fn with_a_draft(cx: &mut TestAppContext) -> Screen {
    let shown = screen("call-done", cx);
    shown.tab_to("New", cx);
    shown.press("enter", cx);
    shown.step(cx, |window, cx| window.input("a list for Robin", cx));
    shown.press("enter", cx);
    assert!(shown.has("a list for Robin", cx), "its pane is in front");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(shown.page(cx).papers[0].work, Work::Done);
    shown
}

#[gpui_kit::test]
fn a_draft_opens_in_t3_code_and_only_a_long_one_takes_the_clipboard(cx: &mut TestAppContext) {
    let mine = || Some(ClipboardItem::new_string("something of the owner".into()));
    let why = "It's too long for a link, so paste it there from the clipboard";
    // Its pane comes to the front.
    let open = |scene: &str, cx: &mut TestAppContext| {
        let shown = screen(scene, cx);
        shown.press("ctrl-tab", cx);
        shown.press("ctrl-tab", cx);
        shown
    };
    for (scene, is_long) in [("call-draft", false), ("call-long-draft", true)] {
        let shown = open(scene, cx);
        cx.write_to_clipboard(mine().unwrap());
        let text = shown.page(cx).papers[0].sheet.text();
        let before = cx.opened_url();
        shown.tab_to("Open in T3 Code", cx);
        assert_eq!(cx.opened_url(), before);
        shown.press("enter", cx);
        let link = cx.opened_url().unwrap();
        assert_eq!(shown.has(why, cx), is_long);
        if is_long {
            assert_eq!(link, "t3code://new?prompt=a%20mail%20to%20Sam%3A");
            assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()), Some(text));
        } else {
            assert_eq!(Some(link), crate::t3_code::link(&text));
            assert_eq!(cx.read_from_clipboard(), mine());
        }
        // Nobody hands over what isn't done.
        shown.tab_to("Edit", cx);
        shown.press("enter", cx);
        assert!(!shown.has("Open in T3 Code", cx));
    }
    for (scene, is_there) in [("call-writing", true), ("call-draft", false), ("call-board", true)] {
        let shown = open(scene, cx);
        cx.update(|cx| {
            let state = cx.global::<Running>().steno.state.clone();
            state.update(cx, |state, cx| {
                state.has_t3_code = is_there;
                cx.notify();
            });
        });
        assert!(shown.has("Delete the draft", cx) || shown.has("Show All", cx), "{scene}");
        assert!(!shown.has("Open in T3 Code", cx), "{scene}");
    }
}

#[gpui_kit::test]
fn the_notes_say_why_they_stopped(cx: &mut TestAppContext) {
    let shown = screen("call-no-key", cx);
    assert!(shown.has("The key or the sign-in isn't accepted", cx));
}

#[gpui_kit::test]
fn a_folder_for_drafts_is_picked_and_taken_away_again(cx: &mut TestAppContext) {
    let shown = screen("call-done", cx);
    shown.tab_to("New", cx);
    shown.press("enter", cx);
    shown.step(cx, |window, cx| window.input("a list for Robin", cx));
    let says = |text: &str, cx: &mut TestAppContext| {
        let all = shown.elements(cx);
        all.iter().any(|it| it.label().is_some_and(|label| label.contains(text)))
    };
    shown.tab_to("Choose Folder…", cx);
    shown.press("enter", cx);
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files);
        Some(vec!["/Users/mara/garden-site".into()])
    });
    cx.run_until_parked();
    assert_eq!(shown.page(cx).project, Some(crate::calls::Project::at("/Users/mara/garden-site".into())));
    assert!(says("Stop letting drafts read garden-site", cx));
    shown.tab_to("Stop letting drafts read garden-site", cx);
    shown.press("enter", cx);
    assert_eq!(shown.page(cx).project, None);
    // What the owner typed before that is still there.
    shown.tab_to("Draft", cx);
    shown.press("enter", cx);
    assert!(shown.has("a list for Robin", cx));
}

#[gpui_kit::test]
fn a_whiteboard_is_asked_for_in_the_same_line(cx: &mut TestAppContext) {
    let shown = screen("call-done", cx);
    shown.tab_to("New", cx);
    shown.press("enter", cx);
    shown.step(cx, |window, cx| window.input("how the water runs", cx));
    shown.tab_to("Whiteboard", cx);
    shown.press("enter", cx);
    assert!(shown.has("how the water runs", cx), "its pane is in front");
    assert!(shown.has("Box: Rain on the shed roof, in Shed, arrow to Two barrels, 200 litres each", cx));
}

/// What the Engine hears when the window closes, after the owner did this.
fn closed(shown: Screen, cx: &mut TestAppContext) -> Vec<Action> {
    HELD.set(Some(Vec::new()));
    let Screen { hands, view, call, .. } = shown;
    drop(view);
    cx.update(|cx| crate::forget_call(call, cx));
    cx.update_window(hands.0, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    HELD.take().unwrap()
}

/// Whoever closes the window is done writing. The Engine lets go of the Call after that, so it has to hear about the text first.
#[gpui_kit::test]
fn closing_the_window_ends_what_the_owner_writes(cx: &mut TestAppContext) {
    let shown = screen("call-board", cx);
    ["ctrl-tab", "ctrl-tab", "tab", "enter"].into_iter().for_each(|key| shown.press(key, cx));
    shown.step(cx, |window, cx| window.input("S", cx));
    let held = closed(shown, cx);
    assert!(matches!(&held[..], [Action::Call(Wish::End(..)), Action::Call(Wish::Close(_))]), "{held:?}");
}

#[gpui_kit::test]
fn closing_the_window_ends_a_document_that_the_owner_writes(cx: &mut TestAppContext) {
    let shown = with_a_draft(cx);
    HELD.set(Some(Vec::new()));
    shown.tab_to("Edit", cx);
    shown.press("enter", cx);
    let held = HELD.take().unwrap();
    assert!(matches!(&held[..], [Action::Call(Wish::Begin(..))]), "it begins with the keyboard in it: {held:?}");
    let held = closed(shown, cx);
    assert!(matches!(&held[..], [Action::Call(Wish::End(..)), Action::Call(Wish::Close(_))]), "{held:?}");
}

#[gpui_kit::test]
fn an_empty_document_can_still_be_done_and_written_in(cx: &mut TestAppContext) {
    let shown = with_a_draft(cx);
    shown.tab_to("Edit", cx);
    ["enter", "cmd-a", "backspace"].into_iter().for_each(|key| shown.press(key, cx));
    assert_eq!(shown.page(cx).papers[0].sheet.text().trim(), "");
    // Tab belongs to the text, and this goes to the next pane.
    shown.press("ctrl-tab", cx);
    shown.tab_to("Done", cx);
    shown.press("enter", cx);
    shown.tab_to("Edit", cx);
    shown.press("enter", cx);
    shown.step(cx, |window, cx| window.input("Bring gloves.", cx));
    assert_eq!(shown.page(cx).papers[0].sheet.text().trim(), "Bring gloves.");
    // Escape is Done too, and Tab goes on from there.
    shown.press("escape", cx);
    assert!(!shown.has("Done", cx) && shown.has("Edit", cx));
    shown.tab_to("Edit", cx);
}

#[gpui_kit::test]
fn the_line_says_only_what_matters_most(cx: &mut TestAppContext) {
    let now = |scene: &str, cx: &mut TestAppContext| {
        let shown = screen(scene, cx);
        let page = shown.page(cx);
        super::shown(page.status.as_ref(), &page).text
    };
    for (scene, text) in [
        ("call", "Steno can't see when you're muted in Teams"),
        ("call-muted", "Muted"),
        ("call-lost", "No sound from Teams"),
        ("call-full", "The disk is full, so nothing new is kept"),
        ("call-forbidden", "Steno may not record"),
        ("call-remind", "Tell everyone that you're writing this down"),
        ("call-ending", "Writing down the last words…"),
        ("call-tidying", "Finishing the Notes…"),
        ("call-done", ""),
        ("call-unfinished", "The Notes aren't finished"),
        ("call-waits", "The Notes aren't made yet"),
    ] {
        assert_eq!(now(scene, cx), text, "{scene}");
    }
    let mut page = screen("call", cx).page(cx);
    page.status.as_mut().unwrap().trouble.push(steno_core::call::Trouble::WordsMissing);
    let text = super::shown(page.status.as_ref(), &page).text;
    assert_eq!(text, "The speech model stopped. The sound is kept, and Steno tries again.");
}

/// How long the Mac works on one picture, while two hours of text grow and scroll. The screen gives 8 ms for it, or 16.
/// `cargo test --release` says what the owner gets.
#[gpui_kit::test]
fn two_hours_of_text_draw_in_time(cx: &mut TestAppContext) {
    let shown = screen("call-long", cx);
    shown.step(cx, |_, _| {});
    let mut times = Vec::new();
    for step in 0..600 {
        if step % 3 == 0 {
            cx.executor().advance_clock(Duration::from_millis(50));
        }
        shown.step(cx, |window, cx| {
            let pane = shown.view.read(cx).transcript.clone();
            // Up and down, about as fast as somebody looks for something.
            pane.update(cx, |pane, _| pane.list.scroll_by(px(if step % 200 < 120 { -90. } else { 90. })));
            let began = std::time::Instant::now();
            window.render_frame(cx);
            times.push(began.elapsed());
        });
    }
    times.sort_unstable();
    let [half, most, longest] = [300, 594, 599].map(|at| times[at]);
    println!("a picture takes {half:.1?}, 99 of 100 take less than {most:.1?}, and the longest {longest:.1?}");
    assert!(half < Duration::from_millis(if cfg!(debug_assertions) { 40 } else { 8 }), "{half:?}");
}

#[gpui_kit::test]
fn quitting_during_a_call_asks_first(cx: &mut TestAppContext) {
    let shown = screen("call", cx);
    let window = |cx: &mut TestAppContext| {
        cx.read(|cx| cx.global::<Running>().calls.values().next().and_then(|open| open.window.clone()))
    };
    // The window is closed, and the Call goes on without it. The question brings it back.
    cx.update_window(shown.hands.0, |_, window, cx| {
        crate::forget_call(shown.call, cx);
        window.remove_window();
    })
    .unwrap();
    assert!(window(cx).is_none());
    cx.update(crate::ask_to_leave);
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(window(cx).is_some() && cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(window(cx).is_some() && !cx.has_pending_prompt());
}

/// Models make the Notes while the owner types in them.
#[gpui_kit::test]
fn what_the_owner_types_stays_when_a_model_changes_the_same_thing(cx: &mut TestAppContext) {
    let shown = screen("call-done", cx);
    let line = shown.page(cx).notes.lines()[1].clone();
    shown.tab_to(&format!("Edit: {line}"), cx);
    shown.press("enter", cx);
    shown.press("cmd-a", cx);
    shown.step(cx, |window, cx| window.input("Measure it twice", cx));
    // The model made one line of this one and another.
    let mut notes = shown.page(cx).notes;
    notes.remove(line.id);
    shown.change(Change::Notes(Box::new(notes)), cx);
    shown.press("enter", cx);
    let page = shown.page(cx);
    let kept = page.notes.lines().iter().find(|line| line.text == "Measure it twice").expect("the owner's words");
    assert_eq!(kept.kind, line.kind);

    shown.tab_to("Title of the call", cx);
    shown.press("cmd-a", cx);
    shown.step(cx, |window, cx| window.input("Our garden", cx));
    shown.change(Change::Title("A title from the Notes".into()), cx);
    shown.press("enter", cx);
    assert_eq!(shown.page(cx).title, "Our garden");
    // Without anything typed, the new title is in the field.
    shown.change(Change::Title("Beds and ponds".into()), cx);
    shown.press("enter", cx);
    assert_eq!(shown.page(cx).title, "Beds and ponds");
}

/// The turn still shows its raw text, because the owner clicked in it, and the cleaned one is much shorter.
#[gpui_kit::test]
fn a_double_click_on_a_turn_that_was_just_cleaned_is_about_what_is_shown(cx: &mut TestAppContext) {
    let shown = screen("call-done", cx);
    let page = shown.page(cx);
    let last = page.transcripts[&SourceId(1)].turns.last().unwrap().clone();
    let text = "uh well i think that we could maybe ask the neighbours über den Zaun";
    let id = TurnId { number: last.id.number + 1, ..last.id };
    let turn = Turn { id, start: last.end + 16_000, end: last.end + 80_000, text: text.into(), ..last };
    let changes = vec![TurnChange::Started(turn), TurnChange::Finished(id)];
    shown.change(Change::Heard(id.source, Update { changes, ..Update::default() }), cx);
    shown.step(cx, |_, cx| shown.view.read(cx).transcript.clone().update(cx, |pane, cx| pane.go_to(id, cx)));
    let byte = text.find("Zaun").unwrap() + 1;
    let place = shown.transcript(cx, |pane, cx| pane.position_of(Place { turn: id, byte }, cx)).expect("it is painted");
    shown.step(cx, |window, cx| window.pointer_down(place, MouseButton::Left, cx));
    shown.step(cx, |window, cx| window.pointer_up(place, MouseButton::Left, cx));
    shown.change(Change::Cleaned(id, "Ask the neighbours ü".into()), cx);
    let click = MouseDownEvent { position: place, button: MouseButton::Left, click_count: 2, ..Default::default() };
    shown.step(cx, |window, cx| window.dispatch_event(PlatformInput::MouseDown(click), cx));
    assert_eq!(shown.transcript(cx, TranscriptPane::selected_text), "Zaun");
}

#[gpui_kit::test]
fn the_line_always_says_whether_the_owner_is_heard(cx: &mut TestAppContext) {
    let shown = screen("call-remind", cx);
    assert!(shown.has("Your microphone is in the call", cx) && shown.has("Copy Sentence", cx));
    let mut status = shown.page(cx).status.unwrap();
    for muted_by in [MutedBy::Steno, MutedBy::App, MutedBy::Dictation] {
        status.muted_by = Some(muted_by);
        shown.change(Change::Status(Some(status.clone())), cx);
        assert!(shown.has("Your microphone is not in the call", cx) && shown.has("Copy Sentence", cx));
    }
    let page = shown.page(cx);
    assert_eq!(super::shown(page.status.as_ref(), &page).text, "Muted while you dictate");
}

/// A line that was said more than once has its turns in any order.
#[gpui_kit::test]
fn a_line_leads_to_the_moment_beside_it(cx: &mut TestAppContext) {
    let page = screen("call-done", cx).page(cx);
    let [early, late] = [turn(1, 1), turn(1, 4)].map(|id| page.turn(id).unwrap().clone());
    let line = |turns: &[TurnId], at| steno_notes::Line { turns: turns.into(), at, ..page.notes.lines()[0].clone() };
    for (at, expected) in [(late.start, &late), (early.start, &early)] {
        for turns in [[early.id, late.id], [late.id, early.id]] {
            assert_eq!(notes::said_at(&line(&turns, at), &page), Some((expected.id, expected.start)));
        }
    }
    assert_eq!(notes::said_at(&line(&[], 0), &page), None);
}
