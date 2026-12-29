//! `/steno join` and `/steno leave`, which the bot in `apps/discord` hands to the owner's Steno.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;

use crate::{
    Channel, Error, Id, Textile,
    socket::{Closed, Message, Socket},
    wait,
};

/// The name that the bot knows Steno by.
const NAME: &str = "steno";

#[derive(Debug)]
pub enum Command {
    /// The owner wants the voice channel that they are in recorded. Discord can deliver it twice.
    Join(Channel),
    /// The owner wants the recording in this server to stop.
    Leave { server: Id },
    /// No more commands come.
    Ended(Error),
}

/// What the owner asks for in Discord, as long as this exists. A lost connection comes back by itself.
pub struct Commands(mpsc::Receiver<Command>);

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Said {
    Ended(String),
    #[serde(untagged)]
    Asked {
        id: String,
        event: Asked,
    },
}

#[derive(Deserialize)]
struct Asked {
    kind: String,
    #[serde(rename = "guildId")]
    server: Id,
    author: Author,
}

#[derive(Deserialize)]
struct Author {
    id: Id,
}

impl Commands {
    pub(crate) fn start(textile: Arc<Textile>) -> Self {
        let (commands, receiver) = mpsc::channel(8);
        tokio::spawn(async move {
            tokio::select! {
                _ = commands.closed() => {}
                error = run(&textile, &commands) => { let _ = commands.send(Command::Ended(error)).await; }
            }
        });
        Self(receiver)
    }

    /// The next command, or `None` after [`Command::Ended`].
    pub async fn next(&mut self) -> Option<Command> {
        self.0.recv().await
    }
}

async fn run(textile: &Textile, commands: &mpsc::Sender<Command>) -> Error {
    let mut tries = 0;
    loop {
        match textile.agent(NAME).await {
            Ok((mut socket, owner)) => {
                tries = 0;
                if let Ok(error) = listen(textile, &mut socket, owner, commands).await {
                    return error;
                }
            }
            Err(error) if !error.passes() => return error,
            Err(_) => {}
        }
        wait(tries).await;
        tries += 1;
    }
}

/// Goes on until the connection is lost, or until Textile ends it for good.
async fn listen(
    textile: &Textile,
    socket: &mut Socket,
    owner: Id,
    commands: &mpsc::Sender<Command>,
) -> Result<Error, Closed> {
    loop {
        let Message::Text(text) = socket.next().await? else { continue };
        let command = match serde_json::from_str(&text) {
            Ok(Said::Ended(why)) if why == "replaced" => return Ok(Error::Replaced),
            Ok(Said::Ended(_)) => return Ok(Error::SignIn),
            Ok(Said::Asked { id, event }) => {
                // Everybody in the server can type the command, so this is what keeps it the owner's.
                let command = if event.author.id == owner { understand(textile, event).await } else { None };
                socket.send(json!({ "id": id, "taken": command.is_some() }).to_string()).await?;
                command
            }
            // Something that a newer Textile says.
            Err(_) => None,
        };
        if let Some(command) = command {
            // Nobody listens any more, and then this ends by itself.
            let _ = commands.send(command).await;
        }
    }
}

async fn understand(textile: &Textile, Asked { kind, server, author }: Asked) -> Option<Command> {
    match kind.as_str() {
        "join" => textile.channel_of(server, author.id).await.ok().flatten().map(Command::Join),
        "leave" => Some(Command::Leave { server }),
        _ => None,
    }
}
