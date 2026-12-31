//! Lets the owner's agents read Calls and add documents to them. `steno-mcp` says what they can ask.
//!
//! While this is on, a thread listens at a Unix socket in Steno's own folder and answers one question at a time. It has a
//! low priority and its own connection to the store, so a Call never waits for an agent. Only a new document goes to the
//! Engine of Calls. Nothing listens while it is off.
mod reading;
#[cfg(test)]
mod tests;

use crate::{calls, engine::Log, state::Service};
use reading::Reading;
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc::Sender},
    thread,
    time::{Duration, Instant},
};
use steno_mcp::{Answer, KEY, LONGEST, OTHER_KEY, Question};
use steno_redact::Kind;
use steno_store::{CallId, Store};

/// Somebody who connects and then says nothing keeps the others waiting for this long.
const PATIENCE: Duration = Duration::from_secs(2);
/// It rests this many times as long as an answer took. So an agent that never stops asking gets a quarter of one core.
const REST: u32 = if cfg!(test) { 1 } else { 3 };

/// What the owner set, as far as agents need it.
#[derive(Clone, Default, PartialEq)]
pub struct Settings {
    /// Whoever has this gets an answer. `None` while the owner lets nobody in.
    pub key: Option<String>,
    pub hides: Vec<Kind>,
    pub countries: Vec<String>,
    /// Calls that the owner deleted, and that only Undo can still bring back.
    pub gone: Vec<CallId>,
}

pub struct Agents {
    store: Store,
    socket: PathBuf,
    calls: Sender<calls::Input>,
    log: Log,
    door: Option<Door>,
}

/// Open for as long as it is there.
struct Door {
    socket: PathBuf,
    inside: Arc<Inside>,
}

#[derive(Default)]
struct Inside(Mutex<Visit>);

#[derive(Default)]
struct Visit {
    /// `None` once the door is closed.
    settings: Option<Arc<Settings>>,
    /// Who gets an answer now.
    guest: Option<UnixStream>,
}

impl Agents {
    pub fn new(store: Store, socket: PathBuf, calls: Sender<calls::Input>, log: Log, settings: Settings) -> Self {
        let mut this = Self { store, socket, calls, log, door: None };
        this.set(settings);
        this
    }

    /// Takes over what the owner set. Whoever gets an answer right now under the old settings gets none.
    pub fn set(&mut self, settings: Settings) {
        if settings.key.is_none() {
            self.door = None;
        } else if let Some(door) = &self.door {
            door.inside.change(Some(settings));
        } else {
            let door = self.open(settings);
            self.door = door.inspect_err(|error| self.log.write(&format!("agents can't get in: {error}"))).ok();
        }
    }

    fn open(&self, settings: Settings) -> io::Result<Door> {
        let store = self.store.share().map_err(io::Error::other)?;
        // Only one Steno at a time gets here, so this is one that a crash left behind.
        let _ = fs::remove_file(&self.socket);
        let listener = UnixListener::bind(&self.socket)?;
        let inside = Arc::<Inside>::default();
        let door = Door { socket: self.socket.clone(), inside: inside.clone() };
        fs::set_permissions(&self.socket, fs::Permissions::from_mode(0o600))?;
        inside.change(Some(settings));
        let mut reading = Reading::new(store, self.calls.clone(), self.log.clone());
        thread::spawn(move || {
            // SAFETY: it only sets the priority of this thread.
            unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
            loop {
                // The second one is there to end the connection from another thread.
                let guest = listener.accept().and_then(|(guest, _)| Ok((guest.try_clone()?, guest)));
                let Ok((other, guest)) = guest else {
                    // Too many files are open.
                    thread::sleep(PATIENCE);
                    continue;
                };
                let Some(settings) = inside.welcome(other) else { return };
                let began = Instant::now();
                let is_still = {
                    let (inside, settings) = (inside.clone(), settings.clone());
                    move || inside.is_still(&settings)
                };
                let _ = answer(&guest, &settings, &mut reading, is_still);
                (inside.visit().guest, _) = (None, guest);
                thread::sleep((began.elapsed() * REST).min(PATIENCE));
            }
        });
        Ok(door)
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.inside.change(None);
        // The thread waits for somebody, and hears from this one that it is over.
        let _ = UnixStream::connect(&self.socket);
        let _ = fs::remove_file(&self.socket);
    }
}

impl Inside {
    fn visit(&self) -> MutexGuard<'_, Visit> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, settings: Option<Settings>) {
        let mut visit = self.visit();
        if visit.settings.as_deref() != settings.as_ref() {
            visit.settings = settings.map(Arc::new);
            visit.guest.take().into_iter().for_each(|guest| drop(guest.shutdown(std::net::Shutdown::Both)));
        }
    }

    /// From here on, [`change`](Self::change) can end the connection. `None` when the door is closed.
    fn welcome(&self, guest: UnixStream) -> Option<Arc<Settings>> {
        let mut visit = self.visit();
        visit.guest = Some(guest);
        visit.settings.clone()
    }

    fn is_still(&self, settings: &Arc<Settings>) -> bool {
        self.visit().settings.as_ref().is_some_and(|now| Arc::ptr_eq(now, settings))
    }
}

fn answer(
    mut guest: &UnixStream,
    settings: &Settings,
    reading: &mut Reading,
    is_still: impl Fn() -> bool + Clone + Send + 'static,
) -> io::Result<()> {
    let question: Question = serde_json::from_slice(&line(guest)?)?;
    let answer: Answer = if !settings.key.as_ref().is_some_and(|key| is_same(key, &question.key)) {
        Err(OTHER_KEY.into())
    } else {
        reading.answer(serde_json::from_value(question.ask)?, settings, is_still)
    };
    guest.set_write_timeout(Some(PATIENCE))?;
    guest.write_all(format!("{}\n", serde_json::to_string(&answer)?).as_bytes())
}

/// The first line that this guest sends, when it isn't too long and comes soon.
fn line(mut guest: &UnixStream) -> io::Result<Vec<u8>> {
    let by = Instant::now() + PATIENCE;
    let (mut line, mut piece) = (Vec::new(), [0; 1 << 14]);
    while !line.ends_with(b"\n") {
        let left = by.saturating_duration_since(Instant::now());
        if left.is_zero() || line.len() > LONGEST {
            return Err(io::ErrorKind::InvalidData.into());
        }
        guest.set_read_timeout(Some(left))?;
        match guest.read(&mut piece)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            count => line.extend(&piece[..count]),
        }
    }
    Ok(line)
}

/// Takes as long for every wrong key.
fn is_same(key: &str, other: &str) -> bool {
    key.len() == other.len() && key.bytes().zip(other.bytes()).fold(0, |all, (one, other)| all | (one ^ other)) == 0
}

/// What the owner runs once to give one of their agents this key. Claude Code keeps the old key unless it is removed first.
pub fn command(service: Service, key: &str) -> String {
    let program = crate::helper("steno-mcp").display().to_string().replace('\'', r"'\''");
    match service {
        Service::ClaudeCode => format!(
            "claude mcp remove -s user steno >/dev/null 2>&1; claude mcp add -s user steno -e {KEY}={key} -- '{program}'"
        ),
        Service::Codex => format!("codex mcp add steno --env {KEY}={key} -- '{program}'"),
        Service::Cloud => unreachable!("only an agent can come in"),
    }
}

/// A key that nobody can guess.
pub fn new_key() -> String {
    let mut bytes = [0_u8; 32];
    // SAFETY: it fills these bytes, and never fails.
    unsafe { libc::arc4random_buf(bytes.as_mut_ptr().cast(), bytes.len()) };
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
