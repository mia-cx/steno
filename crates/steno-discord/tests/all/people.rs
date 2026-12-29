//! Who says what, and who is there.

use std::time::Duration;

use steno_discord::{Event, Person};
use tokio::time::Instant;

use crate::{
    textile::{ANNA, BEN, CAS, MadeUp, PLACE},
    voices::{Heard, SAMPLES, Speaker, decoded, is_even, speak_both, tone},
};

#[tokio::test(start_paused = true)]
async fn every_packet_goes_to_who_said_it() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    textile.arrive(BEN);
    let mut recording = textile.record(Instant::now()).await;
    let (high, low) = (tone(900.0, 100), tone(200.0, 100));
    let (mut anna, mut ben) = (Speaker::new(ANNA), Speaker::new(BEN));
    speak_both(&textile, (&mut anna, &high), (&mut ben, &low)).await;

    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(heard.sound(ANNA) == decoded(&high));
    assert!(heard.sound(BEN) == decoded(&low));
    for who in [ANNA, BEN] {
        assert!(is_even(&heard.starts(who), SAMPLES));
    }
    assert_eq!(heard.starts(ANNA)[0], heard.starts(BEN)[0]);
}

#[tokio::test(start_paused = true)]
async fn everybody_who_joins_has_a_name_and_only_one_is_the_owner() {
    let textile = MadeUp::start().await;
    let mut recording = textile.record(Instant::now()).await;
    let mut heard = Heard::default();
    for (who, name, is_owner, is_bot) in
        [(ANNA, "Anna B.", true, false), (BEN, "Ben", false, false), (CAS, "cas", false, true)]
    {
        textile.arrive(who);
        heard.until(&mut recording, |event| matches!(event, Event::Joined(_))).await;
        let Some(Event::Joined(person)) = heard.events.pop() else { unreachable!() };
        assert_eq!(person, Person { id: who, name: Some(name.into()), is_owner, is_bot });
    }
    // Who comes back is the same person, and nobody is looked up twice.
    textile.go(BEN);
    textile.arrive(BEN);
    heard.until(&mut recording, |event| matches!(event, Event::Joined(_))).await;
    assert!(matches!(&heard.events[..], [Event::Left(BEN), Event::Joined(Person { id: BEN, name: Some(_), .. })]));
    assert_eq!(textile.called().iter().filter(|call| *call == "get_guild_member").count(), 3);
    // The key of a Source.
    assert_eq!(BEN.to_string(), "456789012345678902");
}

#[tokio::test(start_paused = true)]
async fn sound_waits_for_a_name_but_not_for_long() {
    let textile = MadeUp::start().await;
    textile.state().is_nameless = true;
    textile.arrive(BEN);
    let began = Instant::now();
    let mut recording = textile.record(began).await;
    let packets = tone(200.0, 30);
    Speaker::new(BEN).speak(&textile, &packets).await;
    textile.pass(Duration::from_secs(12)).await;

    // The first thing about anybody is who they are.
    let first = recording.next().await;
    assert!(matches!(first, Some(Event::Joined(Person { id: BEN, name: None, is_owner: false, .. }))), "{first:?}");
    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(heard.sound(BEN) == decoded(&packets));
    assert!(heard.starts(BEN)[0] < 1600, "it is still where it was said");
}

#[tokio::test(start_paused = true)]
async fn somebody_who_joins_in_the_middle_of_a_sentence_is_heard_from_there() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    let (high, low) = (tone(900.0, 100), tone(200.0, 100));
    let (mut anna, mut ben) = (Speaker::new(ANNA), Speaker::new(BEN));
    speak_both(&textile, (&mut anna, &high[..40]), (&mut ben, &low[..40])).await;
    textile.arrive(BEN);
    speak_both(&textile, (&mut anna, &high[40..]), (&mut ben, &low[40..])).await;

    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    // It costs the others nothing.
    assert!(heard.sound(ANNA) == decoded(&high));
    assert!(is_even(&heard.starts(ANNA), SAMPLES));
    assert!(heard.sound(BEN) == decoded(&low[40..]));
    assert_eq!(heard.starts(BEN)[0], heard.starts(ANNA)[40]);
}

#[tokio::test(start_paused = true)]
async fn somebody_who_opts_out_is_not_heard_until_they_undo_it() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    textile.arrive(BEN);
    let mut recording = textile.record(Instant::now()).await;
    let packets = tone(200.0, 90);
    let mut ben = Speaker::new(BEN);
    ben.speak(&textile, &packets[..30]).await;
    textile.opt_out(BEN, true);
    ben.speak(&textile, &packets[30..60]).await;
    textile.opt_out(BEN, false);
    ben.speak(&textile, &packets[60..]).await;

    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    let sound = [decoded(&packets[..30]), decoded(&packets[60..])].concat();
    assert!(heard.sound(BEN) == sound);
    // What came after it is in its own place, and not right after what came before.
    let starts = heard.starts(BEN);
    assert_eq!(starts[30] - starts[29], 31 * SAMPLES);
    let is_ben = |event: &&Event| matches!(event, Event::Joined(Person { id: BEN, .. }) | Event::Left(BEN));
    let changes: Vec<_> = heard.events.iter().filter(is_ben).collect();
    // The last one is the end of the recording.
    assert!(matches!(changes[..], [Event::Joined(_), Event::Left(_), Event::Joined(_), Event::Left(_)]));
}

/// Textile drops them first. This is what stands when it doesn't.
#[tokio::test(start_paused = true)]
async fn packets_of_somebody_who_is_not_there_are_dropped() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    let packets = tone(200.0, 10);
    let mut anna = Speaker::new(ANNA);
    anna.speak(&textile, &packets[..5]).await;
    // Only the event of an opt-out, while the sound goes on.
    let gone = serde_json::json!({ "type": "leave", "user_id": ANNA }).to_string();
    textile.say(gone);
    textile.reach().await;
    anna.speak(&textile, &packets[5..]).await;

    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(heard.sound(ANNA) == decoded(&packets[..5]));
    assert_eq!(textile.state().bot_channel, None, "the bot left {PLACE:?}");
}
