//! One recording of a voice channel, from the notice until the bot leaves.

use std::{collections::HashMap, sync::Arc};

use serde::Deserialize;
use steno_core::SAMPLE_RATE;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::{Duration, Instant, sleep, timeout},
};

use crate::{
    Error, Id, Person, Place, Sound, Textile,
    socket::{Closed, Message, Socket},
    timeline::Timeline,
    wait,
};

/// How long sound waits for the name of who said it.
const NAMING: Duration = Duration::from_secs(10);
/// How often to look where the bot is while nobody is there. Textile doesn't say so when it is moved then.
const LOOK: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum Event {
    /// Somebody is in the channel and can be heard. It comes before their first sound, and again when they come back.
    Joined(Person),
    /// They left, opted out, or the recording can't hear them any more. Textile doesn't say which of the first two. All
    /// their sound came before this, and nothing of them comes until they join again.
    Left(Id),
    Sound(Sound),
    /// The connection was lost, and what was said since this moment is missing. Everybody [left](Self::Left) before this.
    Lost {
        since: u64,
    },
    /// The connection is back.
    Back {
        at: u64,
    },
    /// The recording is over. This is the last event.
    Ended {
        end: End,
        /// Whether the bot has left the channel. When it hasn't, it hears nothing, but people still see it.
        has_left: bool,
    },
}

#[derive(Debug)]
pub enum End {
    /// Steno stopped it.
    Stopped,
    /// Somebody took the bot out of the channel. Don't bring it back without asking the owner.
    Removed,
    /// Somebody moved the bot. There is no notice in the new channel, so ask the owner before recording there.
    Moved(Place),
    /// Something else opened the sound of this server with the owner's login or their bot's token. The bot left at once, so
    /// that it can't listen along.
    TakenOver,
    Failed(Error),
}

/// A recording that goes on until it is stopped or dropped. Then the bot leaves the channel.
pub struct Recording {
    events: mpsc::UnboundedReceiver<Event>,
    stop: Option<oneshot::Sender<()>>,
}

impl Recording {
    pub(crate) fn start(textile: Arc<Textile>, place: Place, owner: Id, began: Instant, socket: Socket) -> Self {
        let (sender, events) = mpsc::unbounded_channel();
        let (stop, stopped) = oneshot::channel();
        let recorder = Recorder {
            textile,
            place,
            owner,
            began,
            events: sender,
            timeline: Timeline::default(),
            people: HashMap::new(),
            known: HashMap::new(),
            asking: JoinSet::new(),
            looking: JoinSet::new(),
        };
        tokio::spawn(recorder.run(socket, stopped));
        Self { events, stop: Some(stop) }
    }

    /// The next event, or `None` after [`Event::Ended`]. What the app doesn't take yet waits in memory.
    pub async fn next(&mut self) -> Option<Event> {
        self.events.recv().await
    }

    /// Stops listening. The last events still come.
    pub fn stop(&mut self) {
        self.stop = None;
    }
}

/// What Textile says about people.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Change {
    Join { user_id: Id },
    Leave { user_id: Id },
    Speaking { user_id: Id, speaking: bool },
}

/// Why listening stopped.
enum Stop {
    End(End),
    Closed(Closed),
}

struct Recorder {
    textile: Arc<Textile>,
    place: Place,
    owner: Id,
    began: Instant,
    events: mpsc::UnboundedSender<Event>,
    timeline: Timeline,
    /// Who is there. While their name isn't known, their sound waits here.
    people: HashMap<Id, Option<Vec<Sound>>>,
    /// Everybody whose name was found.
    known: HashMap<Id, Person>,
    asking: JoinSet<Person>,
    /// The last look at where the bot is. It runs beside the listening, because sound that is read late gets a late place.
    looking: JoinSet<Option<End>>,
}

impl Recorder {
    async fn run(mut self, mut socket: Socket, stopped: oneshot::Receiver<()>) {
        let end = tokio::select! {
            biased;
            _ = stopped => End::Stopped,
            end = self.record(&mut socket) => end,
        };
        let has_left = self.textile.leave(self.place.server).await.is_ok();
        self.lose();
        self.send(Event::Ended { end, has_left });
    }

    async fn record(&mut self, socket: &mut Socket) -> End {
        loop {
            let is_offline = match self.listen(socket).await {
                Stop::End(end) => return end,
                Stop::Closed(Some(1000)) => return End::Removed,
                Stop::Closed(Some(1008)) => return End::Failed(Error::SignIn),
                Stop::Closed(Some(4000)) => return End::TakenOver,
                // The bot itself went offline, so it isn't in the channel any more either.
                Stop::Closed(code) => code == Some(1001),
            };
            self.lose();
            self.send(Event::Lost { since: self.samples(socket.heard) });
            *socket = match self.reopen(is_offline).await {
                Ok(socket) => socket,
                Err(end) => return end,
            };
            self.send(Event::Back { at: self.samples(socket.heard) });
            // Nobody says so when the bot was moved meanwhile.
            self.look();
        }
    }

    async fn listen(&mut self, socket: &mut Socket) -> Stop {
        loop {
            tokio::select! {
                message = socket.next() => match message {
                    Err(code) => return Stop::Closed(code),
                    Ok(Message::Sound(packet)) => {
                        let sounds = self.timeline.hear(&packet, self.samples(Instant::now()));
                        self.send_sounds(sounds);
                    }
                    // Anything else is from a newer Textile.
                    Ok(Message::Text(text)) => if let Ok(change) = serde_json::from_str(&text) {
                        self.change(change);
                    }
                },
                Some(Ok(person)) = self.asking.join_next() => {
                    if person.name.is_some() {
                        self.known.insert(person.id, person.clone());
                    }
                    self.introduce(person);
                }
                Some(Ok(Some(end))) = self.looking.join_next() => return Stop::End(end),
                () = sleep(LOOK), if self.people.is_empty() => self.look(),
            }
        }
    }

    fn change(&mut self, change: Change) {
        match change {
            Change::Join { user_id } => {
                self.timeline.join(user_id);
                self.people.entry(user_id).or_insert_with(|| Some(Vec::new()));
                match self.known.get(&user_id) {
                    Some(person) => self.introduce(person.clone()),
                    None => {
                        self.asking.spawn(ask(self.textile.clone(), self.place.server, user_id, self.owner));
                    }
                }
            }
            Change::Leave { user_id } => {
                let is_anybody_left = self.timeline.leave(user_id);
                self.part(user_id);
                // Everybody seems to leave when somebody moves the bot.
                if !is_anybody_left {
                    self.look();
                }
            }
            Change::Speaking { user_id, speaking: false } => {
                let sounds = self.timeline.pause(user_id);
                self.send_sounds(sounds);
            }
            Change::Speaking { .. } => {}
        }
    }

    /// Looks whether the bot is still in the channel. An older look doesn't count any more.
    fn look(&mut self) {
        self.looking = JoinSet::new();
        self.looking.spawn(gone(self.textile.clone(), self.place));
    }

    /// Tries until it works, or until there is no point.
    async fn reopen(&mut self, is_offline: bool) -> Result<Socket, End> {
        let mut tries = 0;
        loop {
            wait(tries).await;
            tries += 1;
            // Steno's own notice is in the channel already.
            let socket = if is_offline {
                self.textile.enter(self.place, None).await
            } else {
                self.textile.listen(self.place.server).await
            };
            match socket {
                Ok(socket) => return Ok(socket),
                Err(Error::NotInChannel) if !is_offline => return Err(End::Removed),
                Err(error) if error.passes() => {}
                Err(error) => return Err(End::Failed(error)),
            }
        }
    }

    /// Says who somebody is, once, and gives the sound that waited for that.
    fn introduce(&mut self, person: Person) {
        let Some(waited) = self.people.get_mut(&person.id).and_then(Option::take) else { return };
        self.send(Event::Joined(person));
        self.send_sounds(waited);
    }

    fn part(&mut self, who: Id) {
        if self.people.get(&who).is_some_and(|waits| waits.as_ref().is_none_or(|waited| !waited.is_empty())) {
            // They spoke and left before Discord said who they are.
            self.introduce(Person { id: who, name: None, is_owner: who == self.owner, is_bot: false });
            self.send(Event::Left(who));
        }
        self.people.remove(&who);
    }

    /// Gives what still waited, and lets everybody leave.
    fn lose(&mut self) {
        self.looking = JoinSet::new();
        let rest = self.timeline.lose();
        self.send_sounds(rest);
        for who in self.people.keys().copied().collect::<Vec<_>>() {
            self.part(who);
        }
    }

    fn send_sounds(&mut self, sounds: Vec<Sound>) {
        for sound in sounds {
            match self.people.get_mut(&sound.who) {
                Some(Some(waiting)) => waiting.push(sound),
                _ => self.send(Event::Sound(sound)),
            }
        }
    }

    /// When the app dropped the recording, this ends by itself.
    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn samples(&self, at: Instant) -> u64 {
        let micros = at.saturating_duration_since(self.began).as_micros() as u64;
        micros * u64::from(SAMPLE_RATE) / 1_000_000
    }
}

/// Why the bot isn't in the channel any more. When that can't be asked, the recording goes on.
async fn gone(textile: Arc<Textile>, place: Place) -> Option<End> {
    match textile.bot_channel(place.server).await {
        Ok(None) => Some(End::Removed),
        Ok(Some(channel)) if channel != place.channel => Some(End::Moved(Place { channel, ..place })),
        _ => None,
    }
}

/// Asks Discord who somebody is. Their sound waits for the answer, so this gives up soon.
async fn ask(textile: Arc<Textile>, server: Id, id: Id, owner: Id) -> Person {
    let asking = async {
        let mut tries = 0;
        loop {
            if let Ok(person) = textile.person(server, id, owner).await {
                return person;
            }
            wait(tries).await;
            tries += 1;
        }
    };
    let nameless = Person { id, name: None, is_owner: id == owner, is_bot: false };
    timeout(NAMING, asking).await.unwrap_or(nameless)
}
