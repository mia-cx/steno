//! Records a voice channel of a Discord server, with everybody's sound apart from the others', so it is certain who says
//! what. [Textile](https://github.com/mia-cx/textile) hosts the owner's bot and passes on what the bot hears.
//!
//! 1. [`SignIn`] signs the owner in at Textile in their browser, once, and gives a [`Login`] to keep.
//! 2. [`Textile`] finds servers and channels. [`Textile::commands`] hears `/steno join` and `/steno leave` from Discord.
//! 3. [`Textile::record`] tells the channel that it is recorded, and gives a [`Recording`] with one stream per person.
//!
//! Only voice channels of servers work. A bot can't join a direct message or a group call.
//!
//! Each person is a Source, with their [`Id`] as its key. That stays the same when they come back, when the connection is
//! lost, and when Steno starts again. Such a Source isn't steady: while somebody is quiet there is no sound, and that is no
//! event. People who opted out at Textile never appear here.
//!
//! Nothing here logs. An [`Error`] never holds a login or what somebody said, and the types that hold a login have no
//! `Debug`. Everything runs on the caller's Tokio runtime.

mod commands;
mod error;
mod notice;
mod recording;
mod sign_in;
mod socket;
mod textile;
mod timeline;

pub use commands::{Command, Commands};
pub use error::Error;
pub use notice::Notice;
pub use recording::{End, Event, Recording};
pub use sign_in::{Access, Login, SignIn};
pub use textile::{Channel, Person, Place, Server, Textile};
pub use timeline::Sound;

use serde::{Deserialize, Serialize};

/// What Discord calls a person, a server or a channel. It never changes, unlike their names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Id(pub u64);

/// Discord writes them as text, because JavaScript can't hold such large numbers.
impl TryFrom<String> for Id {
    type Error = std::num::ParseIntError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse().map(Self)
    }
}

impl From<Id> for String {
    fn from(id: Id) -> Self {
        id.to_string()
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// How long to wait before each new try, in seconds. The last one repeats.
const WAITS: [u64; 5] = [1, 2, 5, 10, 30];

/// Waits before try number `tries`, counted from 0.
async fn wait(tries: usize) {
    tokio::time::sleep(std::time::Duration::from_secs(WAITS[tries.min(WAITS.len() - 1)])).await;
}
