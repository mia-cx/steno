//! Drives whole Calls with made-up people and models, and with a real store.
use super::{made_up::*, *};
use crate::made_up::Disk;
use core::prelude::v1::test;
use std::fs;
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
    room.send(Input::Sound(steno_mac::call::Event::Microphone(audio)));
    room.send(Input::Sound(steno_mac::call::Event::Voice(chunk)));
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
        Input::Sound(steno_mac::call::Event::App(device))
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
    assert!(paper(&room).draft.text().contains("Pieter Jansen"), "{}", paper(&room).draft.text());

    room.wish(Wish::EditDraft(call, "a mail to Sam.md".into(), "Hello Sam,\n\nWe meet.".into()));
    room.wish(Wish::Stop);
    room.wait(seconds(10));
    assert_eq!(room.page(call).papers[0].draft.text(), "Hello Sam,\n\nWe meet.\n");
    // The same words again give another document.
    room.wish(Wish::Draft(call, "a mail to Sam".into()));
    assert_eq!(room.page(call).papers.len(), 2);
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

#[test]
fn quitting_ends_the_call_and_the_next_start_does_the_rest() {
    let mut room = Room::new();
    room.fake().thinks = false;
    room.wish(teams());
    let call = room.last().id;
    room.talk("we meet on friday", "", "");
    room.send(Input::Quit);
    let calls = room.calls.take().unwrap();
    assert!(calls.has_left(room.now));
    calls.quit();
    assert!(matches!(room.last().state, CallState::Stopped(_)));
    room.start();
    room.wait(seconds(10));
    assert!(!room.fake().is_recording);
    assert_eq!(words(&room.said(call)), ["we", "meet", "on", "friday"]);
    assert!(matches!(room.last().state, CallState::Complete(_)));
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
    room.fake().fails = true;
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
