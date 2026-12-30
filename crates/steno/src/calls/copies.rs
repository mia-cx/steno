//! Every Call as a Markdown file and every whiteboard as a canvas file, in a folder of the owner's.
//!
//! These are copies of what the store has. The owner can change a whiteboard there too, so its file is read before it is
//! written, and now and then while its Call is open. The folder can be on a full disk or on a server that doesn't answer, so every
//! folder has a thread and a connection of its own, and nobody waits for them.
use super::Input;
use crate::engine::Log;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc::Sender},
    thread,
    time::Duration,
};
use steno_notes::Whiteboard;
use steno_store::{CallId, Error, Exchange, Store};

/// How often it looks whether somebody changed a whiteboard.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 1_000 });
/// What the folder refused is tried again after this long.
const RETRY: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5_000 });

/// Writes to one folder at a time. The thread of the last one ends as soon as its folder lets it.
pub struct Copies {
    log: Log,
    inbox: Sender<Input>,
    folder: Mutex<Option<Arc<Folder>>>,
}

struct Folder {
    path: PathBuf,
    wanted: Mutex<Wanted>,
    changed: Condvar,
}

#[derive(Default)]
struct Wanted {
    /// Calls that changed since their file was written, the oldest change first.
    calls: Vec<CallId>,
    /// The one whose file is written now, for as long as somebody wants it.
    writing: Option<CallId>,
    /// By Call and name.
    boards: HashMap<(CallId, String), Board>,
    is_over: bool,
}

struct Board {
    text: String,
    /// The file doesn't have that yet.
    is_new: bool,
    /// Somebody changed the file, and the board doesn't have that yet.
    is_behind: bool,
}

impl Folder {
    fn wanted(&self) -> MutexGuard<'_, Wanted> {
        self.wanted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Wanted)) {
        change(&mut self.wanted());
        self.changed.notify_all();
    }
}

impl Copies {
    pub fn new(log: Log, inbox: Sender<Input>) -> Self {
        Self { log, inbox, folder: Mutex::default() }
    }

    fn folder(&self) -> MutexGuard<'_, Option<Arc<Folder>>> {
        self.folder.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What still waits belongs to the old folder, so it goes away.
    pub fn use_folder(&self, store: &Store, path: Option<PathBuf>) {
        let new = path.and_then(|path| {
            let folder = Arc::new(Folder { path, wanted: Mutex::default(), changed: Condvar::new() });
            let (log, inbox, for_thread) = (self.log.clone(), self.inbox.clone(), folder.clone());
            match store.share() {
                Ok(store) => drop(thread::spawn(move || write(&store, &log, &inbox, &for_thread))),
                Err(error) => {
                    log.write(&format!("no files of Calls are written: {error}"));
                    return None;
                }
            }
            Some(folder)
        });
        if let Some(old) = std::mem::replace(&mut *self.folder(), new) {
            old.change(|wanted| *wanted = Wanted { is_over: true, ..Wanted::default() });
        }
    }

    pub fn add(&self, call: CallId) {
        if let Some(folder) = &*self.folder() {
            folder.change(|wanted| {
                if !wanted.calls.contains(&call) {
                    wanted.calls.push(call);
                }
            });
        }
    }

    /// This is on the whiteboard now. Changes in its file come as [`Input::BoardFile`] until [`close`](Self::close).
    pub fn add_board(&self, call: CallId, name: &str, text: &str) {
        if let Some(folder) = &*self.folder() {
            let board = Board { text: text.into(), is_new: true, is_behind: false };
            folder.change(|wanted| drop(wanted.boards.insert((call, name.into()), board)));
        }
    }

    /// Nobody looks at this Call any more. What isn't written yet still is.
    pub fn close(&self, call: CallId) {
        if let Some(folder) = &*self.folder() {
            folder.change(|wanted| wanted.boards.retain(|(other, _), board| *other != call || board.is_new));
        }
    }

    pub fn forget(&self, call: CallId) {
        if let Some(folder) = &*self.folder() {
            folder.change(|wanted| {
                wanted.calls.retain(|other| *other != call);
                wanted.writing.take_if(|writing| *writing == call);
                wanted.boards.retain(|(other, _), _| *other != call);
            });
        }
    }

    /// Lets the last ones land when the owner quits right after a change, but not for longer than this.
    pub fn finish(&self, most: Duration) {
        let is_busy = |wanted: &mut Wanted| {
            let has_board = wanted.boards.values().any(|board| board.is_new);
            wanted.writing.is_some() || !wanted.calls.is_empty() || has_board
        };
        if let Some(folder) = &*self.folder() {
            drop(folder.changed.wait_timeout_while(folder.wanted(), most, is_busy));
        }
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        if let Some(folder) = self.folder().take() {
            folder.change(|wanted| wanted.is_over = true);
        }
    }
}

fn write(store: &Store, log: &Log, inbox: &Sender<Input>, folder: &Folder) {
    let mut has_failed = false;
    loop {
        let (wanted, time) = match folder.wanted() {
            // Not at once again.
            wanted if has_failed => (wanted, RETRY),
            wanted if wanted.boards.is_empty() => (wanted, Duration::from_hours(1)),
            wanted => (wanted, LOOK),
        };
        let has_new = |wanted: &Wanted| !wanted.calls.is_empty() || wanted.boards.values().any(|board| board.is_new);
        let is_idle = |wanted: &mut Wanted| !wanted.is_over && (has_failed || !has_new(wanted));
        let waited = folder.changed.wait_timeout_while(wanted, time, is_idle);
        let mut wanted = waited.unwrap_or_else(PoisonError::into_inner).0;
        if wanted.is_over {
            return;
        }
        let call = (!wanted.calls.is_empty()).then(|| wanted.calls.remove(0));
        wanted.writing = call;
        drop(wanted);
        let result = match call {
            Some(call) => write_call(store, folder, call),
            None => write_boards(store, inbox, folder),
        };
        if let Err(error) = &result
            && !has_failed
        {
            log.write(&format!("the file of a Call isn't written: {error}"));
        }
        has_failed = result.is_err();
    }
}

fn write_call(store: &Store, folder: &Folder, call: CallId) -> steno_store::Result<()> {
    let result = store.write_markdown(call, &folder.path, || folder.wanted().writing == Some(call));
    let can_work_later = matches!(result, Err(Error::DiskFull | Error::Database(_)));
    folder.change(|wanted| {
        // Nobody wants it any more when the Call was deleted or the folder is another one.
        if wanted.writing.take().is_some() && can_work_later && !wanted.calls.contains(&call) {
            wanted.calls.push(call);
        }
    });
    result.map(drop)
}

/// Looks at the file of every whiteboard. What somebody changed there goes to the board first, and only then comes the
/// next version of the file.
fn write_boards(store: &Store, inbox: &Sender<Input>, folder: &Folder) -> steno_store::Result<()> {
    let boards: Vec<_> = {
        let wanted = folder.wanted();
        let boards = wanted.boards.iter().filter(|(_, board)| !board.is_behind);
        boards.map(|(key, board)| (key.clone(), board.text.clone())).collect()
    };
    let mut result = Ok(());
    for (key, text) in boards {
        let is_wanted = || folder.wanted().boards.get(&key).is_some_and(|board| board.text == text);
        let exchange = store.exchange_board(key.0, &key.1, Some(&text), &folder.path, is_board, is_wanted);
        folder.change(|wanted| {
            let Some(board) = wanted.boards.get_mut(&key).filter(|board| board.text == text) else { return };
            // What can't work now is only tried again when it can work later.
            board.is_new &= matches!(
                exchange,
                Ok(Exchange::Unreadable | Exchange::Unwanted) | Err(Error::DiskFull | Error::Database(_))
            );
            if let Ok(Exchange::Changed { before, now }) = &exchange {
                board.is_behind = true;
                let (call, name) = key.clone();
                let _ = inbox.send(Input::BoardFile { call, name, before: before.clone(), now: now.clone() });
            }
        });
        result = result.and(exchange.map(drop));
    }
    result
}

/// Whether this is a whole canvas. A program that is just writing it can have left half of it, or nothing.
fn is_board(text: &str) -> bool {
    !text.trim().is_empty() && Whiteboard::new("").edit(text, str::to_owned).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::made_up::Keys;
    use core::prelude::v1::test;
    use std::{ffi::CString, fs, path::Path, time::Instant};

    /// A file that keeps whoever reads it waiting, as a server that doesn't answer.
    fn hang(path: &Path) {
        let path = CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: a name that ends with a zero, for a file in a folder of this test.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    }

    /// A store with a Call, two folders, and a first copy of that Call that hangs in the first one.
    fn hanging() -> (tempfile::TempDir, Store, CallId, Copies, [PathBuf; 2], PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("store"), &Keys::new(folder.path().join("keys"))).unwrap();
        let call = store.start_call("Plan", std::time::SystemTime::now()).unwrap();
        let folders = ["one", "two"].map(|name| folder.path().join(name));
        folders.iter().for_each(|folder| fs::create_dir(folder).unwrap());
        let file = store.write_markdown(call, &folders[0], || true).unwrap().unwrap();
        fs::remove_file(&file).unwrap();
        hang(&file);
        let copies = Copies::new(Log::to(folder.path().join("steno.log")), std::sync::mpsc::channel().0);
        copies.use_folder(&store, Some(folders[0].clone()));
        copies.add(call);
        thread::sleep(Duration::from_millis(100));
        (folder, store, call, copies, folders, file)
    }

    fn files(folder: &Path) -> usize {
        fs::read_dir(folder).unwrap().count()
    }

    #[test]
    fn a_folder_that_hangs_doesnt_hold_up_the_next_one() {
        let (_folder, store, call, copies, [_, next], _) = hanging();
        copies.use_folder(&store, Some(next.clone()));
        copies.add(call);
        let began = Instant::now();
        while files(&next) == 0 {
            assert!(began.elapsed() < Duration::from_secs(5), "it waits for the old folder");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_call_that_is_deleted_during_its_copy_gets_no_file() {
        let (_folder, _store, call, copies, [first, _], file) = hanging();
        copies.forget(call);
        // Now the folder answers. This is somebody else's file, so the copy would go beside it. It looks at the name from
        // the last time and at the one from now.
        for _ in 0..2 {
            fs::write(&file, "mine").unwrap();
        }
        thread::sleep(Duration::from_millis(300));
        assert_eq!(files(&first), 1);
    }
}
