//! `/steno join` and `/steno leave` from Discord.

use std::time::Duration;

use serde_json::json;
use steno_discord::{Command, Error};

use crate::textile::{ANNA, BEN, MadeUp, PLACE, SERVER};

fn asks(id: &str, kind: &str, who: steno_discord::Id) -> serde_json::Value {
    json!({ "id": id, "event": { "kind": kind, "guildId": SERVER, "author": { "id": who } } })
}

#[tokio::test(start_paused = true)]
async fn only_the_owner_can_ask() {
    let textile = MadeUp::start().await;
    textile.state().places.extend([(ANNA, PLACE.channel), (BEN, PLACE.channel)]);
    let mut commands = textile.steno().commands();
    textile.wait_until(|state| state.agent.is_some()).await;

    textile.tell_agent(asks("1", "join", BEN));
    textile.tell_agent(asks("2", "leave", BEN));
    textile.tell_agent(asks("3", "dance", ANNA));
    textile.tell_agent(asks("4", "join", ANNA));
    let Some(Command::Join(channel)) = commands.next().await else { panic!("Anna may") };
    assert_eq!((channel.place, channel.name.as_str()), (PLACE, "Reading room"));
    textile.tell_agent(asks("5", "leave", ANNA));
    assert!(matches!(commands.next().await, Some(Command::Leave { server: SERVER })));
    textile.wait_until(|state| state.answers.len() == 5).await;
    let taken = ["1", "2", "3", "4", "5"].map(|id| json!({ "id": id, "taken": (id >= "4") }));
    assert_eq!(textile.state().answers, taken);
}

#[tokio::test(start_paused = true)]
async fn an_owner_who_is_in_no_voice_channel_is_told_so() {
    let textile = MadeUp::start().await;
    let _commands = textile.steno().commands();
    textile.wait_until(|state| state.agent.is_some()).await;
    textile.tell_agent(asks("1", "join", ANNA));
    textile.wait_until(|state| !state.answers.is_empty()).await;
    assert_eq!(textile.state().answers, [json!({ "id": "1", "taken": false })]);
}

#[tokio::test(start_paused = true)]
async fn commands_come_back_after_a_lost_connection() {
    let textile = MadeUp::start().await;
    let mut commands = textile.steno().commands();
    textile.wait_until(|state| state.agent.is_some()).await;
    textile.pull_cable();
    textile.state().agent = None;
    textile.pass(Duration::from_secs(60)).await;
    textile.plug_in();
    textile.pass(Duration::from_secs(40)).await;
    textile.tell_agent(asks("1", "leave", ANNA));
    assert!(matches!(commands.next().await, Some(Command::Leave { .. })));
}

#[tokio::test(start_paused = true)]
async fn a_second_steno_replaces_the_first() {
    let textile = MadeUp::start().await;
    let mut commands = textile.steno().commands();
    textile.wait_until(|state| state.agent.is_some()).await;
    textile.tell_agent(json!({ "ended": "replaced" }));
    assert!(matches!(commands.next().await, Some(Command::Ended(Error::Replaced))));
    assert!(commands.next().await.is_none());
}
