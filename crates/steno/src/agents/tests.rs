//! Asks Steno over a real socket, as `steno-mcp` does, and looks at every byte that comes back.
use super::*;
use crate::{
    calls::{Input, Written},
    made_up::Keys,
};
use core::prelude::v1::test;
use std::{
    io::{BufRead, BufReader},
    sync::mpsc::{Receiver, channel},
    time::SystemTime,
};
use steno_board::{Board, Drawing, Rect, Typing};
use steno_core::transcript::{Checkpoint, SourceId, SpeakerId, Turn, TurnChange, TurnId, Update};
use steno_mcp::{Ask, NOT_THERE, Part};
use steno_notes::{Draft, Notes, Sketch};
use steno_store::{Artifact, NewSource, NotesText};
use tempfile::TempDir;

/// Asks over the socket. A picture is only told of here.
fn ask(socket: &std::path::Path, key: &str, asked: &Ask) -> Result<Vec<String>, String> {
    let text = |part| match part {
        Part::Text(text) => text,
        Part::Png { png } => format!("a picture of {} bytes", png.len()),
    };
    steno_mcp::ask(socket, key, asked).map(|parts| parts.into_iter().map(text).collect())
}

struct Mac {
    folder: TempDir,
    store: Store,
    agents: Agents,
    settings: Settings,
    calls: Receiver<Input>,
}

/// Those who answer agents have a low priority, so on a busy Mac an answer can take a while.
const PATIENCE: Duration = Duration::from_secs(60);
const CARD: &str = "4111 1111 1111 1111";

impl Mac {
    /// Steno with this key and every rule on private details, and without any Call.
    fn new(key: Option<&str>) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("store"), &Keys::new(folder.path().join("keys"))).unwrap();
        let settings = Settings {
            key: key.map(str::to_owned),
            hides: Kind::ALL.into(),
            countries: vec!["NL".into(), "US".into()],
            gone: Vec::new(),
        };
        let (sender, calls) = channel();
        let log = Log::to(folder.path().join("steno.log"));
        let agents = Agents::new(store.share().unwrap(), folder.path().join("s"), sender, log, settings.clone());
        Self { folder, store, agents, settings, calls }
    }

    fn set(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        self.agents.set(self.settings.clone());
    }

    fn socket(&self) -> PathBuf {
        self.folder.path().join("s")
    }

    fn ask(&self, asked: Ask) -> Result<Vec<String>, String> {
        ask(&self.socket(), self.settings.key.as_deref().unwrap_or("none"), &asked)
    }

    fn list(&self) -> serde_json::Value {
        serde_json::from_str(&self.ask(Ask::ListCalls { from: None }).unwrap()[0]).unwrap()
    }

    fn read(&self, call: CallId, what: &str, from: Option<String>) -> Vec<String> {
        self.ask(Ask::Read { call: call.0, what: what.into(), from }).unwrap()
    }

    /// Every part of something, the way an agent goes on from one to the next.
    fn read_all(&self, call: CallId, what: &str) -> Vec<String> {
        let (mut parts, mut from) = (Vec::new(), None);
        loop {
            let [part, after] = <[String; 2]>::try_from(self.read(call, what, from)).unwrap();
            parts.push(part);
            if !after.starts_with("There is more") {
                return parts;
            }
            from = Some(quoted(&after));
        }
    }

    /// A Call that runs, with the owner and an app.
    fn start_call(&self, title: &str) -> CallId {
        let call = self.store.start_call(title, SystemTime::now()).unwrap();
        for (name, is_owner) in [("Mic", true), ("Teams", false)] {
            self.store.add_source(call, NewSource { key: name, name, is_owner, is_steady: true }).unwrap();
        }
        call
    }

    fn end_call(&self, call: CallId) {
        self.store.stop_call(call, SystemTime::now()).unwrap();
        self.store.complete_call(call).unwrap();
    }

    /// Somebody in one of the two says something from this second on.
    fn say(&mut self, call: CallId, [source, number]: [u32; 2], second: u64, text: &str) {
        let source = SourceId(source);
        let id = TurnId { source, number };
        let start = second * 16_000;
        let turn = Turn { id, speaker: SpeakerId { source, number: 0 }, start, end: start + 16_000, text: text.into() };
        let changes = vec![TurnChange::Started(turn), TurnChange::Finished(id)];
        let update = Update { changes, pending: String::new(), resume_from: Checkpoint::default() };
        self.store.save_heard(call, source, &update).unwrap();
    }

    fn keep(&self, call: CallId, name: &str, state: serde_json::Value) {
        self.store.save_draft(call, &Artifact { name: name.into(), content: Vec::new() }, &state, false).unwrap();
    }
}

fn draft(text: &str) -> Draft {
    let mut draft = Draft::new("");
    draft.edit(text);
    draft
}

/// The text between the first quotes.
fn quoted(text: &str) -> String {
    text.split('"').nth(1).unwrap().to_owned()
}

/// What comes over a connection until Steno ends it.
fn rest(guest: &UnixStream) -> String {
    // This fails when it has ended already.
    let _ = guest.set_read_timeout(Some(Duration::from_secs(20)));
    let mut text = String::new();
    // An end from the other side can also be an error.
    let _ = BufReader::new(guest).read_to_string(&mut text);
    text
}

#[test]
fn nothing_listens_while_it_is_off() {
    let mut mac = Mac::new(None);
    let nobody = |mac: &Mac| {
        assert!(!mac.socket().exists() && UnixStream::connect(mac.socket()).is_err());
        assert_eq!(mac.ask(Ask::ListCalls { from: None }), Err(NOT_THERE.into()));
    };
    nobody(&mac);
    mac.set(|settings| settings.key = Some("key".into()));
    assert_eq!(mac.list(), serde_json::json!([]));
    let mode = fs::metadata(mac.socket()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "only for the owner");
    let waits = UnixStream::connect(mac.socket()).unwrap();
    mac.set(|settings| settings.key = None);
    nobody(&mac);
    assert_eq!(rest(&waits), "", "whoever was there is sent away");
    // On and off again, and after a crash that left the socket behind.
    mac.set(|settings| settings.key = Some("key".into()));
    assert_eq!(mac.list(), serde_json::json!([]));
    let (store, socket) = (mac.store.share().unwrap(), mac.socket());
    std::mem::forget(std::mem::replace(
        &mut mac.agents,
        Agents::new(store, socket, channel().0, Log::to(PathBuf::from("/dev/null")), Settings::default()),
    ));
    mac.set(|_| {});
    assert_eq!(mac.list(), serde_json::json!([]));
}

#[test]
fn nobody_gets_in_without_the_key() {
    let mut mac = Mac::new(Some("the right key"));
    let call = mac.start_call("Secret plans");
    mac.say(call, [0, 0], 1, "We sell the shed.");
    for key in ["", "the right ke", "the right key ", "the wrong key"] {
        assert_eq!(ask(&mac.socket(), key, &Ask::ListCalls { from: None }), Err(OTHER_KEY.into()), "{key}");
    }
    // What a browser would send, and other nonsense. All of it ends without a word about a Call.
    let long = "x".repeat(2 * LONGEST);
    for text in ["POST / HTTP/1.1\r\nHost: localhost\r\n\r\n{}\r\n", "{}\n", "{\"ask\":{}}\n", &long] {
        let guest = UnixStream::connect(mac.socket()).unwrap();
        let _ = (&guest).write_all(text.as_bytes());
        assert_eq!(rest(&guest), "");
    }
    assert_eq!(mac.list()[0]["title"], "Secret plans", "it still answers whoever has it");
}

#[test]
fn a_new_key_ends_what_is_connected() {
    let mut mac = Mac::new(Some("old"));
    let call = mac.start_call("Plan");
    let guest = UnixStream::connect(mac.socket()).unwrap();
    thread::sleep(Duration::from_millis(100));
    let began = Instant::now();
    mac.set(|settings| settings.key = Some("new".into()));
    assert_eq!(rest(&guest), "");
    assert!(began.elapsed() < Duration::from_secs(1), "at once");
    assert_eq!(ask(&mac.socket(), "old", &Ask::ListCalls { from: None }), Err(OTHER_KEY.into()));
    assert_eq!(mac.list()[0]["title"], "Plan");

    // The same for one whose question is being answered.
    let socket = mac.socket();
    let asked = Ask::AddDocument { call: call.0, name: "a mail".into(), text: "Hi".into() };
    let waits = thread::spawn(move || ask(&socket, "new", &asked));
    let input = mac.calls.recv_timeout(PATIENCE);
    let Ok(Input::Document { answer, is_still, .. }) = input else { panic!("nothing") };
    assert!(is_still());
    mac.set(|settings| settings.key = Some("newer".into()));
    assert!(!is_still(), "the Engine asks this right before it keeps the document");
    assert!(waits.join().unwrap().unwrap_err().contains("stopped"));
    let _ = answer.send(Ok(()));
    assert_eq!(mac.list()[0]["title"], "Plan");
}

#[test]
fn an_agent_gets_no_more_than_a_cloud_model() {
    let mut mac = Mac::new(Some("key"));
    let call = mac.start_call("Dinner with Pieter Jansen");
    mac.store.name_speaker(call, SpeakerId { source: SourceId(1), number: 0 }, "Will").unwrap();
    mac.say(call, [0, 0], 1, "So did Pieter Jansen call you?");
    mac.say(call, [1, 0], 5, &format!("Yes, pay with {CARD}, or call 06-12345678. Will you mail Fenna de Wit?"));
    let mut notes = Notes::default();
    notes.add(steno_notes::Kind::ToDo, "Mail Fenna de Wit about 06-12345678");
    mac.store.save_notes(call, &notes, &NotesText::default()).unwrap();
    let document = draft("Dear Pieter Jansen,\n\nWill pays.");
    let details = serde_json::json!({ "draft": document, "hidden": [["Name", "Zwolle Gardens"]] });
    mac.keep(call, "a mail to Pieter Jansen.md", details);
    let mut drawing = Drawing::default();
    for (id, text, y) in [("a", "Fenna de Wit", 0.), ("b", "Zwolle Gardens", 200.)] {
        drawing.draw(id, steno_board::Kind::Box, Rect::new([0., y], [260., 60.]));
        drawing.write(id, text);
    }
    drawing.connect("c", ["a", "b"]);
    drawing.write("c", CARD);
    let board = Sketch::on("who pays", Board::new(drawing));
    mac.keep(call, "who pays.excalidraw", serde_json::json!({ "sketch": board, "hidden": [] }));
    mac.end_call(call);

    // Every byte that goes out, from every tool.
    let mut out = Vec::new();
    let mut raw = |ask: Ask| {
        let mut guest = UnixStream::connect(mac.socket()).unwrap();
        let question = Question { key: "key".into(), ask: serde_json::to_value(ask).unwrap() };
        guest.write_all(format!("{}\n", serde_json::to_string(&question).unwrap()).as_bytes()).unwrap();
        let mut answer = String::new();
        BufReader::new(&guest).read_line(&mut answer).unwrap();
        out.push(answer);
    };
    raw(Ask::ListCalls { from: None });
    let listed = mac.list()[0].clone();
    let name = listed["documents"][0].as_str().unwrap().to_owned();
    for what in ["transcript", "notes", &name, "who pays.excalidraw", "nothing"] {
        raw(Ask::Read { call: call.0, what: what.into(), from: None });
    }
    for secret in ["Pieter", "Jansen", "Fenna", "Will", "4111", "1111", "12345678", "Zwolle"] {
        assert!(out.iter().all(|text| !text.contains(secret)), "{secret}: {out:#?}");
    }

    // One thing has one stand-in, wherever it is.
    let person = quoted(&format!("\"{}\"", listed["title"].as_str().unwrap().trim_start_matches("Dinner with ")));
    assert!(person.starts_with("[person "), "{person}");
    assert_eq!(name, format!("a mail to {person}.md"));
    assert!(mac.read(call, "transcript", None)[0].contains(&format!("You: So did {person} call you?")));
    assert!(mac.read(call, &name, None)[0].starts_with(&format!("Dear {person},")));
    assert!(mac.read(call, "who pays.excalidraw", None)[0].contains("a>b| [payment card 1]"));
    assert!(mac.read(call, "notes", None)[0].starts_with("To-dos\n- Mail [person "));

    // Nobody hears that a real name is there by trying it.
    let tried = |name: &str| mac.ask(Ask::Read { call: call.0, what: name.into(), from: None });
    assert_eq!(tried("a mail to Pieter Jansen.md"), tried("a mail to Somebody Else.md"));

    // A stand-in that comes back is the real thing for the owner only.
    let text = format!("Dear {person}, use [payment card 1]. Not [person 99].");
    let (name, text, hidden, _, _) = add(&mac, call, &format!("a note for {person}"), &text);
    assert_eq!(name, "a note for Pieter Jansen");
    assert_eq!(text, format!("Dear Pieter Jansen, use {CARD}. Not [person 99]."));
    assert_eq!(hidden, [(Kind::Card, CARD.into()), (Kind::Name, "Pieter Jansen".into())]);

    // What the owner doesn't hide is there, and a change of that counts at once.
    mac.set(|settings| settings.hides = vec![Kind::Card]);
    let transcript = mac.read(call, "transcript", None).remove(0);
    assert!(transcript.contains("Pieter Jansen") && transcript.contains("[payment card 1]"), "{transcript}");
}

/// Hands in a document and answers in place of the Engine of Calls. Gives what came there, and what the agent hears.
type Added = (String, String, Vec<(Kind, String)>, Written, String);

fn add(mac: &Mac, call: CallId, name: &str, text: &str) -> Added {
    let asked = Ask::AddDocument { call: call.0, name: name.into(), text: text.into() };
    let (socket, key) = (mac.socket(), mac.settings.key.clone().unwrap());
    let waits = thread::spawn(move || ask(&socket, &key, &asked));
    let input = mac.calls.recv_timeout(PATIENCE);
    let Ok(Input::Document { name, text, hidden, written, answer, .. }) = input else { panic!("nothing came") };
    answer.send(Ok(())).unwrap();
    (name, text, hidden, written, waits.join().unwrap().unwrap().remove(0))
}

/// An agent can write whatever it wants around a stand-in, or try names, and read that back.
#[test]
fn an_agent_never_finds_out_who_is_behind_a_stand_in() {
    let mut mac = Mac::new(Some("key"));
    let call = mac.start_call("Plan");
    mac.say(call, [0, 0], 1, "We ask Pieter Jansen.");
    mac.keep(call, "a mail to Pieter Jansen.md", serde_json::json!({ "draft": draft("Hi"), "hidden": [] }));
    let long = "x".repeat(44);
    let tries = [
        ("a mail to [person 1]".to_owned(), "x[person 1]x and x[PERSON 1]".to_owned()),
        // A file name has at most 50 letters, so the owner sees only a part of this one.
        (format!("{long}[person 1]"), "Hi".into()),
        ("a mail to Pieter Jansen".into(), "Is it Fenna de Wit, Pieter Jansen or Sam Smith?".into()),
    ];
    for (number, (name, text)) in tries.iter().enumerate() {
        let (real_name, real_text, hidden, written, said) = add(&mac, call, name, text);
        assert!(!said.contains("Pieter") || name.contains("Pieter"), "{said}");
        let known_as = quoted(&said);
        assert_eq!(written, Written { name: known_as.clone(), text: Some(text.clone()) });
        let keep = |mac: &Mac, written: &Written| {
            let state = serde_json::json!({ "draft": draft(&real_text), "hidden": hidden, "written": written });
            mac.keep(call, &format!("{real_name} {number}.md"), state);
        };
        keep(&mac, &written);
        assert_eq!(&mac.read(call, &known_as, None)[0], text, "exactly what it wrote");
        // The owner changed it since. Then it is a text like any other.
        keep(&mac, &Written { text: None, ..written });
        let read = mac.read(call, &known_as, None).remove(0);
        assert!(!read.contains("Pieter") && !read.contains("Jansen"), "{read}");
    }
    let names: Vec<_> = mac.list()[0]["documents"].as_array().unwrap().iter().map(|name| name.to_string()).collect();
    assert!(names.iter().all(|name| !name.contains("xPie") && !name.contains("xP")), "{names:?}");
    // The number says that there was one with this name, which the agent knows from the list.
    assert!(names.contains(&"\"a mail to [person 1] 2.md\"".into()), "{names:?}");
    // And this one has no number, though there is one with that name for the owner.
    assert!(names.contains(&"\"a mail to Pieter Jansen.md\"".into()), "{names:?}");
}

/// An agent that goes on after a new start of Steno uses what it was told before, and a mail would name somebody else.
#[test]
fn a_stand_in_stands_for_the_same_after_a_new_start() {
    const OTHER: &str = "5500 0000 0000 0004";
    let mut mac = Mac::new(Some("key"));
    let call = mac.start_call("Plan");
    mac.say(call, [0, 0], 1, "We ask Pieter Jansen.");
    mac.keep(call, "a.md", serde_json::json!({ "draft": draft(CARD), "hidden": [] }));
    mac.keep(call, "b.md", serde_json::json!({ "draft": draft(OTHER), "hidden": [] }));
    let is_new_start = |mac: &mut Mac| {
        mac.set(|settings| settings.key = None);
        mac.set(|settings| settings.key = Some("key".into()));
    };
    let asked = "Dear [person 1], use [payment card 1] and not [payment card 2].";
    let meant = format!("Dear Pieter Jansen, use {CARD} and not {OTHER}.");
    let read = |mac: &Mac, what: &str| mac.read(call, what, None).remove(0);
    assert_eq!((read(&mac, "a.md"), read(&mac, "b.md")), ("[payment card 1]\n".into(), "[payment card 2]\n".into()));
    assert!(read(&mac, "transcript").contains("ask [person 1]."));

    // Something else comes first now, everywhere.
    mac.store.rename_call(call, "Fenna de Wit").unwrap();
    mac.store.name_speaker(call, SpeakerId { source: SourceId(0), number: 0 }, "Dirk Kriekaard").unwrap();
    mac.say(call, [1, 0], 0, "Not with 3400 0000 0000 009.");
    is_new_start(&mut mac);
    assert_eq!(add(&mac, call, "a mail", asked).1, meant);
    assert_eq!((read(&mac, "b.md"), read(&mac, "a.md")), ("[payment card 2]\n".into(), "[payment card 1]\n".into()));
    assert_eq!(mac.list()[0]["title"], "[person 2]");

    // The same with other kinds of details, and back again.
    mac.set(|settings| settings.hides = vec![Kind::Card]);
    assert_eq!(add(&mac, call, "a mail", asked).1, meant);
    assert_eq!(mac.list()[0]["title"], "Fenna de Wit");
    is_new_start(&mut mac);
    mac.set(|settings| settings.hides = Kind::ALL.into());
    assert_eq!(add(&mac, call, "a mail", asked).1, meant);
    assert_eq!(mac.list()[0]["title"], "[person 2]");
}

/// Without that, a stand-in could mean something else after the next start.
#[test]
fn nobody_hears_a_stand_in_that_could_not_be_kept() {
    let mut mac = Mac::new(Some("key"));
    let call = mac.start_call("Plan");
    mac.say(call, [0, 0], 1, "We ask Pieter Jansen.");
    mac.store.save_stand_ins(call, [("[person1]", "Fenna de Wit")].into_iter()).unwrap();
    assert!(mac.read(call, "transcript", None)[0].contains("ask [person 2]."));
    // Another Steno would have given this one away since.
    mac.store.save_stand_ins(call, [("[person3]", "Sam Smith")].into_iter()).unwrap();
    mac.say(call, [0, 1], 9, "And Dirk Kriekaard.");
    assert!(mac.ask(Ask::Read { call: call.0, what: "transcript".into(), from: None }).is_err());
    assert!(mac.read(call, "transcript", None)[0].contains("And [person 4]."));
}

/// Nobody can tell yet that the first 15 digits are private.
#[test]
fn an_agent_gets_the_text_from_before_the_owner_typed() {
    let mac = Mac::new(Some("key"));
    let call = mac.start_call("Plan");
    let mut drawing = Drawing::default();
    drawing.draw("a", steno_board::Kind::Box, Rect::new([0., 0.], [260., 60.]));
    drawing.write("a", "Friday");
    let mut board = Sketch::on("who pays", Board::new(drawing));
    let mut typing = Typing::new("a");
    board.begin("a");
    let read = |board: &Sketch| {
        mac.keep(call, "who pays.excalidraw", serde_json::json!({ "sketch": board, "hidden": [] }));
        mac.read(call, "who pays.excalidraw", None).remove(0)
    };
    for end in 1..=CARD.len() {
        let step = typing.types(board.board().drawing(), &CARD[..end]);
        board.edit(&step);
        let text = read(&board);
        assert!(text.contains("Friday") && !text.contains('4'), "{text}");
    }
    board.end();
    assert!(read(&board).contains("[payment card 1]"));
}

/// The owner can bring back a deleted one after an agent used its name again, and give one a name that an agent used.
#[test]
fn agents_can_tell_two_documents_with_one_name_apart() {
    let mac = Mac::new(Some("key"));
    let call = mac.start_call("Plan");
    let keep = |name: &str, text: &str, known_as: Option<&str>| {
        let written = known_as.map(|name| Written { name: name.into(), text: Some(text.into()) });
        mac.keep(call, name, serde_json::json!({ "draft": draft(text), "hidden": [], "written": written }));
    };
    keep("a.md", "one", Some("plan.md"));
    keep("b.md", "two", Some("plan.md"));
    keep("c.md", "three", Some("plan 2.md"));
    keep("plan.md", "four", None);
    let names = mac.list()[0]["documents"].clone();
    assert_eq!(names, serde_json::json!(["plan.md", "plan 3.md", "plan 2.md", "plan 4.md"]));
    let read = |name: &serde_json::Value| mac.read(call, name.as_str().unwrap(), None).remove(0);
    let texts: Vec<_> = names.as_array().unwrap().iter().map(read).collect();
    assert_eq!(texts, ["one", "two", "three", "four\n"]);
}

/// Somebody in a Call can say what an agent has to write, and one click on an address sends all that is in it.
#[test]
fn an_agent_puts_no_detail_into_an_address() {
    let mut mac = Mac::new(Some("key"));
    let call = mac.start_call("Plan");
    mac.say(call, [0, 0], 1, "We ask Pieter Jansen.");
    mac.read(call, "transcript", None);
    let text = "[Agenda of [person 1]](https://example.com/?n=[person 1]) ![](https://example.com/[person 1].png)";
    let (_, real, hidden, ..) = add(&mac, call, "an agenda", text);
    assert_eq!(real, text.replacen("[person 1]", "Pieter Jansen", 1));
    assert_eq!(hidden.len(), 1);
    // The end of a name isn't the start of the text, so nothing comes back that isn't kept as private.
    let (name, real, hidden, ..) = add(&mac, call, "see [a]:", "[person 1] knows");
    assert_eq!((name.as_str(), real.as_str(), hidden.len()), ("see [a]:", "Pieter Jansen knows", 1));
}

#[test]
fn a_long_call_comes_in_parts_that_miss_nothing() {
    let mut mac = Mac::new(Some("key"));
    let call = mac.start_call("Plan");
    let mut said = Vec::new();
    for number in 0..300 {
        let text = format!("This is thing {number} that we talk about, and {CARD} pays for it all in the end.");
        mac.say(call, [number % 2, number / 2], u64::from(number) * 10, &text);
        said.push(format!("thing {number} that"));
    }
    // Somebody talks for an hour.
    let word = |number: i32| match number % 50 {
        0 => format!("w{number} by {CARD}"),
        _ => format!("w{number}"),
    };
    let words: Vec<_> = (0..9_000).map(word).collect();
    mac.say(call, [0, 150], 4_000, &words.join(" "));
    let parts = mac.read_all(call, "transcript");
    assert!(parts.len() > 4 && parts.iter().all(|part| part.len() <= 20_000), "{}", parts.len());
    // No stand-in is cut in two.
    let is_whole = |part: &String| part.matches("[payment card").count() == part.matches("[payment card 1]").count();
    assert!(parts.iter().all(is_whole));
    let all = parts.concat();
    assert!(!all.contains("4111 1"));
    let places: Vec<_> = said.iter().map(|text| all.find(text.as_str()).unwrap()).collect();
    assert!(places.is_sorted() && said.iter().all(|text| all.matches(text.as_str()).count() == 1));
    let heard: Vec<_> = all.split_whitespace().filter(|word| word.starts_with('w')).collect();
    let is_there = |number: i32| heard.iter().filter(|word| **word == format!("w{number}")).count() == 1;
    assert!((0..9_000).all(is_there));

    // Documents too.
    let text: String = (0..3_000).map(|number| format!("Line {number} with {CARD}.\n")).collect();
    mac.keep(call, "long.md", serde_json::json!({ "draft": draft(&text), "hidden": [] }));
    let parts = mac.read_all(call, "long.md");
    assert_eq!(parts.concat(), text.replace(CARD, "[payment card 1]"));
    assert!(parts.len() > 3 && parts.iter().all(is_whole));
}

#[test]
fn a_call_that_runs_gives_only_what_is_new() {
    let mut mac = Mac::new(Some("key"));
    let call = mac.start_call("Plan");
    mac.say(call, [0, 0], 10, "One.");
    let [text, after] = <[String; 2]>::try_from(mac.read(call, "transcript", None)).unwrap();
    assert_eq!(text, "[0:00:10] You: One.\n");
    assert!(after.contains("still runs"), "{after}");
    // The other side began before that, and is finished later.
    mac.say(call, [1, 0], 5, "Two.");
    mac.say(call, [0, 1], 20, "Three.");
    let [text, after] = <[String; 2]>::try_from(mac.read(call, "transcript", Some(quoted(&after)))).unwrap();
    assert_eq!(text, "[0:00:05] Speaker 1: Two.\n[0:00:20] You: Three.\n");
    let state = |mac: &Mac| mac.list()[0]["state"].as_str().unwrap().to_owned();
    assert_eq!(state(&mac), "still runs");
    // It is over, and its last words come only now.
    mac.store.stop_call(call, SystemTime::now()).unwrap();
    let [text, after] = <[String; 2]>::try_from(mac.read(call, "transcript", Some(quoted(&after)))).unwrap();
    assert_eq!(text, "Nothing more was said.");
    assert!(after.contains("still being written down") && state(&mac).contains("still being written down"), "{after}");
    mac.keep(call, "a.md", serde_json::json!({ "draft": draft("Hi"), "hidden": [] }));
    assert!(mac.read(call, "a.md", None)[1].contains("isn't complete"));
    mac.say(call, [0, 2], 30, "Four.");
    let [text, after] = <[String; 2]>::try_from(mac.read(call, "transcript", Some(quoted(&after)))).unwrap();
    assert_eq!(text, "[0:00:30] You: Four.\n");
    mac.store.complete_call(call).unwrap();
    assert_eq!((state(&mac).as_str(), &*mac.read(call, "a.md", None)[1]), ("complete", "This is the end."));
    let last = mac.read(call, "transcript", Some(quoted(&after)));
    assert_eq!(last, ["Nothing more was said.", "This is the end."]);
    for wrong in ["1", "a.b.c", "0.0"] {
        assert!(mac.ask(Ask::Read { call: call.0, what: "transcript".into(), from: Some(wrong.into()) }).is_err());
    }
}

#[test]
fn a_deleted_call_is_gone_and_many_come_in_parts() {
    let mut mac = Mac::new(Some("key"));
    let calls: Vec<_> = (0..45)
        .map(|number| {
            let call = mac.start_call(&format!("Plan {number}"));
            mac.end_call(call);
            call
        })
        .collect();
    let gone = calls[44];
    mac.set(|settings| settings.gone = vec![gone]);
    let (mut titles, mut from) = (Vec::new(), None);
    loop {
        let answer = mac.ask(Ask::ListCalls { from }).unwrap();
        let part: Vec<serde_json::Value> = serde_json::from_str(&answer[0]).unwrap();
        titles.extend(part.iter().map(|call| call["title"].as_str().unwrap().to_owned()));
        let Some(more) = answer.get(1) else { break };
        from = Some(quoted(more));
    }
    assert_eq!(titles, (0..44).rev().map(|number| format!("Plan {number}")).collect::<Vec<_>>());
    let nothing = Err(format!("There is no Call {}.", gone.0));
    assert_eq!(mac.ask(Ask::Read { call: gone.0, what: "transcript".into(), from: None }), nothing);
    let add = |call: i64, name: &str, text: &str| Ask::AddDocument { call, name: name.into(), text: text.into() };
    assert_eq!(mac.ask(add(gone.0, "a", "b")), nothing);
    // What is no document never gets to the Call.
    for (name, text) in [("", "text"), ("name", " \n"), (&"n".repeat(201), "text"), ("name", &"t".repeat(100_001))] {
        assert!(mac.ask(add(calls[0].0, name, text)).is_err());
    }
    assert!(mac.calls.try_recv().is_err());
}

/// Answers a real agent about a made-up Call for a minute, to try one by hand: run it with `--ignored --nocapture`, and start
/// `steno-mcp` with what it prints.
#[test]
#[ignore = "waits for an agent"]
fn a_real_agent_can_try_it() {
    let mut mac = Mac::new(Some("a key for this test"));
    let call = mac.start_call("Garden plans with Pieter Jansen");
    mac.say(call, [0, 0], 1, "So we put the beds along the wall, and the pond waits until next year.");
    mac.say(call, [1, 0], 9, "Good. And I order the larch before Friday, says Pieter Jansen.");
    mac.end_call(call);
    println!("STENO_KEY='a key for this test' steno-mcp {}", mac.socket().display());
    let until = Instant::now() + Duration::from_secs(60);
    while let Ok(input) = mac.calls.recv_timeout(until.saturating_duration_since(Instant::now())) {
        if let Input::Document { name, text, answer, .. } = input {
            println!("{name}\n{text}");
            let _ = answer.send(Ok(()));
        }
    }
}
