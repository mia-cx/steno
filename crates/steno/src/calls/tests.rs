//! Drives whole Calls with made-up people and models, and with a real store.
use super::{made_up::*, *};
use crate::{
    made_up::Disk,
    state::{Cloud, Secret, State},
};
use core::prelude::v1::test;
use serde_json::json;
use std::fs;
use steno_board::{Step, Typing};
use steno_core::{
    call::{Lost, MutedBy, Trouble},
    transcript::SourceId,
};
use steno_store::{Audio, Gap};

fn seconds(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

fn who(name: &str, text: &str) -> (String, String) {
    (name.into(), text.into())
}

#[test]
fn a_call_goes_from_the_first_word_to_its_file() {
    let mut room = Room::new();
    let folder = tempfile::tempdir().unwrap();
    room.settings.folder = Some(folder.path().into());
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    assert_eq!(room.fake().app.as_deref(), Some("com.microsoft.teams2"));
    let status = room.seen.as_ref().unwrap().status.clone().unwrap();
    assert!(status.reminds && status.offers_mute && status.trouble == [Trouble::MuteUnknown]);
    room.wish(Wish::Reminded);
    assert!(!room.seen.as_ref().unwrap().status.as_ref().unwrap().reminds);

    room.talk("uh we meet on", "", "");
    let seen = room.seen.as_ref().unwrap();
    assert!(seen.transcripts[&SourceId(0)].growing.is_some(), "the window shows words while somebody talks");
    room.talk("friday ... ... ...", "... with the team", "and then lunch");
    room.talk("... ... ...", "... ... ...", "");
    let whole =
        [who("You", "we meet on friday"), who("Speaker 1", "with the team"), who("Speaker 2", "and then lunch")];
    assert_eq!(said(room.seen.as_ref().unwrap()), whole);
    assert_eq!(room.fake().now.as_ref().unwrap().title, "Teams");

    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert!(!room.fake().is_recording && room.fake().now.is_none());
    let seen = room.seen.clone().unwrap();
    assert_eq!((said(&seen), &seen.status, &seen.title[..]), (whole.to_vec(), &None, "The next meeting"));
    let notes: Vec<_> = seen.notes.lines().iter().map(|line| line.to_string()).collect();
    assert_eq!(notes, ["Meet on friday", "Who has lunch?"]);
    assert_eq!(seen.notes.summary, "They meet on friday.");
    room.write_files();
    // The same from the store.
    let stored = room.page(call);
    assert_eq!((stored.notes, stored.title, stored.cleaned), (seen.notes, seen.title, seen.cleaned));
    assert!(matches!(room.last().state, CallState::Complete(_)));
    let file = fs::read_dir(folder.path()).unwrap().next().expect("a file").unwrap();
    let text = fs::read_to_string(file.path()).unwrap();
    assert!(text.contains("# The next meeting") && text.contains("we meet on friday"), "{text}");
    // Both sides can be heard again.
    let store = Store::open(&room.store, &*room.keys).unwrap();
    for source in [0, 1] {
        assert!(store.listen(Audio::Call(call, SourceId(source))).unwrap().unwrap().end() > 0);
    }
}

#[test]
fn everybody_in_a_room_is_told_apart() {
    let mut room = Room::new();
    room.wish(Wish::Start(None));
    room.talk("we meet on friday ... ... ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let call = room.last();
    assert_eq!(room.said(call.id), [who("Speaker 1", "we meet on friday")]);
    assert_eq!(call.sources.len(), 1);
}

/// What was said while Steno was muted is nowhere, whatever happens.
#[test]
fn muted_words_stay_nowhere() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.talk("we meet ... ...", "", "");
    room.wish(Wish::Mute(true));
    assert_eq!(room.fake().now.as_ref().unwrap().muted_by, Some(MutedBy::Steno), "the button answers at once");
    room.talk("my address ... ...", "on friday", "");
    // A crash doesn't end a mute.
    room.restart();
    assert_eq!(room.fake().now.as_ref().unwrap().muted_by, Some(MutedBy::Steno));
    room.talk("my address again ...", "at ten", "");
    room.wish(Wish::Mute(false));
    room.talk("with lunch ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let said = room.said(call);
    let own: Vec<_> = said.iter().filter(|(name, _)| name == "You").map(|(_, text)| text.as_str()).collect();
    assert_eq!(own, ["we meet", "with lunch"]);
    assert!(words(&said).contains(&"ten"), "the others are still heard");
    // Not in the sound either.
    let store = Store::open(&room.store, &*room.keys).unwrap();
    let mut sound = store.listen(Audio::Call(call, SourceId(0))).unwrap().unwrap();
    let heard: Vec<f32> = sound.pieces_from(0).flat_map(|piece| piece.unwrap().samples).collect();
    let heard: Vec<_> = crate::made_up::hear(&heard).iter().map(|(word, ..)| *word).collect();
    assert_eq!(heard, ["we", "meet", "with", "lunch"]);
}

#[test]
fn sound_that_comes_late_belongs_to_its_own_side_of_a_mute() {
    let mut room = Room::new();
    room.wish(Wish::Start(None));
    room.talk("we meet", "", "");
    // The owner says "address", mutes, says "my", and unmutes. All of it arrives afterwards.
    let sound = crate::made_up::say("address my on");
    room.now += seconds(0) + Duration::from_millis(400);
    room.wish(Wish::Mute(true));
    room.now += Duration::from_millis(400);
    room.wish(Wish::Mute(false));
    room.now += Duration::from_millis(400);
    let chunk = steno_mac::microphone::Chunk { at: 12_800, samples: sound };
    let audio = steno_mac::microphone::Event::Audio(chunk.clone());
    let call = room.fake().recording.0;
    room.send(Input::Sound { call, event: steno_mac::call::Event::Microphone(audio) });
    room.send(Input::Sound { call, event: steno_mac::call::Event::Voice(chunk) });
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let said = room.said(room.last().id);
    assert_eq!(words(&said), ["we", "meet", "address", "on"]);
}

#[test]
fn whenever_the_app_dies_the_call_goes_on() {
    // Every crash takes a while to try, so this takes every fifth step, and six of them at a time.
    std::thread::scope(|threads| {
        for first in 1..=6 {
            threads.spawn(move || (first * 5..).step_by(30).find(|step| !goes_on_after(*step)));
        }
    });
}

/// Plays a whole Call that dies at this step. Says whether it came that far.
fn goes_on_after(step: usize) -> bool {
    let spoken = ["we", "meet", "on", "friday", "with", "the", "team", "at", "ten", "and", "then", "have", "lunch"];
    // Steno is back after some seconds.
    let comes_back = |room: &mut Room| {
        let has_died = room.calls.is_none();
        if has_died {
            room.now += seconds(8);
            room.restart();
        }
        has_died
    };
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.dies_after = Some(step);
    room.talk("we meet ... ... ...", "... ... on friday", "");
    room.wish(Wish::Name(call, SpeakerId { source: SourceId(1), number: 0 }, "Noor".into()));
    room.wish(Wish::AddNote(call, steno_notes::Kind::ToDo, "Call Sam".into()));
    room.wish(Wish::Mute(true));
    room.talk("my address again ...", "with the team", "");
    room.wish(Wish::Mute(false));
    let died_early = comes_back(&mut room);
    if died_early {
        assert!(room.fake().is_recording, "it records again after {step}");
        room.wish(Wish::Mute(false));
    }
    room.talk("at ten ... ... ...", "... ... and then have lunch", "");
    let mut has_died = comes_back(&mut room) || died_early;
    room.wish(Wish::Stop);
    room.wait(seconds(20));
    if comes_back(&mut room) {
        has_died = true;
        // The crash can have been before the end was stored.
        room.wish(Wish::Stop);
        room.wait(seconds(20));
    }

    let (stored, said) = (room.page(call), room.said(call));
    let heard = words(&said);
    let after = format!("{heard:?} after a crash at {step}");
    assert!(matches!(room.last().state, CallState::Complete(_)), "{after}");
    assert!(stored.turns().iter().all(|turn| stored.cleaned.contains_key(&turn.id)), "{after}");
    // The last second before a crash can be missing. Nothing is there twice, and nothing that was muted.
    let mut once = heard.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), heard.len(), "{after}");
    assert!(heard.iter().all(|word| spoken.contains(word)), "{after}");
    if died_early {
        for word in ["at", "ten", "and", "then", "have", "lunch"] {
            assert!(heard.contains(&word), "{word} is missing: {after}");
        }
        assert!(stored.gaps.iter().any(|gap| gap.source.is_none()) || step < 40, "{after}");
    }
    if !has_died {
        assert_eq!(heard.len(), spoken.len());
        assert_eq!(stored.gaps, []);
        assert!(said.contains(&who("Noor", "on friday with the team")), "{said:?}");
        assert!(stored.notes.lines().iter().any(|line| line.text == "Call Sam" && line.is_from_owner));
    }
    has_died
}

#[test]
fn what_the_owner_did_is_there_after_a_crash() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet ... ...", "on friday ... ...");
    let [one, two] = [0, 1].map(|number| SpeakerId { source: SourceId(1), number });
    room.wish(Wish::Name(call, one, "Noor".into()));
    room.wish(Wish::Join(call, two, one));
    room.wish(Wish::Title(call, "Plans".into()));
    room.wish(Wish::AddNote(call, steno_notes::Kind::ToDo, "Call Sam".into()));
    room.restart();
    room.wish(Wish::Open(call));
    let seen = room.seen.as_ref().unwrap();
    assert_eq!(said(seen), [who("Noor", "we meet"), who("Noor", "on friday")]);
    assert_eq!(seen.notes.lines().last().map(|line| line.text.as_str()), Some("Call Sam"));
    room.wish(Wish::Split(call, two));
    assert_eq!(said(room.seen.as_ref().unwrap())[1].0, "Speaker 2");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(room.last().title, "Plans", "the Notes don't change a title of the owner's");
    // Notes that the owner changed stay, and the ones that they removed don't come back.
    let notes = room.page(call).notes;
    let mut line = notes.lines().iter().find(|line| line.text == "Meet on friday").expect("a decision").clone();
    line.text = "Meet on friday at ten".into();
    room.wish(Wish::EditNote(call, Box::new(line)));
    let sam = notes.lines().iter().find(|line| line.text == "Call Sam").unwrap().id;
    room.wish(Wish::RemoveNote(call, sam));
    let notes = room.page(call).notes;
    assert_eq!(notes.lines().iter().map(|line| line.text.as_str()).collect::<Vec<_>>(), ["Meet on friday at ten"]);
}

#[test]
fn a_small_mac_makes_the_notes_after_the_call() {
    let mut room = Room::new();
    room.settings.memory = 8;
    room.restart();
    room.wish(teams());
    room.talk("we meet on friday ... ... ...", "", "");
    room.wait(seconds(3));
    assert!(room.fake().asked.is_empty());
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(room.page(room.last().id).notes.lines().len(), 1);

    // The same when macOS runs out of memory.
    let mut room = Room::new();
    room.wish(teams());
    room.fake().pressure = Pressure::Some;
    room.wait(seconds(3));
    room.talk("we meet on friday ... ... ...", "", "");
    assert!(room.fake().asked.is_empty());
    room.fake().pressure = Pressure::None;
    room.wait(seconds(60));
    room.talk("and then lunch with the team ... ...", "", "");
    assert!(!room.fake().asked.is_empty());
}

#[test]
fn speech_that_falls_behind_catches_up_from_the_disk() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.fake().is_slow = true;
    room.talk("we meet ... ...", "", "");
    for _ in 0..9 {
        room.talk("", "... ... ... ... ... ... ... ... ... ...", "");
    }
    // It hears nothing for longer than the sound stays in memory. Then it dies, and the rest comes from the disk.
    room.talk("on friday ... ...", "", "");
    room.restart();
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(words(&room.said(call)), ["we", "meet", "on", "friday"]);
}

#[test]
fn trouble_shows_and_goes() {
    let mut room = Room::new();
    room.fake().is_forbidden = true;
    room.wish(Wish::Start(None));
    room.wish(Wish::Open(room.last().id));
    let trouble = |room: &Room| room.seen.as_ref().unwrap().status.as_ref().unwrap().trouble.clone();
    assert_eq!(trouble(&room), [Trouble::Lost(SourceId(0), Lost::NoPermission)]);
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert!(matches!(room.last().state, CallState::Complete(_)));

    let mut room = Room::new();
    room.wish(teams());
    room.wish(Wish::Open(room.last().id));
    room.talk("we", "meet", "");
    room.fake().is_app_open = false;
    let app = |name: Option<&str>| {
        let device = steno_mac::microphone::Event::Device(name.map(str::to_owned));
        Input::Sound { call: 1, event: steno_mac::call::Event::App(device) }
    };
    room.send(app(None));
    assert!(trouble(&room).contains(&Trouble::Lost(SourceId(1), Lost::AppQuit)));
    room.send(app(Some("Teams")));
    assert_eq!(trouble(&room), [Trouble::MuteUnknown]);
}

#[test]
fn a_full_disk_shows_and_loses_no_words() {
    let disk = Disk::new();
    let mut room = Room::new();
    room.store = disk.path().join("store");
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("we meet ... ...", "", "");
    disk.fill();
    room.talk("on friday ... ...", "with the team ... ...", "");
    let has_trouble =
        |room: &Room| room.seen.as_ref().unwrap().status.as_ref().unwrap().trouble.contains(&Trouble::DiskFull);
    assert!(has_trouble(&room));
    disk.make_room();
    room.talk("at ten ... ...", "", "");
    assert!(!has_trouble(&room));
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let said = room.said(call);
    let mut heard = words(&said);
    heard.sort_unstable();
    assert_eq!(heard, ["at", "friday", "meet", "on", "team", "ten", "the", "we", "with"]);
}

#[test]
fn a_document_hides_names_from_a_service_and_keeps_what_the_owner_wrote() {
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.settings.hides = vec![steno_redact::Kind::Name];
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Name(call, SpeakerId { source: SourceId(1), number: 0 }, "Pieter Jansen".into()));
    room.fake().asked.clear();
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    let asked = room.fake().asked.last().unwrap().clone();
    assert!(!asked.contains("Pieter") && asked.contains("[person 1]") && asked.contains("friday"), "{asked}");
    let paper = |room: &Room| room.seen.as_ref().unwrap().papers[0].clone();
    assert_eq!((paper(&room).name.as_str(), paper(&room).work), ("a mail to Sam.md", Work::Done));
    assert!(paper(&room).sheet.text().contains("Pieter Jansen"), "{}", paper(&room).sheet.text());

    edit(&mut room, call, "a mail to Sam.md", "Hello Sam,\n\nWe meet.");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(room.page(call).papers[0].sheet.text(), "Hello Sam,\n\nWe meet.\n");
    // The same words again give another document.
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    assert_eq!(room.page(call).papers.len(), 2);
}

/// The words on the first whiteboard, as this shows it.
fn on_board(page: &Page) -> Vec<String> {
    let board = page.papers[0].sheet.board().expect("a whiteboard").board();
    board.boxes().map(|thing| board.drawing().words(thing.id()).to_owned()).collect()
}

#[test]
fn a_whiteboard_grows_during_the_call_and_hides_names_from_a_service() {
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.settings.hides = vec![steno_redact::Kind::Name];
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Name(call, SpeakerId { source: SourceId(1), number: 0 }, "Pieter Jansen".into()));
    room.fake().asked.clear();
    room.wish(Wish::Board(call, "who does what".into()));
    let seen = |room: &Room| on_board(room.seen.as_ref().unwrap());
    // The model only knows a stand-in, and the owner sees who it is.
    assert_eq!(seen(&room), ["Friday", "Pieter Jansen"]);
    assert_eq!(room.seen.as_ref().unwrap().papers[0].name, "who does what.excalidraw");

    // The owner makes one of the boxes theirs, and the model goes on around it.
    let board = room.seen.as_ref().unwrap().papers[0].sheet.board().unwrap().clone();
    let before = board.board().drawing().clone();
    let id = before.find("Friday").unwrap().id().to_owned();
    let mut after = before.clone();
    after.write(&id, "Friday at ten");
    room.wish(Wish::EditBoard(call, "who does what.excalidraw".into(), Step::between(&before, &after).into()));
    room.talk("", "and then lunch on friday with the team ... ... ...", "");
    room.wait(seconds(60));
    room.talk("at ten on friday ... ... ...", "", "");
    assert_eq!(seen(&room), ["Friday at ten", "Pieter Jansen", "Lunch"]);
    let asked = |room: &mut Room| -> Vec<String> {
        room.fake().asked.iter().filter(|text| text.contains("who does what")).cloned().collect()
    };
    let during = asked(&mut room).len();
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert!(asked(&mut room).len() > during, "it reads everything once more after the Call");
    assert!(asked(&mut room).iter().all(|text| !text.contains("Pieter")), "{:#?}", asked(&mut room));
    assert_eq!(on_board(&room.page(call)), ["Friday at ten", "Pieter Jansen", "Lunch"]);
}

/// Nobody can tell that the first 15 digits are private, so a service may not get those either.
#[test]
fn a_card_number_that_the_owner_types_on_a_whiteboard_goes_to_no_service() {
    const CARD: &str = "4111 1111 1111 1111";
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.settings.hides = vec![steno_redact::Kind::Card];
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Board(call, "who does what".into()));
    let shown = |room: &Room| room.seen.as_ref().unwrap().papers[0].sheet.board().unwrap().board().drawing().clone();
    let id = shown(&room).find("Friday").unwrap().id().to_owned();
    let asked = |room: &mut Room| -> Vec<String> {
        room.fake().asked.iter().filter(|text| text.contains("who does what")).cloned().collect()
    };
    let before = asked(&mut room).len();
    let mut typing = Typing::new(&id);
    room.wish(Wish::Begin(call, "who does what.excalidraw".into(), id.clone()));
    for end in 1..=CARD.len() {
        let step = typing.types(&shown(&room), &CARD[..end]);
        room.wish(Wish::EditBoard(call, "who does what.excalidraw".into(), step.into()));
        // The model goes on during that.
        if end % 5 == 0 {
            room.talk("", "and then lunch on friday with the team ... ... ...", "");
            room.wait(seconds(60));
        }
    }
    assert!(asked(&mut room).len() > before);
    room.wish(Wish::End(call, "who does what.excalidraw".into()));
    room.talk("at ten on friday ... ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(on_board(&room.page(call))[0], CARD);
    let asked = asked(&mut room);
    assert!(asked.last().unwrap().contains("[payment card 1]"), "{asked:#?}");
    assert!(asked.iter().all(|text| !text.contains("41")), "{asked:#?}");
}

#[test]
fn a_whiteboard_gets_a_file_once_its_call_is_over() {
    let mut room = Room::new();
    let folder = tempfile::tempdir().unwrap();
    room.settings.folder = Some(folder.path().into());
    room.settings.drafts = Some(TextModel::Codex);
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Board(call, "the plan".into()));
    room.write_files();
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0, "as with its Markdown file");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    room.write_files();
    let copy = || {
        let all = fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().path());
        let path = all.into_iter().find(|path| path.extension().is_some_and(|end| end == "excalidraw"));
        fs::read_to_string(path.expect("a copy")).unwrap()
    };
    assert!(copy().contains("Friday"));
    // The owner goes on with it afterwards.
    let board = room.page(call).papers[0].sheet.board().unwrap().board().drawing().clone();
    let id = board.find("Friday").unwrap().id().to_owned();
    let mut after = board.clone();
    after.write(&id, "Saturday");
    room.wish(Wish::EditBoard(call, "the plan.excalidraw".into(), Step::between(&board, &after).into()));
    room.write_files();
    assert!(copy().contains("Saturday"));
}

#[test]
fn a_document_from_before_there_were_whiteboards_still_opens() {
    let old = json!({ "draft": steno_notes::Draft::new("a mail"), "hidden": [["Name", "Will"]] });
    let kept: papers::Kept = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(&kept).unwrap(), old);
    let paper = kept.paper("a mail.md".into()).unwrap();
    assert!(matches!(paper.sheet, Sheet::Document(_)) && paper.hidden.len() == 1);
}

/// Changes a document as the owner does: they open the editor, type, and are done.
fn edit(room: &mut Room, call: CallId, name: &str, text: &str) {
    room.wish(Wish::Begin(call, name.into(), String::new()));
    room.wish(Wish::EditDraft(call, name.into(), text.into()));
    room.wish(Wish::End(call, name.into()));
}

/// An agent at the real socket, with an Engine that answers it.
struct AsAgent {
    socket: std::path::PathBuf,
    _agents: crate::agents::Agents,
    inputs: std::sync::mpsc::Receiver<Input>,
}

impl AsAgent {
    fn new(room: &Room, hides: &[steno_redact::Kind]) -> Self {
        use crate::agents::{Agents, Settings};
        let calls = room.calls.as_ref().unwrap();
        let (socket, log) = (room.folder.path().join("s"), room.folder.path().join("agents.log"));
        let countries = vec!["NL".into()];
        let settings = Settings { key: Some("key".into()), hides: hides.into(), countries, ..Settings::default() };
        let (sender, inputs) = std::sync::mpsc::channel();
        let store = calls.desk.store.share().unwrap();
        Self { _agents: Agents::new(store, socket.clone(), sender, Log::to(log), settings), socket, inputs }
    }

    fn parts(&self, room: &mut Room, asked: steno_mcp::Ask) -> steno_mcp::Answer {
        self.parts_while(room, asked, |_| {})
    }

    /// The owner does something each time that the agent's change is on its way to the board.
    fn parts_while(
        &self,
        room: &mut Room,
        asked: steno_mcp::Ask,
        mut owner: impl FnMut(&mut Room),
    ) -> steno_mcp::Answer {
        let socket = self.socket.clone();
        let waits = std::thread::spawn(move || steno_mcp::ask(&socket, "key", &asked));
        while !waits.is_finished() {
            if let Ok(input) = self.inputs.recv_timeout(Duration::from_millis(5)) {
                if matches!(input, Input::Drawn { .. }) {
                    owner(room);
                }
                room.send(input);
            }
        }
        waits.join().unwrap()
    }

    fn ask(&self, room: &mut Room, asked: steno_mcp::Ask) -> Result<String, String> {
        self.ask_while(room, asked, |_| {})
    }

    fn ask_while(
        &self,
        room: &mut Room,
        asked: steno_mcp::Ask,
        owner: impl FnMut(&mut Room),
    ) -> Result<String, String> {
        let text = |part: &steno_mcp::Part| match part {
            steno_mcp::Part::Text(text) => text.clone(),
            steno_mcp::Part::Png { .. } => "a picture".into(),
        };
        self.parts_while(room, asked, owner).map(|parts| parts.iter().map(text).collect::<Vec<_>>().join("\n"))
    }

    fn read(&self, room: &mut Room, call: CallId, what: &str) -> String {
        self.ask(room, steno_mcp::Ask::Read { call: call.0, what: what.into(), from: None }).unwrap()
    }

    fn change(&self, room: &mut Room, call: CallId, change: serde_json::Value) -> Result<String, String> {
        self.change_while(room, call, change, |_| {})
    }

    fn change_while(
        &self,
        room: &mut Room,
        call: CallId,
        change: serde_json::Value,
        owner: impl FnMut(&mut Room),
    ) -> Result<String, String> {
        let mut asked = json!({ "call": call.0, "board": "the plan.excalidraw" });
        asked.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        let asked = json!({ "name": "change_board", "arguments": asked });
        self.ask_while(room, serde_json::from_value(asked).unwrap(), owner)
    }
}

/// Reads everything that an agent can get about this Call.
fn read_as_agent(room: &mut Room, call: CallId) -> String {
    let agent = AsAgent::new(room, &[steno_redact::Kind::Card]);
    let list = agent.ask(room, steno_mcp::Ask::ListCalls { from: None }).unwrap();
    let listed: serde_json::Value = serde_json::from_str(&list).unwrap();
    let mut all = vec![list];
    for what in listed[0]["documents"].as_array().unwrap() {
        all.push(agent.read(room, call, what.as_str().unwrap()));
    }
    all.join("\n")
}

/// Two boxes of the owner's with an arrow, one of them with somebody's name.
fn plan() -> steno_board::Drawing {
    let mut drawing = steno_board::Drawing::default();
    for (id, text, y) in [("a", "Pieter Jansen", 0.), ("b", "Beds", 200.)] {
        drawing.draw(id, steno_board::Kind::Box, steno_board::Rect::new([0., y], [260., 60.]));
        drawing.write(id, text);
    }
    drawing.connect("c", ["a", "b"]);
    drawing
}

/// A Call with that on a whiteboard.
fn with_plan(room: &mut Room) -> CallId {
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.wish(Wish::Board(call, "the plan".into()));
    let step = Step::between(&steno_board::Drawing::default(), &plan());
    room.wish(Wish::EditBoard(call, "the plan.excalidraw".into(), step.into()));
    call
}

fn drawing(room: &Room) -> steno_board::Drawing {
    room.seen.as_ref().unwrap().papers[0].sheet.board().unwrap().board().drawing().clone()
}

#[test]
fn an_agent_draws_with_stand_ins_and_the_owner_sees_what_they_stand_for() {
    let mut room = Room::new();
    let call = with_plan(&mut room);
    let agent = AsAgent::new(&room, &steno_redact::Kind::ALL);
    assert_eq!(agent.read(&mut room, call, "the plan.excalidraw").lines().next(), Some("a| [person 1]"));
    let change = json!({
        "boxes": [
            { "id": "a", "color": "red" },
            { "id": "b", "text": "Beds of [person 1]" },
            { "id": "x", "text": "Mail [person 1]: https://example.com/?n=[person 1]" },
        ],
        "arrows": [{ "from": "b", "to": "x" }],
    });
    let said = agent.change(&mut room, call, change).unwrap();
    assert!(said.contains("x is b1 now.") && said.contains("owner's choice") && !said.contains("Pieter"), "{said}");
    let now = drawing(&room);
    assert_eq!((now.words("a"), now.words("b")), ("Pieter Jansen", "Beds of Pieter Jansen"));
    // One click on an address would send the name away.
    assert_eq!(now.words("b1"), "Mail Pieter Jansen: https://example.com/?n=[person 1]");
    let read = agent.read(&mut room, call, "the plan.excalidraw");
    assert!(read.contains("b| Beds of [person 1]") && !read.contains("Pieter"), "{read}");
    let parts =
        agent.parts(&mut room, steno_mcp::Ask::LookAtBoard { call: call.0, board: "the plan.excalidraw".into() });
    let Ok([steno_mcp::Part::Png { png }]) = parts.as_deref() else { panic!("{parts:?}") };
    assert!(png.starts_with("iVBOR"), "a PNG");
    // It stays so after a new start, and is hidden from a model as well.
    room.restart();
    assert_eq!(room.page(call).papers[0].hidden, [(steno_redact::Kind::Name, "Pieter Jansen".into())]);
    // What doesn't change anything asks nobody, and a wrong field is said.
    assert!(agent.change(&mut room, call, json!({ "remove": ["zebra"] })).unwrap().contains("isn't there"));
    assert!(agent.change(&mut room, call, json!({ "boxes": [{ "id": 7 }] })).is_err());
}

/// A board joins what has the same text, so an agent could try names on it and see which one is there.
#[test]
fn an_agent_never_finds_out_on_a_board_who_is_behind_a_stand_in() {
    let mut said = Vec::new();
    for name in ["Pieter Jansen", "Fenna de Wit"] {
        let mut room = Room::new();
        let call = with_plan(&mut room);
        let agent = AsAgent::new(&room, &steno_redact::Kind::ALL);
        agent.read(&mut room, call, "the plan.excalidraw");
        let mut all = String::new();
        for change in [
            json!({ "remove": [name] }),
            json!({ "boxes": [{ "id": name, "color": "red" }] }),
            json!({ "arrows": [{ "from": name, "to": "b" }] }),
            json!({ "boxes": [{ "id": "x", "text": name }, { "id": "y", "text": "Tap", "group": name }] }),
            json!({ "boxes": [{ "id": "b", "text": name }] }),
        ] {
            all += &agent.change(&mut room, call, change).unwrap();
            all += &agent.read(&mut room, call, "the plan.excalidraw");
        }
        assert!(all.contains("a| [person 1]"), "{all}");
        said.push(all.replace(name, "it"));
        assert!(drawing(&room).thing("a").is_some(), "nothing of the owner's went away");
    }
    assert_eq!(said[0], said[1], "a right guess looks like a wrong one");
}

#[test]
fn an_agent_waits_for_what_the_owner_holds_and_for_the_settings() {
    let mut room = Room::new();
    let call = with_plan(&mut room);
    let agent = AsAgent::new(&room, &[]);
    let name = "the plan.excalidraw";
    let change = || json!({ "boxes": [{ "id": "b", "text": "Pond" }] });
    room.wish(Wish::HoldBoard(call, name.into(), vec!["b".into()]));
    assert!(agent.change(&mut room, call, change()).unwrap_err().contains("busy"));
    assert_eq!(drawing(&room).words("b"), "Beds");
    room.wish(Wish::HoldBoard(call, name.into(), Vec::new()));
    agent.change(&mut room, call, change()).unwrap();
    assert_eq!(drawing(&room).words("b"), "Pond");
    // It was on its way when the owner turned agents off.
    let (answer, answered) = std::sync::mpsc::channel();
    let mut after = drawing(&room);
    after.delete(&["b".into()]);
    let revision = room.page(call).papers[0].sheet.board().unwrap().board().revision();
    let step = Step::between(&drawing(&room), &after).into();
    let drawn = Drawn { step, revision, own: Vec::new(), hidden: Vec::new() };
    room.send(Input::Drawn { call, name: name.into(), drawn, is_still: Box::new(|| false), answer });
    assert!(answered.recv().unwrap().is_err() && drawing(&room).words("b") == "Pond");
    // A picture has no more in it than the text: they come from the same copy, without images.
    let big =
        json!({ "boxes": (0..6_000).map(|at| json!({ "id": format!("n{at}"), "text": "n" })).collect::<Vec<_>>() });
    assert!(agent.change(&mut room, call, big).is_err(), "too much at once");
}

const PLAN: &str = "the plan.excalidraw";

/// The owner does this on the board of [`with_plan`].
fn draw(room: &mut Room, call: CallId, what: impl FnOnce(&mut steno_board::Drawing)) {
    let before = drawing(room);
    let mut after = before.clone();
    what(&mut after);
    room.wish(Wish::EditBoard(call, PLAN.into(), Step::between(&before, &after).into()));
}

fn draw_box(drawing: &mut steno_board::Drawing, id: &str, text: &str, y: f64) {
    drawing.draw(id, steno_board::Kind::Box, steno_board::Rect::new([600., y], [200., 60.]));
    drawing.write(id, text);
}

/// The change was worked out on a board that is another one by the time that it gets there.
#[test]
fn an_agent_hears_what_really_happened_on_a_board_that_changed_meanwhile() {
    let mut room = Room::new();
    let call = with_plan(&mut room);
    let agent = AsAgent::new(&room, &[]);
    let change = json!({ "boxes": [{ "id": "b1", "text": "Pond" }, { "id": "a", "color": "red" }] });
    let mut count = 0;
    let said = agent.change_while(&mut room, call, change, |room| {
        count += 1;
        if count == 1 {
            // Takes the name that the agent has for its own box.
            draw(room, call, |board| draw_box(board, "b1", "Shed", 0.));
        }
    });
    let (said, now) = (said.unwrap(), drawing(&room));
    assert_eq!((now.words("b1"), now.words("b2")), ("Shed", "Pond"), "both are there");
    assert!(said.contains("b1 is b2 now."), "{said}");
    assert_eq!(count, 2);

    // Somebody changed just what the agent wants to change, so it has to look first.
    let change = json!({ "boxes": [{ "id": "b1", "text": "Barn" }, { "id": "y", "text": "Lilies" }] });
    let said = agent.change_while(&mut room, call, change, |room| {
        draw(room, call, |board| board.write("b1", "Our shed"));
    });
    assert!(said.unwrap_err().contains("b1 says \"Our shed\" now"));
    assert!(drawing(&room).words("b1") == "Our shed" && drawing(&room).find("Lilies").is_none());

    // Somebody who never stops wins, and the agent hears that.
    let change = json!({ "boxes": [{ "id": "y", "text": "Lilies" }] });
    let said = agent.change_while(&mut room, call, change, |room| {
        draw(room, call, |board| board.shift(&["a".into()], [1., 0.]));
    });
    assert!(said.unwrap_err().contains("is changing this board right now"));
    assert!(drawing(&room).find("Lilies").is_none(), "nothing of that is there");
}

/// Nobody can tell that the first 15 digits are private, so nobody gets those either.
#[test]
fn a_card_number_that_the_owner_types_in_a_document_goes_nowhere() {
    const CARD: &str = "4111 1111 1111 1111";
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.settings.hides = vec![steno_redact::Kind::Card];
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    from_agent(&mut room, call, "from an agent", "Hi").unwrap();
    let names = ["a mail to Sam.md", "from an agent.md"];
    let text = |room: &Room, name: &str| {
        let seen = room.seen.as_ref().unwrap();
        seen.papers.iter().find(|paper| paper.name == name).unwrap().sheet.text()
    };
    let before = names.map(|name| text(&room, name));
    let mut out = String::new();
    names.iter().for_each(|name| room.wish(Wish::Begin(call, (*name).into(), String::new())));
    for end in 0..=CARD.len() {
        for (name, before) in names.iter().zip(&before) {
            let typed = format!("{before}Pay with {}", &CARD[..end]);
            room.wish(Wish::EditDraft(call, (*name).into(), typed.clone()));
            assert_eq!(text(&room, name), typed, "the owner sees it");
        }
        out += &read_as_agent(&mut room, call);
        // The models go on during that.
        if end % 5 == 0 {
            room.talk("", "and then lunch on friday with the team ... ... ...", "");
            room.wait(seconds(60));
        }
    }
    assert!(out.contains("in its words") && !out.contains("Pay with"), "an agent gets what was there before");
    for name in names {
        room.wish(Wish::End(call, name.into()));
        assert!(text(&room, name).contains(CARD));
    }
    room.talk("at ten on friday ... ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    out += &read_as_agent(&mut room, call);
    assert_eq!(out.matches("Pay with [payment card 1]").count(), 2, "{out}");
    let asked = room.fake().asked.join("\n");
    assert!(asked.contains("Pay with [payment card 1]"), "a model goes on with the whole text");
    for all in [out, asked] {
        assert!(!all.contains("41") && !all.contains("4 1") && !all.contains("with 4"), "{all}");
    }
}

/// The version that the owner had before kept whiteboards in another way.
#[test]
fn an_old_whiteboard_opens_as_a_board() {
    let node =
        |id: &str, y: i64| json!({ "id": id, "type": "text", "text": id, "x": 0, "y": y, "width": 260, "height": 60 });
    let edge = json!({ "id": "e", "fromNode": "Tap", "toNode": "Beds", "label": "at six" });
    let old = json!({
        "asked": "the plan", "canvas": { "nodes": [node("Tap", 0), node("Beds", 200)], "edges": [edge] },
        "owned": { "Tap": null }, "put": {}, "gone": { "Pump": "Pump" }, "typing": ["Beds", "Bed"], "removed": ["Pump"],
        "cut": [["Tap", "Pump"]], "is_emptied": false,
        "id_count": 3, "reader": { "position": {}, "round": 0, "limit": null },
    });
    let kept = json!({ "board": old, "hidden": [["Name", "Will"]] });
    let paper = serde_json::from_value::<papers::Kept>(kept).unwrap().paper("the plan.canvas".into()).unwrap();
    let board = paper.sheet.board().unwrap().board();
    assert!(board.read().contains("Tap| Tap") && board.read().contains("Tap>Beds| at six"), "{}", board.read());
    assert_eq!(paper.hidden.len(), 1);
    // From then on it is kept as a board.
    let kept = serde_json::to_value(papers::Kept::new(&paper)).unwrap();
    assert!(kept.get("board").is_none() && kept.get("sketch").is_some());
    let again = serde_json::from_value::<papers::Kept>(kept).unwrap().paper("the plan.canvas".into()).unwrap();
    assert_eq!(again.sheet, paper.sheet);
}

/// Sends a document as an agent does.
fn from_agent(room: &mut Room, call: CallId, name: &str, text: &str) -> Result<(), String> {
    let (answer, answered) = std::sync::mpsc::channel();
    let hidden = vec![(steno_redact::Kind::Name, "Will".into())];
    let written = Written { name: format!("{name} for agents"), text: Some("in its words".into()) };
    let is_still = Box::new(|| true);
    room.send(Input::Document { call, name: name.into(), text: text.into(), hidden, written, is_still, answer });
    answered.try_recv().unwrap()
}

#[test]
fn a_document_from_an_agent_is_new_and_no_model_changes_it() {
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    let own = room.seen.as_ref().unwrap().papers[0].sheet.text();
    room.fake().asked.clear();
    let text = "Dear Sam,\n\nWill brings the zebra.\n";
    for name in ["a mail to Sam", "a mail to Sam.md", "../../x"] {
        from_agent(&mut room, call, name, text).unwrap();
    }
    let seen = room.seen.as_ref().unwrap();
    let names: Vec<_> = seen.papers.iter().map(|paper| paper.name.as_str()).collect();
    assert_eq!(names, ["a mail to Sam.md", "a mail to Sam 2.md", "a mail to Sam 3.md", "x.md"]);
    assert_eq!((seen.papers.len(), seen.papers[0].sheet.text()), (4, own), "the window shows them at once");

    // The Call goes on and gets its last pass, and only Steno's own document changes.
    room.talk("", "and then lunch on friday with the team ... ... ...", "");
    room.wait(seconds(60));
    room.talk("at ten on friday ... ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let asked = room.fake().asked.clone();
    assert!(asked.iter().any(|text| text.contains("a mail to Sam")), "about Steno's own document");
    assert!(asked.iter().all(|text| !text.contains("zebra")), "nobody is asked about the others");
    room.restart();
    let page = room.page(call);
    let added = |page: &Page| page.papers.iter().filter(|paper| paper.sheet.text() == text).count();
    assert_eq!(added(&page), 3);
    let written = |page: &Page, name: &str| {
        let paper = page.papers.iter().find(|paper| paper.name == name).unwrap();
        assert_eq!(paper.hidden.len(), 1);
        paper.written.clone().unwrap().text
    };
    assert_eq!(written(&page, "x.md").as_deref(), Some("in its words"));
    // The owner can still change it.
    room.wish(Wish::Open(call));
    edit(&mut room, call, "x.md", "Mine");
    assert_eq!(room.page(call).papers.iter().filter(|paper| paper.sheet.text() == "Mine\n").count(), 1);
    assert_eq!(written(&room.page(call), "x.md"), None, "it isn't what the agent wrote any more");

    // An agent that goes round in circles.
    let count = (0..100).filter(|_| from_agent(&mut room, call, "again", "text").is_ok()).count();
    assert_eq!((count, room.page(call).papers.len()), (17, 21));
    assert!(from_agent(&mut room, CallId(99), "a mail", "text").is_err());
}

#[test]
fn a_deleted_document_can_be_brought_back() {
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet on friday ... ... ...", "");
    // Its first answer is still on its way.
    room.fake().thinks = false;
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    let name = "a mail to Sam.md";
    let paper = room.seen.as_ref().unwrap().papers[0].clone();
    room.wish(Wish::DeleteDraft(call, name.into()));
    room.think();
    let is_there = |room: &Room| {
        let there = [room.page(call).papers.len(), room.seen.as_ref().unwrap().papers.len()];
        assert_eq!(there[0], there[1]);
        there[0] == 1
    };
    assert!(!is_there(&room), "a late answer doesn't bring it back");
    room.wish(Wish::KeepDraft(call, Box::new(paper)));
    assert!(is_there(&room));
    let text = |room: &Room| room.page(call).papers[0].sheet.text();
    assert!(text(&room).contains("friday"), "a model goes on with it: {}", text(&room));
    // When another one has its name by now, both stay.
    for _ in 0..2 {
        let old = room.page(call).papers.iter().find(|paper| paper.name == name).unwrap().clone();
        room.wish(Wish::DeleteDraft(call, name.into()));
        from_agent(&mut room, call, "a mail to Sam", "Another").unwrap();
        room.wish(Wish::KeepDraft(call, Box::new(old)));
    }
    let page = room.page(call);
    let mut names: Vec<_> = page.papers.iter().map(|paper| paper.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["a mail to Sam 2.md", "a mail to Sam 3.md", "a mail to Sam.md"]);
    let texts: Vec<_> = page.papers.iter().map(|paper| paper.sheet.text()).collect();
    assert_eq!(texts.iter().filter(|text| *text == "Another\n").count(), 2);
    assert!(texts.iter().any(|text| text.contains("friday")), "{texts:?}");
}

#[test]
fn a_document_that_was_on_its_way_when_agents_were_turned_off_is_not_kept() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    let (answer, answered) = std::sync::mpsc::channel();
    let written = Written { name: "a.md".into(), text: None };
    let (name, text, is_still) = ("a".into(), "Hi".into(), Box::new(|| false));
    room.send(Input::Document { call, name, text, hidden: Vec::new(), written, is_still, answer });
    assert!(answered.try_recv().unwrap().is_err());
    assert_eq!(room.page(call).papers, []);
}

#[test]
fn a_closed_call_does_not_stay_in_memory() {
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    room.wish(Wish::Open(call));
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    from_agent(&mut room, call, "from an agent", "Hi").unwrap();
    let is_there = |room: &Room| room.calls.as_ref().unwrap().desk.pages.contains_key(&call);
    for drafts in [Some(TextModel::ClaudeCode), None] {
        room.settings.drafts = drafts;
        room.send(Input::Settings(room.settings.clone().into()));
        room.wish(Wish::Open(call));
        assert!(is_there(&room));
        room.wish(Wish::Close(call));
        room.wait(seconds(10));
        assert!(!is_there(&room), "{:?}", room.settings.drafts);
    }
    // What waited for a model gets one once there is one again.
    room.wish(Wish::Open(call));
    room.wish(Wish::Draft(call, "a mail to Kim".into()));
    let kim =
        |room: &Room| room.page(call).papers.iter().find(|paper| paper.name.contains("Kim")).unwrap().sheet.text();
    assert_eq!(kim(&room), "");
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.send(Input::Settings(room.settings.clone().into()));
    room.wait(seconds(10));
    assert!(kim(&room).contains("friday"));
}

/// Drafts, whiteboards and Notes all come back through this.
#[test]
fn a_model_puts_no_detail_into_an_address() {
    let mut session = redactor(&steno_redact::Kind::ALL, &["NL".into()]).session();
    session.hide("We ask Pieter Jansen.");
    let address = "https://example.com/?n=[person 1]";
    let answer = json!({ "boxes": [{ "id": "a", "text": address }], "text": format!("[person 1]: <{address}>") });
    let (text, details) = restore(Some(&session), &answer.to_string());
    let expected = json!({ "boxes": [{ "id": "a", "text": address }], "text": format!("Pieter Jansen: <{address}>") });
    assert_eq!(serde_json::from_str::<serde_json::Value>(&text).unwrap(), expected);
    assert_eq!(details.len(), 1);
}

/// A model can put a stand-in anywhere, and gets the document back in the next question.
#[test]
fn a_detail_is_hidden_wherever_it_came_back() {
    use steno_redact::Kind::*;
    let mut session = redactor(&steno_redact::Kind::ALL, &["NL".into()]).session();
    let asked = session.hide("We ask Pieter Jansen, and pay with 4111 1111 1111 1111.");
    assert_eq!(asked, "We ask [person 1], and pay with [payment card 1].");
    let answer = "x[person 1]x, 7[payment card 1], [person 1][person 1]s and [person 1].";
    let (text, details) = restore(Some(&session), answer);
    assert!(text.starts_with("xPieter Jansenx, 74111"), "{text}");
    assert_eq!(hide_all(&mut session, &text, &details), answer);
    // A name with more of it beside it is still one name.
    let details = [(Name, "Pieter".into()), (Name, "Jansen".into())];
    assert_eq!(hide_all(&mut session, "Ask Sam, or Pieter Jansen.", &details).matches("[person").count(), 2);
}

/// Whatever it asks for. Its questions have a thread and a connection of their own.
#[test]
fn an_agent_that_never_stops_asking_does_not_slow_a_call_down() {
    use crate::agents::{Agents, Settings};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use steno_core::transcript::{Checkpoint, SourceId, SpeakerId, Turn, TurnChange, TurnId, Update};
    use steno_mcp::{Ask, ask};
    let mut room = Room::new();
    let calls = room.calls.as_ref().unwrap();
    // A Call of eight hours that can be read.
    let store = calls.desk.store.share().unwrap();
    let old = store.start_call("A long one", SystemTime::UNIX_EPOCH).unwrap();
    let source = steno_store::NewSource { key: "app", name: "Teams", is_owner: false, is_steady: true };
    let source = store.add_source(old, source).unwrap();
    let mut changes = Vec::new();
    for number in 0..3_000 {
        let id = TurnId { source, number };
        let start = u64::from(number) * 160_000;
        let text =
            format!("Pieter Jansen says that {number} of the tulips go to Utrecht on 3 March, and then calls Sam.");
        let speaker = SpeakerId { source, number: number % 5 };
        changes.push(TurnChange::Started(Turn { id, speaker, start, end: start + 1, text }));
        changes.push(TurnChange::Finished(id));
    }
    let mut store = store;
    let update = Update { changes, pending: String::new(), resume_from: Checkpoint::default() };
    store.save_heard(old, SourceId(source.0), &update).unwrap();
    store.stop_call(old, SystemTime::now()).unwrap();
    store.complete_call(old).unwrap();

    room.wish(teams());
    let call = room.last().id;
    let talk = |room: &mut Room| {
        let began = Instant::now();
        room.talk("we meet on friday ...", "at ten with the team ...", "");
        began.elapsed()
    };
    let socket = room.folder.path().join("s");
    let settings = Settings { key: Some("key".into()), hides: steno_redact::Kind::ALL.into(), ..Settings::default() };
    let log = Log::to(room.folder.path().join("agents.log"));
    let agents = Agents::new(store, socket.clone(), std::sync::mpsc::channel().0, log, settings);
    let [is_over, asks] = [false, false].map(|is_on| Arc::new(AtomicBool::new(is_on)));
    let answers = Arc::new(AtomicUsize::new(0));
    let several = (0..4).map(|number| {
        let (socket, is_over, asks, answers) = (socket.clone(), is_over.clone(), asks.clone(), answers.clone());
        std::thread::spawn(move || {
            while !is_over.load(Ordering::Relaxed) {
                let read = Ask::Read { call: old.0, what: "transcript".into(), from: None };
                let asked = if number == 0 { Ask::ListCalls { from: None } } else { read };
                if !asks.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(1));
                } else if ask(&socket, "key", &asked).is_ok() {
                    answers.fetch_add(1, Ordering::Relaxed);
                }
            }
        })
    });
    let several: Vec<_> = several.collect();
    // A longer Call takes more by itself, so each of the two is as often the later one.
    let mut all = [Duration::ZERO; 2];
    for is_busy in [false, true, true, false].repeat(3) {
        asks.store(is_busy, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(30));
        all[usize::from(is_busy)] += talk(&mut room);
    }
    is_over.store(true, Ordering::Relaxed);
    several.into_iter().for_each(|asks| asks.join().unwrap());
    let ([alone, busy], answers) = (all, answers.load(Ordering::Relaxed));
    println!("alone {alone:?}, with an agent {busy:?}, {answers} answers");
    drop(agents);
    assert!(answers > 3 && busy < alone * 2, "{alone:?} became {busy:?} with {answers} answers");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(words(&room.said(call)).iter().filter(|word| **word == "ten").count(), 12, "and it misses nothing");
}

#[test]
fn a_new_call_goes_before_the_rest_of_the_last_one() {
    let mut room = Room::new();
    room.fake().thinks = false;
    room.wish(teams());
    let first = room.last().id;
    room.talk("we meet on friday ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(3));
    assert!(matches!(room.last().state, CallState::Stopped(_)), "its Notes aren't there yet");
    room.now += seconds(60);
    room.wish(Wish::Start(None));
    assert!(room.fake().is_recording && room.last().id != first);
    room.fake().thinks = true;
    room.talk("at ten ... ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(30));
    for call in [first, room.last().id] {
        let store = Store::open(&room.store, &*room.keys).unwrap();
        assert!(matches!(store.call(call).unwrap().state, CallState::Complete(_)));
        assert_eq!(store.call(call).unwrap().title, "The next meeting");
    }
}

#[test]
fn a_call_from_yesterday_is_over() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.talk("we meet on friday ...", "", "");
    room.calls = None;
    room.now += seconds(3_600);
    room.start();
    room.wait(seconds(10));
    assert!(!room.fake().is_recording);
    assert_eq!(words(&room.said(call)), ["we", "meet", "on", "friday"]);
    let CallState::Complete(at) = room.last().state else { panic!("it isn't complete") };
    assert!(at.duration_since(room.last().started_at).unwrap() < seconds(10), "it ended with its last sound");
    assert_eq!(room.page(call).gaps, [] as [Gap; 0]);
}

/// Words that come late give the Notes another title. What the owner wrote stays.
#[test]
fn the_title_follows_the_notes_until_the_owner_writes_one() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("we meet on friday ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(room.page(call).title, "The next meeting");
    let note = |room: &mut Room, title: &str| {
        let desk = &mut room.calls.as_mut().unwrap().desk;
        let mut notes = desk.pages[&call].notes.clone();
        notes.title = title.into();
        desk.save_notes(call, notes);
    };
    note(&mut room, "Lunch on friday");
    assert_eq!(room.page(call).title, "Lunch on friday");
    room.wish(Wish::Title(call, "Plans".into()));
    note(&mut room, "The team");
    assert_eq!(room.page(call).title, "Plans");
}

/// The age of a Call is that of its last sound, also when all of its sound is text already.
#[test]
fn a_long_call_goes_on_after_a_crash() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.talk("we meet ... ... ... ...", "", "");
    room.wait(seconds(20 * 60));
    room.talk("on friday ... ... ... ...", "", "");
    // The speech model starts afresh after a mute.
    room.wish(Wish::Mute(true));
    room.talk("... ... ...", "", "");
    room.wish(Wish::Mute(false));
    room.talk("... ... ... ...", "", "");
    let store = Store::open(&room.store, &*room.keys).unwrap();
    let left = store.recorded(call).unwrap().0.into_iter().find(|source| source.is_owner).unwrap().sound;
    assert!(left.iter().map(|sound| sound.end - sound.start).sum::<u64>() < 4 * 16_000, "the rest is text: {left:?}");
    room.calls = None;
    room.now += seconds(5);
    room.start();
    assert!(room.fake().is_recording);
}

#[test]
fn quitting_ends_the_call_and_the_next_start_does_the_rest() {
    let mut room = Room::new();
    room.fake().thinks = false;
    room.wish(teams());
    let call = room.last().id;
    room.talk("we meet on friday", "", "");
    room.send(Input::Quit { loses: false });
    assert!(room.has_left && room.asks.is_none());
    let calls = room.calls.take().unwrap();
    calls.quit();
    assert!(matches!(room.last().state, CallState::Stopped(_)));
    room.start();
    room.wait(seconds(10));
    assert!(!room.fake().is_recording);
    assert_eq!(words(&room.said(call)), ["we", "meet", "on", "friday"]);
    assert!(matches!(room.last().state, CallState::Complete(_)));
}

/// Whatever happens after that question, the owner knows.
#[test]
fn quitting_waits_for_the_last_sound_or_asks_whether_it_may_go() {
    for (ends_first, gives_up) in [(true, false), (false, false), (true, true)] {
        let (disk, mut room, call) = on_a_small_disk();
        room.talk("we meet ...", "", "");
        disk.fill();
        room.talk("on friday at ten", "", "");
        if ends_first {
            room.wish(Wish::Stop);
            room.wait(seconds(1));
        }
        room.send(Input::Quit { loses: false });
        assert!(!room.has_left, "the last sound is only in memory");
        room.wait(seconds(30));
        assert_eq!((room.has_left, room.asks), (false, Some(call)));
        // Not another one meanwhile.
        room.wish(teams());
        assert!(!room.fake().is_recording);
        if gives_up {
            room.send(Input::Quit { loses: true });
            assert!(room.has_left);
            continue;
        }
        disk.make_room();
        room.wait(seconds(2));
        assert!(room.has_left);
        room.calls.take().unwrap().quit();
        let words: Vec<_> = room.kept(call, 0).into_iter().map(|(word, _)| word).collect();
        assert_eq!(words, ["we", "meet", "on", "friday", "at", "ten"]);
    }
}

/// The text of every file in this folder.
fn files(folder: &std::path::Path) -> Vec<String> {
    let files = fs::read_dir(folder).unwrap().map(|file| file.unwrap().path());
    files
        .filter(|path| path.extension().is_some_and(|kind| kind == "md"))
        .map(|path| fs::read_to_string(path).unwrap())
        .collect()
}

/// Files are written beside the Calls, so this can take a moment.
fn soon(is_so: impl Fn() -> bool) -> bool {
    (0..200).any(|_| {
        is_so() || {
            std::thread::sleep(Duration::from_millis(10));
            false
        }
    })
}

/// A Call that has ended, with its file on a disk of its own.
fn with_a_file() -> (Disk, Room, CallId) {
    let (disk, mut room) = (Disk::new(), Room::new());
    room.settings.folder = Some(disk.path());
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.talk("we meet on friday ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    room.wish(Wish::Open(call));
    assert!(soon(|| files(&disk.path()).len() == 1));
    (disk, room, call)
}

#[test]
fn a_copy_that_waits_goes_away_with_its_folder() {
    let elsewhere = tempfile::tempdir().unwrap();
    for folder in [None, Some(elsewhere.path().to_owned())] {
        let (disk, mut room, call) = with_a_file();
        let before = files(&disk.path());
        disk.fill();
        room.wish(Wish::AddNote(call, steno_notes::Kind::ToDo, "Call Sam".into()));
        room.wait(seconds(1));
        let log = room.folder.path().join("steno.log");
        assert!(soon(|| fs::read_to_string(&log).is_ok_and(|log| log.contains("the file of a Call isn't written"))));
        room.settings.folder = folder;
        let settings = room.settings.clone();
        room.send(Input::Settings(Box::new(settings)));
        // One that was being written just then has failed by now.
        std::thread::sleep(Duration::from_millis(100));
        disk.make_room();
        room.wait(seconds(5));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(files(&disk.path()), before, "it is written after the owner turned it off");
        assert!(files(elsewhere.path()).is_empty());
        // What changes from now on goes to the new folder.
        room.wish(Wish::Title(call, "Plans".into()));
        room.wait(seconds(5));
        let is_there = || files(elsewhere.path()).iter().any(|text| text.contains("# Plans"));
        assert_eq!(soon(is_there), room.settings.folder.is_some());
    }
}

/// A folder on a server that doesn't answer. Here, the file is a pipe that nobody writes to.
#[test]
fn a_folder_that_hangs_holds_up_nothing() {
    let (tell, told) = std::sync::mpsc::channel();
    let (tell_path, path) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (disk, mut room, call) = with_a_file();
        let file = fs::read_dir(disk.path()).unwrap().map(|file| file.unwrap().path());
        let file = file.into_iter().find(|path| path.extension().is_some_and(|kind| kind == "md")).unwrap();
        fs::remove_file(&file).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(&file).status().unwrap().success());
        tell_path.send(file).unwrap();
        room.wish(Wish::Title(call, "Plans".into()));
        room.wait(seconds(2));
        assert_eq!(room.page(call).title, "Plans");
        room.send(Input::Quit { loses: false });
        assert!(room.has_left);
        room.calls.take().unwrap().quit();
        tell.send(()).unwrap();
    });
    let has_quit = told.recv_timeout(seconds(30)).is_ok();
    // Lets go of whoever waits for it.
    let pipe = path.recv().unwrap();
    std::thread::spawn(move || fs::write(pipe, "nothing of Steno's"));
    assert!(has_quit, "it waits for the folder");
}

/// The Markdown files can be on another disk. A Call is whole without them.
#[test]
fn a_full_disk_with_the_files_holds_up_neither_quitting_nor_a_change() {
    let mut room = Room::new();
    let disk = Disk::new();
    room.settings.folder = Some(disk.path());
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.talk("we meet on friday ... ...", "", "");
    disk.fill();
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert!(matches!(room.last().state, CallState::Complete(_)));
    room.wish(Wish::Open(call));
    room.wish(Wish::Title(call, "Plans".into()));
    room.wait(seconds(2));
    assert_eq!(room.page(call).title, "Plans", "it waits behind the file");
    room.send(Input::Quit { loses: false });
    assert!(room.has_left && room.asks.is_none());
}

#[test]
fn a_recording_that_never_ends_doesnt_hold_steno_up() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.fake().is_late = true;
    room.talk("we meet on friday", "", "");
    room.send(Input::Quit { loses: false });
    assert!(!room.has_left, "its last sound can still come");
    room.wait(seconds(3));
    assert!(room.has_left && room.asks.is_none());
    room.calls.take().unwrap().quit();
    assert_eq!(room.kept(call, 0).len(), 4);
}

#[test]
fn a_deleted_call_is_let_go() {
    let mut room = Room::new();
    room.fake().thinks = false;
    room.wish(teams());
    let call = room.last().id;
    room.talk("we meet on friday ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(3));
    Store::open(&room.store, &*room.keys).unwrap().delete_call(call).unwrap();
    room.send(Input::Deleted(vec![call]));
    room.wait(seconds(10));
    assert!(room.calls.as_ref().unwrap().live.is_none());
}

#[test]
fn notes_that_cant_be_made_are_said_and_the_call_is_done() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("we meet on friday ... ... ...", "", "");
    room.fake().fails = Some(Failure::Other);
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let status = room.seen.as_ref().unwrap().status.clone().expect("something to say");
    assert_eq!((status.phase, status.trouble), (Phase::Complete, vec![Trouble::NotesUnfinished]));
    assert!(matches!(room.last().state, CallState::Complete(_)));
    assert_eq!(words(&room.said(call)), ["we", "meet", "on", "friday"]);
}

#[test]
fn a_call_that_cant_be_kept_doesnt_start_and_the_next_one_can() {
    let disk = Disk::new();
    let mut room = Room::new();
    room.store = disk.path().join("store");
    room.restart();
    disk.fill();
    room.wish(teams());
    assert!(!room.fake().is_recording && room.has_failed && room.fake().now.is_none());
    disk.make_room();
    room.wish(teams());
    assert!(room.fake().is_recording);
}

#[test]
fn a_draft_that_ends_after_its_window_closed_leaves_the_call_alone() {
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::Codex);
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.talk("", "we meet on friday ... ... ...", "");
    room.fake().thinks = false;
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    room.wish(Wish::Close(call));
    room.think();
    room.talk("at ten ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(words(&room.said(call)), ["we", "meet", "on", "friday", "at", "ten"]);
    assert!(room.page(call).papers[0].sheet.text().contains("friday"));
}

/// "Will" is a name here, and nothing else in the text says so.
#[test]
fn a_later_version_of_a_document_shows_no_more_than_the_first() {
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.settings.hides = vec![steno_redact::Kind::Name];
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Name(call, SpeakerId { source: SourceId(1), number: 0 }, "Will".into()));
    room.fake().asked.clear();
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    room.talk("", "and then lunch on friday with the team ... ... ...", "");
    room.wait(seconds(60));
    room.talk("at ten on friday ... ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let asked: Vec<_> = room.fake().asked.iter().filter(|text| text.contains("a mail to")).cloned().collect();
    assert!(asked.len() > 1, "it was read again");
    assert!(asked.iter().all(|text| !text.contains("Will")), "{asked:#?}");
    assert!(room.page(call).papers[0].sheet.text().contains("Will"));
}

/// A model may write any letter of its JSON as a number. Whatever comes back into the document that way is hidden again in
/// the next question, also when it is an ordinary word or no word at all, and nothing else says any more what it is.
#[test]
fn a_detail_behind_escaped_letters_is_hidden_from_the_next_question() {
    for (secret, stand_in) in [("Will", "person 1"), ("welkom", "password 1"), ("@#$%@#", "password 1")] {
        let mut room = Room::new();
        room.settings.drafts = Some(TextModel::ClaudeCode);
        room.settings.hides = vec![steno_redact::Kind::Name, steno_redact::Kind::Password];
        room.restart();
        room.wish(teams());
        let call = room.last().id;
        room.wish(Wish::Open(call));
        room.fake().says = Some(|question| {
            let is_first = question.schema.is_none();
            let stand_in = if question.text.contains("[person 1]") { "person 1" } else { "password 1" };
            let change = format!(
                r#"{{"changes": [{{"how": "add", "line": 3, "text": "\u005b{stand_in}\u005d is for lunch on friday"}}]}}"#
            );
            // The first question is about the whole document.
            let answer = if is_first { "# Mail\n\nAbout friday".into() } else { change };
            question.text.contains("a mail to").then_some(answer)
        });
        room.talk("", "we meet on friday ... ... ...", "");
        let speaker = SpeakerId { source: SourceId(1), number: 0 };
        let note = room.seen.as_ref().unwrap().notes.lines().len();
        if stand_in == "person 1" {
            room.wish(Wish::Name(call, speaker, secret.into()));
        } else {
            room.wish(Wish::AddNote(call, steno_notes::Kind::ToDo, format!("wachtwoord: {secret}")));
        }
        room.wish(Wish::Draft(call, "a mail to the team".into()));
        let questions = |room: &mut Room| -> Vec<String> {
            room.fake().asked.iter().filter(|text| text.contains("a mail to")).cloned().collect()
        };
        assert!(questions(&mut room).iter().all(|text| !text.contains(secret)));
        room.talk("", "and then lunch on friday with the team ... ... ...", "");
        room.wait(seconds(60));
        room.talk("at ten on friday ... ... ...", "", "");
        let document = room.page(call).papers[0].sheet.text();
        assert!(document.contains(&format!("{secret} is for lunch")), "{document}");

        // Nothing but the document says it now, and a new start only knows what was stored.
        room.wish(Wish::Name(call, speaker, "Noor".into()));
        let line = room.seen.as_ref().unwrap().notes.lines().get(note).map(|line| line.id);
        line.into_iter().for_each(|line| room.wish(Wish::RemoveNote(call, line)));
        room.restart();
        room.talk("", "we have lunch at ten with the team ... ... ...", "");
        room.wish(Wish::Stop);
        room.wait(seconds(20));
        let asked = questions(&mut room);
        assert!(asked.iter().any(|text| text.contains(&format!("[{stand_in}] is for lunch"))), "{asked:#?}");
        assert!(asked.iter().all(|text| !text.contains(secret)), "{asked:#?}");
    }
}

/// The owner sees every private detail in the document, whatever they set while a model wrote it.
#[test]
fn a_setting_that_changes_during_an_answer_loses_no_detail() {
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.settings.hides = vec![steno_redact::Kind::Name];
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Name(call, SpeakerId { source: SourceId(1), number: 0 }, "Pieter Jansen".into()));
    for change in [|settings: &mut Settings| settings.reminds = false, |settings: &mut Settings| settings.drafts = None]
    {
        room.fake().thinks = false;
        room.wish(Wish::Draft(call, "a mail to Sam".into()));
        change(&mut room.settings);
        let settings = room.settings.clone();
        room.send(Input::Settings(Box::new(settings)));
        room.think();
    }
    for paper in room.page(call).papers {
        assert!(paper.sheet.text().contains("Pieter Jansen"), "{}", paper.sheet.text());
    }
}

#[test]
fn another_server_counts_at_once() {
    let mut room = Room::new();
    let settings = Settings { servers: vec!["http://127.0.0.1:7000".into()], ..room.settings.clone() };
    room.send(Input::Settings(Box::new(settings)));
    assert_eq!(room.fake().servers, ["http://127.0.0.1:7000"]);
}

#[test]
fn a_call_that_had_to_wait_in_the_middle_of_a_word_still_ends() {
    let mut room = Room::new();
    room.wish(teams());
    let first = room.last().id;
    room.talk("", "we meet on friday", "");
    room.fake().is_stuck = true;
    room.wish(Wish::Stop);
    room.wait(seconds(1));
    room.now += seconds(60);
    room.wish(Wish::Start(None));
    room.fake().is_stuck = false;
    room.talk("at ten ... ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(30));
    let calls = Store::open(&room.store, &*room.keys).unwrap().calls().unwrap();
    assert!(calls.iter().all(|call| matches!(call.state, CallState::Complete(_))), "{calls:?}");
    let said = room.said(first);
    assert_eq!(words(&said), ["we", "meet", "on", "friday"]);
}

#[test]
fn people_keep_their_number_whatever_the_owner_says_about_the_others() {
    let mut room = Room::new();
    let folder = tempfile::tempdir().unwrap();
    room.settings.folder = Some(folder.path().into());
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    let who = |number| SpeakerId { source: SourceId(1), number };
    room.talk("at ten ... ...", "we meet ... ...", "on friday ... ...");
    room.wish(Wish::Join(call, who(0), who(1)));
    let names = |page: &Page| [0, 1].map(|number| page.name(who(number)));
    assert_eq!(names(&room.page(call)), ["Speaker 2", "Speaker 2"]);
    assert!(room.fake().asked.last().is_none_or(|asked| !asked.contains("Speaker 1")));
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    room.write_files();
    let file = fs::read_dir(folder.path()).unwrap().next().expect("a file").unwrap();
    let text = fs::read_to_string(file.path()).unwrap();
    assert!(text.contains("**Speaker 2**") && text.contains("**You**") && !text.contains("Speaker 1"), "{text}");
    room.wish(Wish::Split(call, who(0)));
    assert_eq!(names(&room.page(call)), ["Speaker 1", "Speaker 2"]);
}

#[test]
fn what_the_owner_writes_on_a_full_disk_is_kept_later() {
    let disk = Disk::new();
    let mut room = Room::new();
    room.store = disk.path().join("store");
    let folder = tempfile::tempdir().unwrap();
    let files = |folder: &tempfile::TempDir| files(folder.path()).concat();
    room.settings.folder = Some(folder.path().into());
    room.settings.drafts = Some(TextModel::Codex);
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    room.wish(Wish::Open(call));
    room.write_files();
    let before = files(&folder);
    disk.fill();
    room.wish(Wish::AddNote(call, steno_notes::Kind::ToDo, "Call Sam".into()));
    edit(&mut room, call, "a mail to Sam.md", "Hello Sam");
    room.wish(Wish::Title(call, "Plans".into()));
    room.wish(Wish::Name(call, SpeakerId { source: SourceId(1), number: 0 }, "Noor".into()));
    room.wish(Wish::Close(call));
    room.wait(seconds(5));
    assert_eq!(files(&folder), before);
    disk.make_room();
    room.wait(seconds(5));
    let page = room.page(call);
    assert_eq!((page.title.as_str(), page.papers[0].sheet.text().as_str()), ("Plans", "Hello Sam\n"));
    assert!(page.notes.lines().iter().any(|line| line.text == "Call Sam"));
    assert_eq!(said(&page)[0].0, "Noor");
    // The file has the last of it too.
    room.write_files();
    let file = files(&folder);
    let log = fs::read_to_string(room.folder.path().join("steno.log")).unwrap_or_default();
    assert!(["# Plans", "Call Sam", "**Noor**"].iter().all(|part| file.contains(part)), "{file}\n{log}");
}

/// A disk of its own, and a Call that is kept there.
fn on_a_small_disk() -> (Disk, Room, CallId) {
    let disk = Disk::new();
    let mut room = Room::new();
    room.store = disk.path().join("store");
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    (disk, room, call)
}

#[test]
fn a_full_disk_moves_no_sound_and_what_doesnt_fit_in_memory_is_a_gap() {
    let (disk, mut room, call) = on_a_small_disk();
    room.talk("we meet", "", "");
    disk.fill();
    // The microphone gives nothing for a while in the middle.
    room.talk("on friday ...", "", "");
    room.wait(seconds(3));
    room.talk("at ten ...", "", "");
    disk.make_room();
    room.wait(seconds(1));
    room.talk("with the ...", "", "");
    // Now for longer than it can remember.
    disk.fill();
    room.talk("my address ... ... ... ... ... ... ... ... ... ... ... ...", "", "");
    room.talk("and then ...", "", "");
    disk.make_room();
    room.wait(seconds(1));
    room.talk("lunch ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let kept = room.kept(call, 0);
    let expected = [
        ("we", 0),
        ("meet", 4),
        ("on", 8),
        ("friday", 12),
        ("at", 56),
        ("ten", 60),
        ("with", 84),
        ("the", 88),
        // The part of a second that was on its way when the disk was full.
        ("my", 102),
        ("and", 230),
        ("then", 234),
        ("lunch", 258),
    ];
    assert_eq!(kept, expected);
    let gaps: Vec<_> = room.page(call).gaps.into_iter().filter(|gap| gap.source == Some(SourceId(0))).collect();
    let tenths = |moment: u64| moment / 1_600;
    assert!(gaps.iter().any(|gap| tenths(gap.gap.start) <= 120 && tenths(gap.gap.end) >= 135), "{gaps:?}");
    assert!(matches!(room.last().state, CallState::Complete(_)));
}

#[test]
fn the_end_waits_until_the_last_sound_is_kept() {
    let (disk, mut room, call) = on_a_small_disk();
    room.talk("we meet ...", "", "");
    disk.fill();
    room.talk("on friday at ten", "", "");
    room.wish(Wish::Stop);
    assert!(!room.fake().is_recording, "the microphone doesn't wait for the disk");
    room.wait(seconds(20));
    assert!(!matches!(room.last().state, CallState::Complete(_)), "its last sound is only in memory");
    let status = room.seen.as_ref().unwrap().status.clone().unwrap();
    assert!(status.trouble.contains(&Trouble::DiskFull));
    // The next one would push it out of memory.
    room.wish(teams());
    assert!(!room.fake().is_recording && room.has_failed);
    disk.make_room();
    room.wait(seconds(20));
    assert!(matches!(room.last().state, CallState::Complete(_)));
    let words: Vec<_> = room.kept(call, 0).into_iter().map(|(word, _)| word).collect();
    assert_eq!(words, ["we", "meet", "on", "friday", "at", "ten"]);
}

/// The click couldn't be stored, so nobody knows after a crash. The microphone stays off then.
#[test]
fn a_click_that_the_disk_refused_still_counts_after_a_crash() {
    for click in [Wish::Mute(true), Wish::Stop] {
        let (disk, mut room, call) = on_a_small_disk();
        room.talk("we meet ... ...", "", "");
        disk.fill();
        room.wish(click);
        room.talk("my address ...", "on friday", "");
        room.calls = None;
        disk.make_room();
        room.start();
        assert!(!room.fake().is_recording);
        room.wait(seconds(10));
        assert!(matches!(room.last().state, CallState::Complete(_)));
        assert_eq!(words(&room.said(call)), ["we", "meet"]);
    }
}

/// Twenty minutes later, nobody expects that it still listens.
#[test]
fn a_call_that_is_over_stays_off_even_when_the_disk_cant_say_so() {
    let (disk, mut room, call) = on_a_small_disk();
    room.talk("we meet ... ...", "", "");
    room.calls = None;
    room.now += seconds(20 * 60);
    let disk = std::rc::Rc::new(disk);
    let full = disk.clone();
    room.before_start = Some(Box::new(move |_| full.fill()));
    room.start();
    assert!(!room.fake().is_recording);
    room.wait(seconds(5));
    disk.make_room();
    for _ in 0..4 {
        room.wait(seconds(30));
        assert!(!room.fake().is_recording, "it listens again");
    }
    assert!(matches!(room.last().state, CallState::Complete(_)));
    assert_eq!(words(&room.said(call)), ["we", "meet"]);
}

/// The owner quits or mutes just when Steno wants to go on with a Call that a crash cut off.
#[test]
fn a_click_during_a_restart_keeps_the_microphone_off() {
    for quits in [true, false] {
        // It looks at the time three times before the microphone opens.
        for moment in 0..3 {
            let mut room = Room::new();
            room.wish(teams());
            let call = room.last().id;
            room.talk("we meet ... ...", "", "");
            room.calls = None;
            room.now += seconds(5);
            let click = move |gate: &Gate| if quits { gate.end() } else { gate.hear(&Wish::Mute(true)) };
            room.before_start = Some(Box::new(move |fake| {
                fake.happens.replace(Some((moment, Box::new(click))));
            }));
            room.start();
            let at = format!("quits: {quits}, at {moment}");
            assert!(room.fake().happens.borrow().is_none(), "nobody clicked: {at}");
            let muted_by = room.fake().now.as_ref().and_then(|now| now.muted_by);
            let is_off = !room.fake().is_recording;
            assert!(is_off || !quits && muted_by == Some(MutedBy::Steno), "it listens: {at}");
            // Only now it gets to the click.
            room.send(if quits { Input::Quit { loses: false } } else { Wish::Mute(true).into() });
            room.talk("my address ...", "", "");
            assert!(room.has_left || !quits, "{at}");
            room.restart();
            assert!(!room.fake().is_recording || !quits, "it goes on after the next start: {at}");
            room.wish(Wish::Stop);
            room.wait(seconds(10));
            let own: Vec<_> = room.kept(call, 0).into_iter().map(|(word, _)| word).collect();
            assert_eq!(own, ["we", "meet"], "{at}");
        }
    }
}

/// Changes a byte in this second of the only recording there is.
fn damage(room: &Room, second: usize) {
    let folder = room.store.join("store/recordings");
    let path = fs::read_dir(folder).unwrap().next().unwrap().unwrap().path();
    let mut content = fs::read(&path).unwrap();
    // A second of it has 16-bit samples, a nonce, a place and a proof.
    let size = 32_000 + 24 + 16 + (content.len() % 32_000 / (content.len() / 32_000)).saturating_sub(40);
    assert_eq!(content.len() % size, 0);
    content[second * size + 500] ^= 1;
    fs::write(path, content).unwrap();
}

#[test]
fn sound_that_is_damaged_is_a_gap_and_no_silence() {
    let gaps = |room: &Room, call| -> Vec<_> {
        let gaps = room.page(call).gaps.into_iter().filter(|gap| gap.source.is_some());
        gaps.map(|gap| (gap.gap.start, gap.gap.end)).collect()
    };
    // Once after a crash, and once while the speech helper was away for longer than the sound stays in memory.
    for crashes in [true, false] {
        let mut room = Room::new();
        room.wish(Wish::Start(None));
        let call = room.last().id;
        room.fake().is_slow = crashes;
        room.fake().is_broken = !crashes;
        room.talk("we meet on friday at ten with the team ...", "", "");
        if crashes {
            room.calls = None;
            damage(&room, 1);
            room.now += seconds(2);
            room.start();
        } else {
            for _ in 0..8 {
                room.talk(&"... ".repeat(25), "", "");
            }
            damage(&room, 1);
            room.fake().is_broken = false;
        }
        room.wait(seconds(60));
        room.wish(Wish::Stop);
        room.wait(seconds(10));
        assert_eq!(gaps(&room, call), [(16_000, 32_000)], "after a crash: {crashes}");
        let said = room.said(call);
        let heard = words(&said);
        assert!(heard.starts_with(&["we", "meet"]) && heard.ends_with(&["the", "team"]), "{heard:?}");
        // The speech client reads sound by itself, and says the same.
        let store = Store::open(&room.store, &*room.keys).unwrap();
        let older: mac::Older = Arc::new(std::sync::Mutex::new(Some((store, call, None))));
        let (tell, told) = std::sync::mpsc::channel();
        assert_eq!(mac::read_older(&older, SourceId(0), &(24_000..40_000), &tell).unwrap().len(), 16_000);
        let Ok(damage @ Input::Damaged(..)) = told.try_recv() else { panic!("nobody hears of it") };
        room.send(damage);
        assert_eq!(gaps(&room, call).len(), 1, "it is known already");
    }
}

/// The helper dies in the middle of a word. What was only guessed may not stay.
#[test]
fn half_a_word_doesnt_stay_when_the_speech_helper_dies() {
    let mut room = Room::new();
    room.wish(Wish::Start(None));
    let call = room.last().id;
    room.talk("we meet on", "", "");
    (room.fake().is_broken, room.fake().half) = (true, Some("fri"));
    room.talk("friday ... ... ...", "", "");
    room.fake().is_broken = false;
    room.wait(seconds(10));
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let said = room.said(call);
    let all: Vec<_> = said.iter().flat_map(|(_, text)| text.split(' ')).collect();
    assert_eq!(all, ["we", "meet", "on", "friday"], "{said:?}");
    assert_eq!(room.page(call).people.len(), 1);
}

#[test]
fn whoever_speaks_first_after_a_short_mute_is_who_it_says() {
    let mut room = Room::new();
    room.wish(Wish::Start(None));
    let call = room.last().id;
    room.talk("we meet on friday ... ...", "", "");
    room.wish(Wish::Mute(true));
    room.talk("... ... ...", "", "");
    room.wish(Wish::Mute(false));
    room.is_other = true;
    room.talk("with lunch at ten ... ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(room.said(call), [who("Speaker 1", "we meet on friday"), who("Speaker 2", "with lunch at ten")]);
}

#[test]
fn what_a_broken_helper_missed_is_heard_later_and_shows_until_then() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("we meet ... ...", "", "");
    room.fake().is_broken = true;
    room.talk("on friday ... ...", "", "");
    let missing = |page: &Page| page.status.as_ref().is_some_and(|now| now.trouble.contains(&Trouble::WordsMissing));
    assert!(missing(room.seen.as_ref().unwrap()));
    room.fake().is_broken = false;
    room.wait(seconds(5));
    room.talk("at ten ... ...", "", "");
    assert!(!missing(room.seen.as_ref().unwrap()));
    assert_eq!(words(&room.said(call)), ["we", "meet", "on", "friday", "at", "ten"]);
    // Until the end this time, and it stays in sight also when the Call is opened again.
    room.fake().is_broken = true;
    room.talk("with the team ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(60));
    assert!(room.calls.as_ref().unwrap().live.is_none(), "the Call ends all the same");
    assert!(missing(room.seen.as_ref().unwrap()) && missing(&room.page(call)));
    room.restart();
    room.wait(seconds(10));
    assert!(!missing(&room.page(call)));
    assert_eq!(words(&room.said(call)), ["we", "meet", "on", "friday", "at", "ten", "with", "the", "team"]);
}

#[test]
fn without_the_speakers_model_nobody_gets_the_name_of_somebody_else() {
    let mut room = Room::new();
    room.fake().knows_people = false;
    room.wish(teams());
    let call = room.last().id;
    room.talk("", "we meet ... ...", "on friday ... ...");
    room.wait(seconds(6));
    room.fake().knows_people = true;
    room.talk("", "at ten ... ...", "with lunch ... ...");
    let expected = [
        who("Someone", "we meet"),
        who("Someone", "on friday"),
        who("Speaker 1", "at ten"),
        who("Speaker 2", "with lunch"),
    ];
    assert_eq!(room.said(call), expected);
    assert_eq!(room.page(call).people.len(), 2);
}

#[test]
fn a_dictation_during_a_call_stays_out_of_it() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("we meet ...", "", "");
    room.gate().key_down();
    // Talk is busy for a moment, and nobody knows yet what the key was for.
    room.talk("my", "on friday", "");
    room.gate().dictates(true);
    room.gate().key_is_known();
    room.talk("address ...", "", "");
    let muted_by = |room: &Room| room.seen.as_ref().unwrap().status.as_ref().unwrap().muted_by;
    assert_eq!(muted_by(&room), Some(MutedBy::Dictation));
    room.gate().key_up();
    room.gate().dictates(false);
    room.talk("at ten ...", "", "");
    assert_eq!(muted_by(&room), None);
    // This key ended up as nothing.
    room.gate().key_down();
    room.talk("with the", "", "");
    room.gate().key_up();
    room.gate().key_is_known();
    room.talk("team ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let kept: Vec<_> = room.kept(call, 0).into_iter().map(|(word, _)| word).collect();
    assert_eq!(kept, ["we", "meet", "at", "ten", "with", "the", "team"]);
    assert!(words(&room.said(call)).contains(&"friday") && !words(&room.said(call)).contains(&"address"));
    assert_eq!(room.page(call).gaps, []);
}

#[test]
fn a_press_for_another_key_leaves_the_owner_in_the_call() {
    // As if nobody pressed anything.
    let kept = |presses: bool| {
        let mut room = Room::new();
        room.wish(teams());
        let call = room.last().id;
        room.talk("we meet", "", "");
        for words in ["on friday", "at ten", "with the"] {
            if presses {
                // Talk records at once, and then the arrow comes.
                room.gate().key_down();
                room.gate().dictates(true);
                room.gate().key_is_known();
            }
            room.talk(words, "", "");
            if presses {
                room.gate().key_combined();
                room.gate().dictates(false);
            }
        }
        room.talk("team ...", "", "");
        room.wish(Wish::Stop);
        room.wait(seconds(10));
        assert_eq!(room.page(call).gaps, []);
        let (sound, count) = room.sound(call, 0);
        (count, sound, words(&room.said(call)).join(" "))
    };
    let (quiet, pressed) = (kept(false), kept(true));
    assert!(quiet.0 > 0 && pressed.0 == quiet.0, "{} of {} samples", pressed.0, quiet.0);
    assert!(pressed.1 == quiet.1, "the same samples in the same places");
    assert_eq!(pressed.2, "we meet on friday at ten with the team");
}

#[test]
fn the_next_call_begins_once_the_last_sound_of_this_one_is_there() {
    let mut room = Room::new();
    room.wish(teams());
    let first = room.last().id;
    room.talk("we meet", "", "");
    room.fake().is_late = true;
    room.wish(Wish::Stop);
    let old = room.fake().recording.0;
    room.wish(Wish::Start(None));
    assert_eq!(room.last().id, first);
    room.fake().is_late = false;
    room.send(Input::Stopped(old));
    assert!(room.fake().is_recording && room.last().id != first);
    // Whatever still says something about the old one changes nothing.
    room.send(Input::Stopped(old));
    room.talk("on friday ... ...", "", "");
    room.wish(Wish::Stop);
    room.wait(seconds(30));
    assert_eq!(
        (words(&room.said(first)), words(&room.said(room.last().id))),
        (vec!["we", "meet"], vec!["on", "friday"])
    );
}

#[test]
fn notes_come_later_once_their_model_is_there() {
    let mut room = Room::new();
    let model = room.settings.notes.take();
    room.restart();
    // Two Calls without a model, and one in which nobody said anything.
    for text in ["we meet on friday ... ...", "lunch on friday ... ...", "... ..."] {
        room.wish(teams());
        room.talk("", text, "");
        room.wish(Wish::Stop);
        room.wait(seconds(10));
        room.now += seconds(60);
    }
    let calls = |room: &Room| Store::open(&room.store, &*room.keys).unwrap().calls().unwrap();
    assert!(calls(&room).iter().all(|call| matches!(call.state, CallState::Complete(_))));
    assert_eq!(calls(&room).iter().map(|call| call.wants_notes).collect::<Vec<_>>(), [false, true, true]);
    let [_, second, first] = calls(&room).iter().map(|call| call.id).collect::<Vec<_>>()[..] else { panic!("three") };
    room.wish(Wish::Open(first));
    assert!(room.seen.as_ref().unwrap().wants_notes);

    // The model comes during a Call, so they wait for the end of that one.
    room.wish(teams());
    room.fake().thinks = false;
    room.settings.notes = model;
    let settings = room.settings.clone();
    room.send(Input::Settings(Box::new(settings)));
    room.wait(seconds(5));
    assert!(room.page(first).notes.lines().is_empty() && room.page(second).notes.lines().is_empty());
    room.wish(Wish::Stop);
    room.wait(seconds(5));
    // One is on its way when the next Call begins, and it goes on afterwards.
    room.wish(teams());
    assert!(room.fake().is_recording);
    room.wish(Wish::Stop);
    room.wait(seconds(5));
    room.think();
    room.wait(seconds(10));
    for call in [first, second] {
        let page = room.page(call);
        assert!(!page.wants_notes && page.title == "The next meeting" && !page.notes.lines().is_empty());
    }
    assert!(calls(&room).iter().all(|call| !call.wants_notes));
}

/// An image that arrives, an agent and an undo are all somewhere else on the board.
#[test]
fn nothing_but_the_owner_ends_what_the_owner_writes() {
    let mut room = Room::new();
    let call = with_plan(&mut room);
    let agent = AsAgent::new(&room, &[steno_redact::Kind::Card]);
    draw(&mut room, call, |board| draw_box(board, "d", "Shed", 0.));
    // It begins with the keyboard in the text and not with the first letter.
    room.wish(Wish::Begin(call, PLAN.into(), "b".into()));
    let changes_b = || json!({ "boxes": [{ "id": "b", "text": "Pond" }] });
    assert!(agent.change(&mut room, call, changes_b()).unwrap().contains("the owner is busy"));
    let mut typing = Typing::new("b");
    let mut types = |room: &mut Room, text: &str| {
        let step = typing.types(&drawing(room), text);
        room.wish(Wish::EditBoard(call, PLAN.into(), step.into()));
    };
    types(&mut room, "Pay with 4111 1111 1");
    draw(&mut room, call, |board| board.draw_image("photo", "a photo", &photo(1, 9), [40., 30.], [0., 900.]).unwrap());
    draw(&mut room, call, |board| board.shift(&["d".into()], [0., 50.]));
    draw(&mut room, call, |board| board.shift(&["d".into()], [0., -50.]));
    let said = agent.change(&mut room, call, json!({ "boxes": [{ "id": "x", "text": "Tap" }] })).unwrap();
    assert!(said.contains("x is b1 now."), "{said}");
    types(&mut room, "Pay with 4111 1111 1111 111");
    assert_eq!(drawing(&room).words("b"), "Pay with 4111 1111 1111 111", "the owner sees it");
    assert!(agent.change(&mut room, call, changes_b()).unwrap().contains("the owner is busy"));
    let read = agent.read(&mut room, call, PLAN);
    assert!(read.contains("b| Beds") && !read.contains("Pay"), "{read}");
    types(&mut room, "Pay with 4111 1111 1111 1111");
    room.wish(Wish::End(call, PLAN.into()));
    let read = agent.read(&mut room, call, PLAN);
    assert!(read.contains("b| Pay with [payment card 1]") && !read.contains("41"), "{read}");
    assert!(!agent.change(&mut room, call, changes_b()).unwrap().contains("busy"));
}

/// The three ways in which it can stop while the owner writes in a document and on a board.
#[test]
fn what_the_owner_was_writing_is_done_before_anybody_reads_it() {
    type End = fn(&mut Room, CallId);
    let ends: [(&str, End); 3] = [
        ("the window closes", |room, call| room.wish(Wish::Close(call))),
        ("Steno quits", |room, _| {
            room.wish(Wish::Stop);
            room.wait(seconds(60));
            room.calls.take().unwrap().quit();
            room.start();
        }),
        ("Steno crashes", |room, _| room.restart()),
    ];
    for (how, end) in ends {
        let mut room = Room::new();
        let folder = tempfile::tempdir().unwrap();
        room.settings.folder = Some(folder.path().into());
        let call = with_plan(&mut room);
        room.wish(Wish::Stop);
        room.wait(seconds(10));
        room.wish(Wish::Draft(call, "a mail".into()));
        room.wish(Wish::Begin(call, "a mail.md".into(), String::new()));
        room.wish(Wish::EditDraft(call, "a mail.md".into(), "See you at ei".into()));
        room.wish(Wish::Begin(call, PLAN.into(), "b".into()));
        let step = Typing::new("b").types(&drawing(&room), "Beds and po");
        room.wish(Wish::EditBoard(call, PLAN.into(), step.into()));
        room.wish(Wish::HoldBoard(call, PLAN.into(), vec!["a".into()]));
        let copy = |room: &Room| {
            room.write_files();
            let paths = fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().path());
            let path = paths.into_iter().find(|path| path.extension().is_some_and(|end| end == "excalidraw"));
            fs::read_to_string(path.expect("a copy")).unwrap()
        };
        assert!(copy(&room).contains("Beds") && !copy(&room).contains("Beds and po"), "the folder has what is done");

        end(&mut room, call);
        let store = &room.calls.as_ref().unwrap().desk.store;
        assert_eq!(store.written_in().unwrap(), [], "{how}");
        let kept = store.artifacts(call).unwrap();
        let text = |name: &str| {
            let there = kept.iter().find(|there| there.name == name).unwrap();
            String::from_utf8(there.content.clone()).unwrap()
        };
        assert!(text("a mail.md").contains("See you at ei") && text(PLAN).contains("Beds and po"), "{how}");
        assert!(copy(&room).contains("Beds and po"), "{how}");
        // An agent gets the same as the owner, and can go on with it.
        let agent = AsAgent::new(&room, &[]);
        assert!(agent.read(&mut room, call, "a mail.md").contains("See you at ei"), "{how}");
        assert!(agent.read(&mut room, call, PLAN).contains("b| Beds and po"), "{how}");
        let change = json!({ "boxes": [{ "id": "a", "color": "red" }, { "id": "b", "text": "Pond" }] });
        assert!(!agent.change(&mut room, call, change).unwrap().contains("busy"), "{how}");
    }
}

/// So many bytes that look like a photo, and can't be packed smaller.
fn photo(number: u32, size: usize) -> Vec<u8> {
    let mut seed = number;
    let noise = (0..size).map(|_| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    });
    b"\xff\xd8\xff".iter().copied().chain(noise).collect()
}

#[test]
fn an_image_is_in_the_store_once_and_goes_with_the_last_board_that_has_it() {
    let mut room = Room::new();
    let folder = tempfile::tempdir().unwrap();
    room.settings.folder = Some(folder.path().into());
    let call = with_plan(&mut room);
    let bytes = photo(1, 5_000);
    let put = |board: &mut steno_board::Drawing| board.draw_image("photo", "a pond", &bytes, [40., 30.], [0., 900.]);
    draw(&mut room, call, |board| put(board).unwrap());
    let file = drawing(&room).file_ids().next().unwrap().to_owned();
    let of_image = {
        let mut board = steno_board::Drawing::default();
        put(&mut board).unwrap();
        board.take_files().remove(0).1["dataURL"].as_str().unwrap().to_owned()
    };
    let store = |room: &Room| room.calls.as_ref().unwrap().desk.store.share().unwrap();
    let on_board = |room: &Room| String::from_utf8(store(room).artifacts(call).unwrap()[0].content.clone()).unwrap();
    let is_in = |board: &steno_board::Drawing| board.file().contains(&of_image);
    // A letter, and the start after it, have nothing to do with the image.
    draw(&mut room, call, |board| board.write("b", "Beds and pond"));
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert!(on_board(&room).contains(&file) && !on_board(&room).contains(&of_image));
    assert!(store(&room).image(call, &file).unwrap().unwrap().contains(&of_image));
    room.restart();
    let opened = |room: &Room| room.page(call).papers[0].sheet.board().unwrap().board().drawing().clone();
    assert!(opened(&room).thing("photo").is_some() && !is_in(&opened(&room)));
    // Whoever needs the image gets it: the window, a picture for an export, and the folder.
    let images = Images::default();
    images.read_from(Some(store(&room)));
    assert!(is_in(&images.put_into(call, &opened(&room), None)));
    assert!(!is_in(&images.put_into(call, &opened(&room), Some("another"))));
    room.write_files();
    let copies = fs::read_dir(folder.path()).unwrap().map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap());
    assert_eq!(copies.filter(|copy| copy.contains(&of_image)).count(), 1);

    // It can come back for as long as the window is open.
    room.wish(Wish::Open(call));
    let before = drawing(&room);
    draw(&mut room, call, |board| board.delete(&["photo".into()]));
    draw(&mut room, call, |board| *board = before);
    assert!(is_in(&images.put_into(call, &drawing(&room), None)));
    draw(&mut room, call, |board| board.delete(&["photo".into()]));
    assert!(store(&room).image(call, &file).unwrap().is_some());
    room.wish(Wish::Close(call));
    assert_eq!(store(&room).image(call, &file).unwrap(), None);
}

/// The same photo comes on two boards while the disk is full.
#[test]
fn no_board_is_stored_before_its_image() {
    let (disk, mut room, call) = on_a_small_disk();
    let names = ["the plan", "the pond"].map(|asked| {
        room.wish(Wish::Board(call, asked.into()));
        format!("{asked}.excalidraw")
    });
    disk.fill();
    let mut after = steno_board::Drawing::default();
    after.draw_image("photo", "a pond", &photo(1, 3_000_000), [40., 30.], [0., 0.]).unwrap();
    let step = Step::between(&steno_board::Drawing::default(), &after);
    names.iter().for_each(|name| room.wish(Wish::EditBoard(call, name.clone(), step.clone().into())));
    let late = &room.calls.as_ref().unwrap().desk.late;
    let waits: Vec<_> = late.iter().map(|late| late.what.split(' ').next().unwrap()).collect();
    assert_eq!(waits, ["image", "document", "document", "file"]);
    disk.make_room();
    room.wait(seconds(5));
    let store = &room.calls.as_ref().unwrap().desk.store;
    assert!(store.image(call, drawing(&room).file_ids().next().unwrap()).unwrap().is_some());
}

#[test]
fn a_board_that_cant_be_read_stays_as_it_is_and_the_rest_opens() {
    let mut room = Room::new();
    let call = with_plan(&mut room);
    draw(&mut room, call, |board| board.draw_image("photo", "a pond", &photo(1, 9), [40., 30.], [0., 900.]).unwrap());
    let file = drawing(&room).file_ids().next().unwrap().to_owned();
    room.wish(Wish::Draft(call, "a mail".into()));
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    room.wish(Wish::Close(call));
    let store = room.calls.as_ref().unwrap().desk.store.share().unwrap();
    let kept = || store.draft::<serde_json::Value>(call, PLAN).unwrap().unwrap();
    let mut damaged = kept();
    damaged["sketch"]["board"] = json!("broken");
    let content = b"broken".to_vec();
    store.save_draft(call, &steno_store::Artifact { name: PLAN.into(), content }, &damaged, false).unwrap();

    room.wish(Wish::Open(call));
    let page = room.seen.clone().expect("the Call opens");
    assert_eq!(page.papers.iter().map(|paper| &*paper.name).collect::<Vec<_>>(), ["a mail.md"]);
    let listed = AsAgent::new(&room, &[]).ask(&mut room, steno_mcp::Ask::ListCalls { from: None }).unwrap();
    assert!(listed.contains("a mail.md"), "{listed}");
    // Another one with that name doesn't take its place, and its images stay.
    room.wish(Wish::Board(call, "the plan".into()));
    assert!(room.seen.as_ref().unwrap().has("the plan 2.excalidraw"));
    room.wish(Wish::Close(call));
    assert_eq!(kept(), damaged);
    assert!(store.image(call, &file).unwrap().is_some());
}

#[test]
fn a_call_whose_words_come_after_a_restart_still_gets_its_notes() {
    let mut room = Room::new();
    let model = room.settings.notes.take();
    room.restart();
    room.fake().is_broken = true;
    room.wish(teams());
    let call = room.last().id;
    room.talk("", "we meet on friday ... ...", "");
    room.wish(Wish::Stop);
    room.wait(seconds(60));
    assert!(room.last().misses_words && room.said(call).is_empty());
    room.restart();
    room.wait(seconds(10));
    assert_eq!(words(&room.said(call)), ["we", "meet", "on", "friday"]);
    room.settings.notes = model;
    let settings = room.settings.clone();
    room.send(Input::Settings(Box::new(settings)));
    room.wait(seconds(10));
    assert_eq!(room.page(call).notes.lines().len(), 1);
}

#[test]
fn a_call_opens_at_the_moment_that_a_search_found() {
    let mut room = Room::new();
    room.wish(teams());
    let call = room.last().id;
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let search = crate::search::Search::default();
    search.read_from(room.calls.as_ref().unwrap().desk.store.share().ok());
    let history = entry(&room.calls.as_ref().unwrap().desk.store, call).unwrap().into_iter().collect();
    let state = State { history: Arc::new(history), ..State::default() };
    let found = search.find(search.begin(), "friday", &state, 9).unwrap();
    let turn = found.iter().find_map(|found| match &found.what {
        crate::search::What::Said { who: Some(_), turn, .. } => *turn,
        _ => None,
    });
    room.wish(Wish::OpenAt(call, turn.expect("a turn")));
    let seen = room.seen.as_ref().unwrap();
    assert!(seen.turn(seen.opens_at.unwrap()).unwrap().text.contains("friday"));
    // Opened from the list, it begins as always.
    room.wish(Wish::Open(call));
    assert_eq!(room.seen.as_ref().unwrap().opens_at, None);
}

/// The folder with files that the owner picked for a Call.
#[test]
fn only_a_document_from_a_harness_reads_the_folder_of_its_call() {
    let folder = || Some(std::path::PathBuf::from("/Users/mara/garden-site"));
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::Codex);
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.wish(Wish::SetProject(call, folder()));
    room.talk("", "we meet on friday ... ... ...", "");
    room.wait(seconds(60));
    room.wish(Wish::Board(call, "who does what".into()));
    assert_eq!(room.fake().projects, [None], "a whiteboard doesn't");
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    assert_eq!(room.fake().projects.last().unwrap(), &folder());

    // It is still there after a new start, belongs to this Call alone, and the last pass has it too.
    room.restart();
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(room.page(call).project, folder().map(Project::at));
    let fake = room.fake();
    let asked: Vec<_> = fake.asked.iter().zip(&fake.projects).collect();
    assert!(asked.iter().any(|(_, project)| project.is_some()) && asked.iter().any(|(_, project)| project.is_none()));
    for (text, project) in asked {
        assert_eq!(project.is_some(), text.contains("a mail to Sam"), "the Notes and the whiteboard don't: {text}");
    }
    room.wish(teams());
    let next = room.last().id;
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Draft(next, "a mail to Noor".into()));
    assert_eq!((room.page(next).project, room.fake().projects.last().unwrap()), (None, &None));
    room.wish(Wish::Stop);
    room.wait(seconds(10));

    // A model that can't read files gets nothing of it.
    room.settings.drafts = Some(TextModel::Local("notes.gguf".into()));
    room.restart();
    room.wish(Wish::Draft(call, "a spec".into()));
    assert_eq!(room.fake().projects.last().unwrap(), &None);
}

#[test]
fn a_folder_that_is_gone_is_said_and_one_that_is_taken_away_is_not_read_any_more() {
    let mut room = Room::new();
    room.settings.drafts = Some(TextModel::ClaudeCode);
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::SetProject(call, Some("/Users/mara/garden-site".into())));
    let missing = |room: &Room| {
        let page = room.seen.as_ref().unwrap();
        let papers: Vec<_> = page.papers.iter().map(|paper| paper.misses_project).collect();
        (page.project.as_ref().unwrap().is_missing, papers)
    };
    // Each draft says it about itself, and the folder says how the last try went.
    room.wish(Wish::Draft(call, "a list".into()));
    assert_eq!(missing(&room), (false, vec![false]));
    room.fake().misses_project = true;
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    assert_eq!(missing(&room), (true, vec![false, true]));
    let text = room.seen.as_ref().unwrap().papers[1].sheet.text();
    assert!(text.contains("friday"), "the draft is there all the same: {text}");
    room.fake().misses_project = false;
    room.wish(Wish::Draft(call, "a spec".into()));
    assert_eq!(missing(&room), (false, vec![false, true, false]));

    // A model is still reading when the owner takes the folder away.
    room.fake().thinks = false;
    room.wish(Wish::Draft(call, "a plan".into()));
    assert!(matches!(&room.fake().waiting[..], [(_, question)] if question.project.is_some()));
    room.wish(Wish::SetProject(call, None));
    assert!(
        matches!(&room.fake().waiting[..], [(_, question)] if question.project.is_none()),
        "it begins again without"
    );
    room.think();
    assert!(room.seen.as_ref().unwrap().papers[3].sheet.text().contains("friday"));

    // The last pass has no folder any more, so no draft has anything to say about one.
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert!(room.seen.as_ref().unwrap().papers.iter().all(|paper| !paper.misses_project));
    room.restart();
    assert_eq!(room.page(call).project, None);
}

/// The owner's own model at a service.
fn cloud() -> TextModel {
    let cloud = Cloud { address: Some("https://example.com/v1".into()), model: "big".into() };
    TextModel::Cloud(cloud, Secret("sk-made-up".into()))
}

#[test]
fn a_cloud_model_gets_stand_ins_for_the_notes_a_document_and_a_whiteboard() {
    let mut room = Room::new();
    (room.settings.notes, room.settings.drafts) = (Some(cloud()), Some(cloud()));
    room.settings.hides = vec![steno_redact::Kind::Name];
    room.restart();
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Name(call, SpeakerId { source: SourceId(1), number: 0 }, "Pieter Jansen".into()));
    room.fake().asked.clear();
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    room.wish(Wish::Board(call, "who does what".into()));
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    let asked = room.fake().asked.clone();
    // Sam is somebody too.
    let [document, board] = ["a mail to [person 2]", "who does what"];
    let is_notes = |text: &&String| !text.contains(document) && !text.contains(board);
    let hides = |text: &&String| text.contains("[person 1]");
    for (what, all) in [
        (document, asked.iter().filter(|text| text.contains(document)).collect::<Vec<_>>()),
        (board, asked.iter().filter(|text| text.contains(board)).collect()),
        ("the Notes", asked.iter().filter(is_notes).collect()),
    ] {
        assert!(all.iter().any(&hides), "{what}: {asked:#?}");
    }
    assert!(asked.iter().all(|text| !text.contains("Pieter") && !text.contains("Sam")), "{asked:#?}");
    assert!(room.fake().models.iter().all(|model| *model == cloud()));
    let page = room.page(call);
    assert!(
        page.papers[0].sheet.text().contains("Pieter Jansen")
            && on_board(&Page { papers: vec![page.papers[1].clone()], ..page.clone() })
                .contains(&"Pieter Jansen".into())
    );
}

/// A thread there goes to a cloud model, whoever wrote the document.
#[test]
fn t3_code_gets_a_document_with_stand_ins_and_never_a_whiteboard() {
    for hides in [vec![steno_redact::Kind::Name], Vec::new()] {
        let mut room = Room::new();
        room.settings.drafts = Some(TextModel::ClaudeCode);
        room.settings.hides = hides.clone();
        room.restart();
        room.wish(teams());
        let call = room.last().id;
        room.wish(Wish::Open(call));
        room.talk("", "we meet on friday ... ... ...", "");
        room.wish(Wish::Name(call, SpeakerId { source: SourceId(1), number: 0 }, "Pieter Jansen".into()));
        room.wish(Wish::Draft(call, "a mail to Sam".into()));
        room.wish(Wish::Board(call, "who does what".into()));
        room.wish(Wish::Stop);
        room.wait(seconds(10));
        let [document, board] = <[_; 2]>::try_from(room.page(call).papers).unwrap();
        room.wish(Wish::Begin(call, document.name.clone(), String::new()));
        room.wish(Wish::EditDraft(call, document.name.clone(), "We ask Pieter Jansen, not Sam.".into()));
        room.wish(Wish::End(call, document.name.clone()));
        assert!(room.for_t3_code.is_empty(), "nothing goes there by itself");

        room.wish(Wish::OpenInT3Code(call, board.name));
        room.wish(Wish::OpenInT3Code(call, document.name));
        let [ForT3Code { title, text }] = &room.for_t3_code[..] else { panic!("{:?}", room.for_t3_code) };
        if hides.is_empty() {
            assert_eq!((&title[..], text.trim()), ("a mail to Sam", "We ask Pieter Jansen, not Sam."));
        } else {
            assert_eq!((&title[..], text.trim()), ("a mail to [person 2]", "We ask [person 1], not [person 2]."));
        }
    }
}

/// The owner takes the key away while a model still works on the Notes and on a document.
#[test]
fn a_cloud_model_without_its_key_is_not_used_any_more() {
    let mut room = Room::new();
    let here = room.settings.notes.clone();
    (room.settings.notes, room.settings.drafts) = (Some(cloud()), Some(cloud()));
    room.restart();
    room.fake().thinks = false;
    room.wish(teams());
    let call = room.last().id;
    room.wish(Wish::Open(call));
    room.talk("", "we meet on friday ... ... ...", "");
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!((room.fake().waiting.len(), room.fake().models.clone()), (2, vec![cloud(), cloud()]));

    (room.settings.notes, room.settings.drafts) = (here.clone(), None);
    let settings = room.settings.clone();
    room.send(Input::Settings(Box::new(settings)));
    // Both were stopped. The Notes go on with the model on this Mac, and the document waits for the owner.
    assert_eq!((room.fake().waiting.len(), room.fake().models.last()), (1, here.as_ref()));
    room.think();
    room.fake().thinks = true;
    room.wait(seconds(10));
    assert_eq!(room.fake().models.iter().filter(|model| **model == cloud()).count(), 2);
    assert_eq!(room.page(call).notes.lines().len(), 1);
}

#[test]
fn every_failure_of_a_cloud_model_is_one_sentence_and_the_call_goes_on() {
    let mut sentences = std::collections::BTreeSet::new();
    for why in [Failure::SignIn, Failure::Limit, Failure::NoConnection, Failure::NoModel] {
        let mut room = Room::new();
        (room.settings.notes, room.settings.drafts) = (Some(cloud()), Some(cloud()));
        room.restart();
        room.fake().fails = Some(why);
        room.wish(teams());
        let call = room.last().id;
        room.wish(Wish::Open(call));
        room.wish(Wish::Draft(call, "a mail to Sam".into()));
        room.talk("", "we meet on friday ... ... ...", "");
        room.wish(Wish::Draft(call, "a spec".into()));
        let page = room.seen.clone().unwrap();
        assert_eq!(page.papers[1].work, Work::Failed(why));
        assert_eq!(page.status.as_ref().unwrap().phase, Phase::Recording);
        room.talk("", "and then lunch ... ... ...", "");
        assert!(words(&room.said(call)).contains(&"lunch"));
        room.wish(Wish::Stop);
        room.wait(seconds(120));
        assert_eq!(room.seen.as_ref().unwrap().notes_failed, Some(why));
        // It works again, and nobody hears about it any more.
        room.fake().fails = None;
        room.wish(Wish::DraftAgain(call, "a spec.md".into()));
        assert_eq!(room.seen.as_ref().unwrap().papers[1].work, Work::Done);
        sentences.insert(why.why());
    }
    assert!(sentences.len() == 4 && !sentences.contains(""), "{sentences:?}");
}

/// How long the thread of the Calls is busy with one letter on a board with three photos. It also handles the sound of the Call.
/// Run it with `--ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn a_letter_beside_three_photos_takes_no_time() {
    let mut room = Room::new();
    let call = with_plan(&mut room);
    let mut after = drawing(&room);
    for at in 0..3 {
        let bytes = photo(at + 1, 3_000_000);
        let place = [600. * f64::from(at), 900.];
        after.draw_image(&format!("photo{at}"), "a photo", &bytes, [400., 300.], place).unwrap();
    }
    let name = "the plan.excalidraw";
    room.wish(Wish::EditBoard(call, name.into(), Step::between(&drawing(&room), &after).into()));
    let mut typing = Typing::new("b");
    room.wish(Wish::Begin(call, name.into(), "b".into()));
    let mut times = Vec::new();
    for count in 1..=40 {
        let step = typing.types(&drawing(&room), &"x".repeat(count));
        let began = Instant::now();
        room.wish(Wish::EditBoard(call, name.into(), step.into()));
        times.push(began.elapsed());
    }
    times.sort_unstable();
    let kept = room.calls.as_ref().unwrap().desk.store.artifacts(call).unwrap();
    println!(
        "a letter: half take less than {:.2?}, the longest {:.2?}, and the board has {} bytes in the store",
        times[20],
        times[39],
        kept[0].content.len()
    );
}
