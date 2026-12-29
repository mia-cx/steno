//! Lost packets, lost connections, and a bot that somebody moves or removes.

use std::time::Duration;

use steno_discord::{End, Error, Event, Person, Place};
use tokio::time::Instant;

use crate::{
    textile::{ANNA, BEN, ELSEWHERE, MadeUp, PLACE},
    voices::{Heard, PACKET, SAMPLES, SILENCE, Speaker, decoded, is_even, speak_both, tone},
};

/// How far apart two people may be: 50 ms.
pub const CLOSE: u64 = 800;

#[tokio::test(start_paused = true)]
async fn swapped_packets_are_put_back() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    let packets = tone(300.0, 40);
    let mut anna = Speaker::new(ANNA);
    let counted: Vec<_> = packets.iter().map(|opus| (anna.count(), opus)).collect();
    // One comes after its neighbour, one comes three places late, and one comes twice.
    let mut arrivals: Vec<Vec<usize>> = (0..packets.len()).map(|packet| vec![packet]).collect();
    for (packet, place) in [(10, 11), (20, 23)] {
        arrivals[packet].clear();
        arrivals[place].push(packet);
    }
    arrivals[31].push(30);
    for arrived in arrivals {
        for ((number, moment), opus) in arrived.into_iter().map(|packet| counted[packet]) {
            textile.pass_on(ANNA, number, moment, anna.stream, opus);
        }
        textile.pass(PACKET).await;
    }

    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(heard.sound(ANNA) == decoded(&packets));
    assert!(is_even(&heard.starts(ANNA), SAMPLES));
}

#[tokio::test(start_paused = true)]
async fn a_lost_packet_leaves_a_gap_in_its_own_place() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    let mut packets = tone(300.0, 40);
    let mut anna = Speaker::new(ANNA);
    anna.speak(&textile, &packets[..20]).await;
    anna.count();
    textile.pass(PACKET).await;
    anna.speak(&textile, &packets[21..38]).await;
    anna.count();
    textile.pass(PACKET).await;
    anna.speak(&textile, &packets[39..]).await;
    // The last one waits for the one that is missing, until Discord says that Anna is done.
    textile.say_speaking(ANNA, false);
    textile.pass(PACKET).await;

    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    packets.remove(38);
    packets.remove(20);
    assert!(heard.sound(ANNA) == decoded(&packets));
    let starts = heard.starts(ANNA);
    let gaps: Vec<_> = (1..starts.len()).filter(|at| starts[*at] - starts[at - 1] != SAMPLES).collect();
    assert_eq!(gaps, [20, 37]);
    assert_eq!(starts[37] - starts[0], 39 * SAMPLES);
}

#[tokio::test(start_paused = true)]
async fn five_seconds_without_network_lose_nothing() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    let packets = tone(300.0, 500);
    let mut anna = Speaker::new(ANNA);
    anna.speak(&textile, &packets[..100]).await;
    textile.pull_cable();
    anna.speak(&textile, &packets[100..350]).await;
    textile.plug_in();
    anna.speak(&textile, &packets[350..]).await;

    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(heard.sound(ANNA) == decoded(&packets));
    // What came in one burst is spread out again.
    assert!(is_even(&heard.starts(ANNA), SAMPLES));
    assert!(!heard.events.iter().any(|event| matches!(event, Event::Lost { .. })));
}

#[tokio::test(start_paused = true)]
async fn a_minute_without_network_leaves_one_marked_gap() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    textile.arrive(BEN);
    let began = Instant::now();
    let mut recording = textile.record(began).await;
    let samples = |at: Instant| at.duration_since(began).as_millis() as u64 * 16;
    let packets = tone(300.0, 100);
    let (mut anna, mut ben) = (Speaker::new(ANNA), Speaker::new(BEN));
    anna.speak(&textile, &packets).await;
    let pulled = samples(Instant::now());
    textile.pull_cable();
    textile.pass(Duration::from_secs(60)).await;
    textile.plug_in();
    textile.pass(Duration::from_secs(40)).await;
    let mut heard = Heard::default();
    heard.until(&mut recording, |event| matches!(event, Event::Back { .. })).await;
    let Some(Event::Back { at: back }) = heard.events.pop() else { unreachable!() };
    let Some(Event::Lost { since }) = heard.events.pop() else { panic!("the gap is marked") };
    // For the app they left, so that it doesn't wait for their sound.
    let left = heard.events.iter().filter(|event| matches!(event, Event::Left(_))).count();
    assert_eq!(left, 2);
    assert!(since.abs_diff(pulled) <= CLOSE, "lost since {since}, pulled at {pulled}");
    assert!(back > pulled + 60 * 16_000);
    textile.pass(PACKET).await;

    // Both go on as themselves, each in the right place.
    let spoke = samples(Instant::now());
    anna.wait(Instant::now().duration_since(began));
    speak_both(&textile, (&mut anna, &packets), (&mut ben, &packets)).await;
    recording.stop();
    heard.rest(&mut recording).await;
    assert!(heard.sound(ANNA) == [decoded(&packets), decoded(&packets)].concat());
    assert!(heard.starts(ANNA)[100].abs_diff(spoke) <= CLOSE);
    assert!(heard.starts(BEN)[0].abs_diff(spoke) <= CLOSE);
    // Nobody reads the notice twice, and nobody is looked up twice.
    let called = textile.called();
    assert_eq!(called.iter().filter(|call| *call == "create_message").count(), 1);
    assert_eq!(called.iter().filter(|call| *call == "get_guild_member").count(), 2);
}

/// The first words can be late when somebody's connection starts slowly.
#[tokio::test(start_paused = true)]
async fn who_starts_late_catches_up_without_losing_a_word() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    textile.arrive(BEN);
    let mut recording = textile.record(Instant::now()).await;
    let packets = tone(300.0, 200);
    let (mut anna, mut ben) = (Speaker::new(ANNA), Speaker::new(BEN));
    for (place, opus) in packets.iter().enumerate() {
        let (number, moment) = ben.count();
        textile.pass_on(BEN, number, moment, ben.stream, opus);
        // Hers arrive 200 ms late at first, and the ones after that come faster until she is on time.
        let due = if place < 10 { 0 } else { (place - 10) * 2 + 1 };
        while place >= 10 && usize::from(anna.number.wrapping_sub(u16::MAX - 2)) <= due.min(place) {
            let packet = &packets[usize::from(anna.number.wrapping_sub(u16::MAX - 2))];
            let (number, moment) = anna.count();
            textile.pass_on(ANNA, number, moment, anna.stream, packet);
        }
        textile.pass(PACKET).await;
    }

    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    let (anna, ben) = (heard.starts(ANNA), heard.starts(BEN));
    assert!(anna[0] - ben[0] > 2 * CLOSE, "she starts late");
    assert_eq!(anna.len(), packets.len());
    assert!(anna[120..].iter().zip(&ben[120..]).all(|(anna, ben)| anna.abs_diff(*ben) <= CLOSE));
    // At most a tenth of each packet went.
    assert!(heard.sounds[&ANNA].iter().all(|(_, samples)| samples.len() as u64 >= SAMPLES * 9 / 10));
}

/// It isn't known whether Discord's count goes on while somebody is silent.
#[tokio::test(start_paused = true)]
async fn a_count_that_stands_still_in_a_silence_is_noticed() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    textile.arrive(BEN);
    let mut recording = textile.record(Instant::now()).await;
    let mut sentence = tone(300.0, 50);
    sentence.extend(vec![SILENCE.to_vec(); 5]);
    let (mut anna, mut ben) = (Speaker::new(ANNA), Speaker::new(BEN));
    for silence in [1, 3, 40, 2].map(Duration::from_secs) {
        speak_both(&textile, (&mut anna, &sentence), (&mut ben, &sentence)).await;
        textile.pass(silence).await;
        ben.wait(silence);
    }

    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    let (anna, ben) = (heard.starts(ANNA), heard.starts(BEN));
    assert_eq!(anna.len(), 4 * sentence.len());
    assert!(anna.iter().zip(&ben).all(|(anna, ben)| anna.abs_diff(*ben) <= CLOSE));
}

#[tokio::test(start_paused = true)]
async fn a_moved_bot_stops_recording() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    let packets = tone(300.0, 20);
    let mut anna = Speaker::new(ANNA);
    anna.speak(&textile, &packets[..10]).await;
    textile.move_bot(Some(ELSEWHERE));
    anna.speak(&textile, &packets[10..]).await;

    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    let there = Place { channel: ELSEWHERE, ..PLACE };
    let Some(Event::Ended { end: End::Moved(place), has_left: true }) = heard.events.last() else {
        panic!("{:?}", heard.events)
    };
    assert_eq!(*place, there);
    assert!(heard.sound(ANNA) == decoded(&packets[..10]));
    assert_eq!(textile.state().bot_channel, None);
}

#[tokio::test(start_paused = true)]
async fn a_bot_that_was_moved_while_the_network_was_gone_stops_too() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    textile.pull_cable();
    textile.pass(Duration::from_secs(60)).await;
    textile.move_bot(Some(ELSEWHERE));
    textile.plug_in();
    textile.pass(Duration::from_secs(40)).await;
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(matches!(heard.events.last(), Some(Event::Ended { end: End::Moved(_), .. })));
}

/// Then nobody leaves, so Textile says nothing.
#[tokio::test(start_paused = true)]
async fn a_bot_that_was_moved_out_of_an_empty_channel_stops_too() {
    let textile = MadeUp::start().await;
    let mut recording = textile.record(Instant::now()).await;
    textile.move_bot(Some(ELSEWHERE));
    textile.pass(Duration::from_secs(40)).await;
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(matches!(heard.events[..], [Event::Ended { end: End::Moved(_), .. }]));
}

#[tokio::test(start_paused = true)]
async fn a_move_is_noticed_later_when_discord_did_not_answer_at_first() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    let mut heard = Heard::default();
    heard.until(&mut recording, |event| matches!(event, Event::Joined(_))).await;
    textile.state().broken = Some(503);
    textile.move_bot(Some(ELSEWHERE));
    heard.until(&mut recording, |event| matches!(event, Event::Left(ANNA))).await;
    textile.wait_until(|state| state.refused > 0).await;
    textile.state().broken = None;
    textile.pass(Duration::from_secs(40)).await;
    heard.rest(&mut recording).await;
    assert!(matches!(heard.events.last(), Some(Event::Ended { end: End::Moved(_), .. })));
}

#[tokio::test(start_paused = true)]
async fn looking_where_the_bot_is_holds_up_no_sound() {
    let textile = MadeUp::start().await;
    let began = Instant::now();
    let mut recording = textile.record(began).await;
    textile.state().is_slow = true;
    textile.pass(Duration::from_secs(35)).await;
    textile.arrive(BEN);
    let spoke = began.elapsed().as_millis() as u64 * 16;
    let packets = tone(300.0, 50);
    Speaker::new(BEN).speak(&textile, &packets).await;
    textile.state().is_slow = false;

    recording.stop();
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(heard.sound(BEN) == decoded(&packets));
    assert!(heard.starts(BEN)[0].abs_diff(spoke) <= CLOSE);
    assert!(!heard.events.iter().any(|event| matches!(event, Event::Lost { .. })));
}

#[tokio::test(start_paused = true)]
async fn an_empty_channel_is_still_recorded() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    textile.go(ANNA);
    textile.pass(Duration::from_secs(600)).await;
    textile.arrive(BEN);
    let mut heard = Heard::default();
    heard.until(&mut recording, |event| matches!(event, Event::Joined(Person { id: BEN, .. }))).await;
}

#[tokio::test(start_paused = true)]
async fn a_bot_that_was_removed_does_not_come_back() {
    let textile = MadeUp::start().await;
    let mut recording = textile.record(Instant::now()).await;
    let joins = textile.called().len();
    textile.close_sound(1000);
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(matches!(heard.events[..], [Event::Ended { end: End::Removed, .. }]));
    assert_eq!(textile.called()[joins..], ["discord_voice_leave"]);
}

#[tokio::test(start_paused = true)]
async fn the_bot_comes_back_after_textile_restarts() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    let joins = textile.called().len();
    textile.close_sound(1001);
    textile.state().broken = Some(503);
    textile.pass(Duration::from_secs(8)).await;
    textile.state().broken = None;
    textile.pass(Duration::from_secs(12)).await;
    let mut heard = Heard::default();
    heard.until(&mut recording, |event| matches!(event, Event::Back { .. })).await;
    heard.until(&mut recording, |event| matches!(event, Event::Joined(Person { id: ANNA, .. }))).await;
    // Names may still be looked up, but there is no second notice.
    let mut calls = textile.called().split_off(joins);
    calls.retain(|call| call != "get_guild_member" && call != "get_self_voice_state");
    assert_eq!(calls, ["discord_voice_join", "discord_voice_join"]);
}

/// Textile gives the sound to whoever asked last. Then the bot leaves, so that they hear nothing either.
#[tokio::test(start_paused = true)]
async fn nobody_else_can_listen_along() {
    let textile = MadeUp::start().await;
    textile.arrive(ANNA);
    let mut recording = textile.record(Instant::now()).await;
    let _other = textile.listen_along().await;
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(matches!(heard.events.last(), Some(Event::Ended { end: End::TakenOver, has_left: true })));
    assert_eq!(textile.state().bot_channel, None);
}

#[tokio::test(start_paused = true)]
async fn a_revoked_sign_in_ends_it() {
    let textile = MadeUp::start().await;
    let mut recording = textile.record(Instant::now()).await;
    textile.close_sound(1008);
    let mut heard = Heard::default();
    heard.rest(&mut recording).await;
    assert!(matches!(heard.events[..], [Event::Ended { end: End::Failed(Error::SignIn), .. }]));
}

#[tokio::test(start_paused = true)]
async fn dropping_the_recording_takes_the_bot_out() {
    let textile = MadeUp::start().await;
    let recording = textile.record(Instant::now()).await;
    drop(recording);
    textile.wait_until(|state| state.bot_channel.is_none()).await;
}
