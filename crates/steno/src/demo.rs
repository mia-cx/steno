//! Made-up data and answers, to look at the app without its Engine. Nothing here touches the Mac.
pub mod calls;

use crate::{
    engine::new_installation,
    models::{self, Job, Package},
    state::*,
};
use gpui_kit::{App, Entity};
use jiff::{ToSpan, ZonedDateTime, civil::time};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, SystemTime},
};
use steno_core::call::Phase;
use steno_mac::{GlobeUse, Owner, WrongKey};
use steno_store::CallId;

/// The words that Tab learned.
const LEARNED: [&str; 24] = [
    "greenhouse",
    "Noor",
    "Daedalus",
    "dahlia",
    "seedlings",
    "Textile",
    "trellis",
    "Zeeburg",
    "ferry",
    "compost",
    "weekend",
    "watering",
    "chapter",
    "manuscript",
    "allotment",
    "sunflower",
    "raspberries",
    "Pim",
    "invoice",
    "roughly",
    "shed",
    "gardeners",
    "pruning",
    "tomorrow",
];

pub fn state() -> State {
    use Switch::*;
    let app = |id: &str, name: &str, folder: &str, set: &[(AppSwitch, bool)]| AppRule {
        id: id.into(),
        name: name.into(),
        path: format!("{folder}/{name}.app"),
        set: set.iter().copied().collect(),
    };
    let dictated = |app: &str, inserted| Kind::Dictated { app: app.into(), inserted };
    let call = |id, title: &str, minutes, speakers: &[&str]| Kind::Call {
        id: CallId(id),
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
            call(1, "Garden plans", 42, &["Noor", "Sam", "You"]),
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
            call(2, "Rehearsal", 7, &["Speaker 1", "Speaker 2"]),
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
        LearnTyping,
        OtherApps(AppSwitch::Suggest),
        OtherApps(AppSwitch::CleanUp),
        Read(Context::Place),
        Read(Context::Screen),
        Read(Context::Recent),
    ];
    State {
        modes: super::state::Mode::ALL.map(|mode| (mode, Now::Ready)).into(),
        on: switches.into_iter().chain(details.map(Hide)).collect(),
        granted: [
            Permission::Apps,
            Permission::Microphone,
            Permission::AppSound,
            Permission::Screen,
            Permission::QuietMac,
        ]
        .into(),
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
        downloaded: first_packages(&chosen, 16),
        chosen,
        server: Server::Automatic,
        about_me: "I write short messages, in Dutch with friends and in English at work.".into(),
        call_folder: None,
        call_apps: [("com.microsoft.teams2", "Teams", true), ("com.apple.Safari", "Safari", false)]
            .map(|(id, name, is_in_call)| CallApp { id: id.into(), name: name.into(), is_in_call })
            .into(),
        drafts: Some(Service::ClaudeCode),
        has_t3_code: true,
        keep: [(Kept::DictatedText, 90), (Kept::DictatedSound, 7), (Kept::CallSound, 30), (Kept::Writing, 90)].into(),
        stored_bytes: 48_300_000,
        learned: 214,
        ..State::default()
    }
}

/// The models that do the jobs which need a download.
fn first_packages(chosen: &BTreeMap<Job, String>, memory: u64) -> BTreeSet<Package> {
    Job::ALL.iter().filter_map(|job| models::in_use(*job, chosen.get(job), &BTreeSet::new(), memory)).collect()
}

/// A Call that has recorded for some minutes.
pub fn call_now() -> crate::calls::Now {
    crate::calls::Now {
        id: CallId(3),
        title: "Teams".into(),
        started_at: SystemTime::now() - Duration::from_secs(12 * 60 + 41),
        phase: Phase::Recording,
        muted_by: None,
        offers_mute: true,
    }
}

/// A row that takes a key gets one that another app has.
pub fn taken() -> Record {
    let key = "alt+Space".parse().expect("a shortcut");
    std::rc::Rc::new(move |on_end| {
        on_end(Some(Err(WrongKey::Taken(key, Owner::AnotherApp))));
        Box::new(())
    })
}

/// A new installation, while the speech model comes in.
pub fn first_start() -> State {
    let mut state = new_installation(24);
    let speech = state.package(Job::TalkSpeech).expect("a model for Talk");
    state.downloading.insert(speech, 0.4);
    state.globe_use = Some(GlobeUse::InputSource);
    state.old_writing = Some(OldWriting::Waits(1_204));
    state
}

pub fn bar(name: &str) -> Option<Bar> {
    let listening = |settled: &str, loose: &str, is_hands_free| {
        let said = Said { settled: settled.into(), loose: loose.into() };
        Bar::Listening { said, is_deaf: false, is_hands_free }
    };
    let settled = "Hi Noor, the train gets in at ten past nine, so let's meet at the station. Can you bring the drawings and the long tape measure?";
    let loose = "uh I'll take care of the";
    let text = "Remember to ask Sam about the projector cable, and whether the room is free on Thursday.";
    Some(match name {
        "waiting" => listening("", "", false),
        "hands-free" => listening("", "", true),
        "first-words" => listening("", "hi noor the train gets", false),
        "listening" => listening(settled, loose, false),
        "hands-free-words" => listening(settled, loose, true),
        "deaf" => Bar::Listening { said: Said::default(), is_deaf: true, is_hands_free: false },
        "finishing" => Bar::Finishing(Said { settled: settled.into(), loose: format!("{loose} coffee") }),
        "done" => Bar::Done(format!("{settled} I'll take care of the coffee.")),
        "no-place" => Bar::NotWritten { why: Why::NoField, text: text.into() },
        "unsure" => Bar::NotWritten { why: Why::Unsure, text: text.into() },
        "notice" => Bar::Notice(Notice::NoMicrophonePermission),
        "ask" => Bar::Ask { from: "text aisle".into(), to: "Textile".into() },
        _ => return None,
    })
}

/// A whole dictation, as fast as somebody talks: live words, their clean-up, and the text that was inserted.
pub fn dictate(shown: &Entity<Shown>, cx: &mut App) {
    let pieces = [
        ("uh hi noor the train gets in at ten past nine", "Hi Noor, the train gets in at ten past nine."),
        ("can you um bring the drawings and the tape measure", "Can you bring the drawings and the tape measure?"),
    ];
    let shown = shown.clone();
    cx.spawn(async move |cx| {
        let mut settled = String::new();
        let step = |bar: Option<Bar>, level, cx: &mut gpui_kit::AsyncApp| {
            shown.update(cx, |shown, cx| {
                shown.show(bar);
                shown.hear(level);
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_millis(120))
        };
        let listening = |settled: &str, loose: &str| {
            let said = Said { settled: settled.into(), loose: loose.into() };
            Some(Bar::Listening { said, is_deaf: false, is_hands_free: false })
        };
        for level in [0., 0.1, 0.4, 0.7, 0.6, 0.8] {
            step(listening("", ""), level, cx).await;
        }
        for (raw, cleaned) in pieces {
            let ends = raw.match_indices(' ').map(|(at, _)| at).chain([raw.len()]);
            for (end, level) in ends.zip([0.7, 0.4, 0.8, 0.6, 0.3].into_iter().cycle()) {
                step(listening(&settled, &raw[..end]), level, cx).await;
                step(listening(&settled, &raw[..end]), level * 0.6, cx).await;
            }
            for _ in 0..5 {
                step(listening(&settled, raw), 0., cx).await;
            }
            settled = [&settled, cleaned].map(str::trim).join(" ").trim().to_owned();
            step(listening(&settled, ""), 0., cx).await;
        }
        for _ in 0..10 {
            step(Some(Bar::Done(settled.clone())), 0., cx).await;
        }
        step(None, 0., cx).await;
    })
    .detach();
}

/// Answers an action the way the Engine would, without doing anything.
pub fn answer(state: &Entity<State>, shown: &Entity<Shown>, action: Action, cx: &mut App) {
    if let Action::Call(wish) = action {
        return calls::answer(state, wish, cx);
    }
    if matches!(action, Action::CloseBar | Action::Correct(_) | Action::InsertDictation | Action::ThrowDictationAway) {
        shown.update(cx, |shown, cx| {
            shown.bar = None;
            cx.notify();
        });
    }
    state.update(cx, |state, cx| {
        match action {
            // As on a Mac, where only a new start of Steno has it.
            Action::Allow(Permission::Screen) => state.needs_new_start = true,
            Action::Allow(permission) => _ = state.granted.insert(permission),
            _ => {}
        }
        if let Action::BringOver = action {
            state.old_writing = Some(OldWriting::Running);
        }
        state.apply(action.clone());
        if state.learned_words.is_some() || matches!(action, Action::ShowLearned(true)) {
            let left = LEARNED.iter().filter(|word| !state.removed_words.contains_key(**word));
            state.learned_words = Some(Arc::new(left.map(|word| (*word).into()).collect()));
        }
        cx.notify();
    });
    if let Action::BringOver = action {
        let state = state.downgrade();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = state.update(cx, |state, cx| {
                state.old_writing = Some(OldWriting::Done(980));
                cx.notify();
            });
        })
        .detach();
    }
    let package = match action {
        Action::Download(package) => Some(package),
        Action::UseModel(job, _) => state.read(cx).next.get(&job).copied(),
        _ => None,
    };
    if let Some(package) = package {
        let state = state.downgrade();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let running = state.update(cx, |state, cx| {
                    cx.notify();
                    let Some(done) = state.downloading.get_mut(&package) else { return false };
                    *done += 0.04;
                    if *done < 1. {
                        return true;
                    }
                    state.arrived(package);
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
