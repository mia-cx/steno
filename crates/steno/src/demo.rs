//! Made-up data and answers, to look at the app without its Engine. Nothing here touches the Mac.
use crate::{models, state::*};
use gpui_kit::{App, Entity};
use jiff::{ToSpan, ZonedDateTime, civil::time};
use std::{sync::Arc, time::Duration};

pub fn state() -> State {
    use Switch::*;
    let app = |id: &str, name: &str, folder: &str, set: &[(AppSwitch, bool)]| AppRule {
        id: id.into(),
        name: name.into(),
        path: format!("{folder}/{name}.app"),
        set: set.iter().copied().collect(),
    };
    let dictated = |app: &str, inserted| Kind::Dictated { app: app.into(), inserted };
    let call = |title: &str, minutes, speakers: &[&str]| Kind::Call {
        title: title.into(),
        minutes,
        speakers: speakers.iter().map(|name| name.to_string()).collect(),
    };
    let entries = [
        (
            0,
            14,
            32,
            dictated("com.apple.mail", true),
            "hi noor um the train gets in at ten past nine so uh let's meet at the coffee place on the square no wait at the station",
            Some("Hi Noor, the train gets in at ten past nine, so let's meet at the station."),
        ),
        (
            0,
            14,
            5,
            dictated("com.apple.finder", false),
            "remember to ask sam about the uh the projector cable",
            Some("Remember to ask Sam about the projector cable."),
        ),
        (
            0,
            11,
            0,
            call("Garden plans", 42, &["Noor", "Sam", "You"]),
            "Noor: so if we uh if we put the beds along the wall we keep the path free\nSam: yeah and the and the compost goes behind the shed\nYou: then I'll order wood for three beds",
            Some(
                "Noor: If we put the beds along the wall, we keep the path free.\nSam: And the compost goes behind the shed.\nYou: Then I'll order wood for three beds.",
            ),
        ),
        (
            0,
            9,
            41,
            dictated("com.apple.Notes", true),
            "ik heb de sleutel bij de buren gelegd dus eh je kunt er gewoon in",
            Some("Ik heb de sleutel bij de buren gelegd, dus je kunt er gewoon in."),
        ),
        (1, 21, 17, dictated("com.apple.MobileSMS", true), "On my way.", None),
        (
            1,
            16,
            48,
            dictated("com.apple.TextEdit", true),
            "chapter two starts with the letter um it's raining the lamp flickers and mara reads the first line three times before she understands that it wasn't written to her but to the person who lived in the house before her and who left without telling anybody where to and she puts the kettle on and she reads it again and only then does she notice the date",
            Some(
                "Chapter two starts with the letter. It's raining, the lamp flickers, and Mara reads the first line three times before she understands that it wasn't written to her, but to the person who lived in the house before her and who left without telling anybody where to. She puts the kettle on and reads it again. Only then does she notice the date.",
            ),
        ),
        (
            6,
            13,
            30,
            call("Rehearsal", 7, &["Speaker 1", "Speaker 2"]),
            "Speaker 1: again from the bridge\nSpeaker 2: okay but uh slower this time",
            Some("Speaker 1: Again from the bridge.\nSpeaker 2: Okay, but slower this time."),
        ),
    ];
    let today = ZonedDateTime::now();
    let history = entries.into_iter().zip(1..).map(|((days, hour, minute, kind, raw, cleaned), id)| Entry {
        id,
        at: today
            .checked_sub(days.days())
            .and_then(|day| day.with().time(time(hour, minute, 0, 0)).build())
            .expect("a time this week"),
        kind,
        raw: raw.into(),
        cleaned: cleaned.map(Into::into),
    });
    let pairs = |list: &[(&str, &str)]| list.iter().map(|(from, to)| (from.to_string(), to.to_string())).collect();
    let chosen = models::pick(16);
    let details = [Detail::Passwords, Detail::Bank, Detail::Cards, Detail::Identity];
    let switches = [
        Mode(super::state::Mode::Talk),
        Mode(super::state::Mode::Call),
        Mode(super::state::Mode::Tab),
        LaunchAtLogin,
        CleanUp,
        RemindInCall,
        LearnSuggestions,
        OtherApps(AppSwitch::Suggest),
        OtherApps(AppSwitch::CleanUp),
        Read(Context::Place),
        Read(Context::Recent),
    ];
    State {
        modes: super::state::Mode::ALL.map(|mode| (mode, Now::Ready)).into(),
        on: switches.into_iter().chain(details.map(Hide)).collect(),
        granted: [Permission::Apps, Permission::Microphone, Permission::AppSound, Permission::QuietMac].into(),
        front: Some("com.apple.mail".into()),
        apps: vec![
            app("com.apple.mail", "Mail", "/System/Applications", &[]),
            app("com.apple.MobileSMS", "Messages", "/System/Applications", &[(AppSwitch::CleanUp, false)]),
            app("com.apple.Notes", "Notes", "/System/Applications", &[]),
            app("com.apple.Safari", "Safari", "/Applications", &[]),
            app("com.apple.Terminal", "Terminal", "/System/Applications/Utilities", &[(AppSwitch::Suggest, false), (AppSwitch::CleanUp, false)]),
            app("com.apple.TextEdit", "TextEdit", "/System/Applications", &[]),
        ],
        history: Arc::new(history.collect()),
        dictionary: ["Daedalus", "GGUF", "Isala", "Mara", "Nemotron", "Noor", "Obsidian", "Textile", "T3 Code"].map(Into::into).into(),
        pairs: [
            (Pairs::Corrections, pairs(&[("oh city in", "Obsidian"), ("text aisle", "Textile")])),
            (Pairs::Replacements, pairs(&[
                ("my address", "Voorbeeldstraat 12, 1234 AB Utrecht"),
                ("sign off", "Thanks for reading this far. I'm around all week if you want to talk it through.\n\nKind regards"),
            ])),
        ].into(),
        deleted: None,
        memory: 16,
        downloaded: chosen.values().cloned().collect(),
        downloading: [("Cohere Transcribe 2.0 Nano".to_string(), 0.42)].into(),
        chosen,
        server: Server::Automatic,
        about_me: "I write short messages, in Dutch with friends and in English at work.".into(),
        call_folder: None,
        keep: [(Kept::DictatedText, 90), (Kept::DictatedSound, 7), (Kept::CallSound, 30), (Kept::Writing, 90)].into(),
        stored_bytes: 48_300_000,
        ..State::default()
    }
}

/// A new installation: nothing allowed, said or saved yet.
pub fn first_start() -> State {
    State {
        granted: Default::default(),
        history: Default::default(),
        dictionary: Default::default(),
        pairs: Default::default(),
        apps: vec![],
        front: None,
        stored_bytes: 0,
        about_me: String::new(),
        downloading: Default::default(),
        ..state()
    }
}

pub fn bar(name: &str) -> Option<Bar> {
    let words = "Hi Noor, the train gets in at ten past nine, so let's meet at the station. Can you bring the drawings and the long tape measure? I'll take care of the";
    let text = "Remember to ask Sam about the projector cable, and whether the room is free on Thursday.";
    Some(match name {
        "waiting" => Bar::Listening { words: String::new(), is_deaf: false },
        "listening" => Bar::Listening { words: words.into(), is_deaf: false },
        "deaf" => Bar::Listening { words: words.into(), is_deaf: true },
        "finishing" => Bar::Finishing { words: words.into() },
        "done" => Bar::Done,
        "no-place" => Bar::NotWritten { why: Why::NoField, text: text.into() },
        "unsure" => Bar::NotWritten { why: Why::Unsure, text: text.into() },
        "notice" => Bar::Notice(Notice::NoMicrophonePermission),
        "ask" => Bar::Ask { from: "text aisle".into(), to: "Textile".into() },
        _ => return None,
    })
}

/// Answers an action the way the Engine would, without doing anything.
pub fn answer(state: &Entity<State>, shown: &Entity<Shown>, action: Action, cx: &mut App) {
    if matches!(action, Action::CloseBar | Action::Correct(_)) {
        shown.update(cx, |shown, cx| {
            shown.bar = None;
            cx.notify();
        });
    }
    state.update(cx, |state, cx| {
        if let Action::Allow(permission) = action {
            state.granted.insert(permission);
        }
        state.apply(action.clone());
        cx.notify();
    });
    if let Action::Download(model) = action {
        let state = state.downgrade();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let running = state.update(cx, |state, cx| {
                    cx.notify();
                    let Some(done) = state.downloading.get_mut(&model) else { return false };
                    *done += 0.04;
                    if *done < 1. {
                        return true;
                    }
                    state.downloading.remove(&model);
                    state.downloaded.insert(model.clone());
                    false
                });
                if !running.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }
}
