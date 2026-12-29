//! What the channel is told, and that nobody is heard before that.

use steno_discord::{Error, Notice};
use tokio::time::Instant;

use crate::textile::{ANNA, BOT_TOKEN, MadeUp, PLACE, notice};

#[test]
fn the_notice_says_what_the_settings_say() {
    let text = |sound_days, text_days| Notice { sound_days, text_days, ..notice() }.text();
    assert_eq!(
        text(Some(30), None),
        "**Steno is recording this voice channel for Anna.** It writes down who says what.\n\
        - The sound is deleted 30 days after the call.\n\
        - The transcript, with its notes, is kept until it is deleted by hand.\n\
        To stay out, press **Opt out here** under this bot's other message. From then on Steno doesn't hear you. What you said \
        before that stays, unless you ask Anna to delete it."
    );
    assert!(text(None, None).contains("The sound is kept until"));
    assert!(text(Some(0), Some(1)).contains("The sound is deleted right after the call."));
    assert!(text(Some(0), Some(1)).contains("is deleted 1 day after the call."));
    // Sound never stays longer than the text that belongs to it.
    assert!(text(Some(30), Some(7)).contains("The sound is deleted 7 days after"));
    assert!(text(None, Some(7)).contains("The sound is deleted 7 days after"));
}

#[tokio::test(start_paused = true)]
async fn the_channel_reads_the_notice_before_anybody_is_heard() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let _recording = textile.record(Instant::now()).await;
    let calls = textile.state().calls.clone();
    let names: Vec<_> = calls.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names[..3], ["discord_voice_join", "create_message", "discord_voice_join"]);
    assert_eq!((&calls[0].1["receive"], &calls[2].1["receive"]), (&false.into(), &true.into()));
    let message = &calls[1].1;
    assert_eq!(message["path"]["channel_id"], String::from(PLACE.channel));
    assert_eq!(message["body"]["content"], notice().text());
    // A name in it can't call anybody.
    assert_eq!(message["body"]["allowed_mentions"]["parse"], serde_json::json!([]));
}

#[tokio::test(start_paused = true)]
async fn the_channel_reads_it_when_text_starts_going_to_a_cloud_model() {
    let textile = MadeUp::start().await;
    let _recording = textile.record(Instant::now()).await;
    let changed = Notice { cloud: Some("Anthropic".into()), ..notice() };
    textile.steno().tell(PLACE, &changed).await.unwrap();
    let calls = textile.state().calls.clone();
    let messages: Vec<_> = calls.iter().filter(|(name, _)| name == "create_message").map(|(_, call)| call).collect();
    assert_eq!(messages.len(), 2);
    let sentence = "\n- The transcript is sent to Anthropic to make notes.\nTo stay out";
    assert!(!messages[0]["body"]["content"].as_str().unwrap().contains("sent to"));
    assert!(messages[1]["body"]["content"].as_str().unwrap().contains(sentence));
    assert_eq!(messages[1]["path"]["channel_id"], PLACE.channel.to_string());
    // The bot goes on listening.
    assert_eq!(textile.state().bot_channel, Some(PLACE.channel));
}

#[tokio::test(start_paused = true)]
async fn a_bot_that_may_not_listen_leaves_and_says_why() {
    let textile = MadeUp::start().await;
    textile.state().refusal = Some("The bot couldn't post its notice.");
    let Err(error) = textile.steno().record(PLACE, &notice(), Instant::now()).await else { panic!("it may not") };
    assert!(matches!(error, Error::NotListening(_)));
    assert_eq!(error.to_string(), "The bot couldn't post its notice.");
    assert_eq!(textile.state().bot_channel, None);
}

/// Without that, lost and late sound would end up in the wrong place.
#[tokio::test(start_paused = true)]
async fn a_textile_that_cannot_say_when_sound_was_made_is_refused_before_the_notice() {
    let textile = MadeUp::start().await;
    textile.state().is_old = true;
    let Err(error) = textile.steno().record(PLACE, &notice(), Instant::now()).await else { panic!("it is too old") };
    assert!(matches!(error, Error::OldTextile));
    assert_eq!(textile.called(), ["discord_voice_join", "discord_voice_leave"]);
}

#[test]
fn errors_never_show_a_token() {
    let error = Error::Refused { status: Some(403), message: "Missing Permissions".into() };
    assert!(!format!("{error:?} {error}").contains(BOT_TOKEN));
}
