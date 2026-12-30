//! Every Call as a Markdown file, in a folder of the owner's.
//!
//! These are copies of what the store has. The folder can be on a full disk or on a server that doesn't answer, so they have
//! a thread and a connection of their own, and nobody waits for them.
use crate::engine::Log;
use std::{
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};
use steno_store::{CallId, Error, Store};

/// What the folder refused is tried again after this long.
const RETRY: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5_000 });

/// The thread ends with this, unless the folder keeps it.
pub struct Copies(Arc<Shared>);

#[derive(Default)]
struct Shared {
    wanted: Mutex<Wanted>,
    changed: Condvar,
}

#[derive(Default)]
struct Wanted {
    folder: Option<PathBuf>,
    /// Calls that changed since their file was written, the oldest change first.
    calls: Vec<CallId>,
    is_writing: bool,
    is_over: bool,
}

impl Shared {
    fn wanted(&self) -> MutexGuard<'_, Wanted> {
        self.wanted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Wanted)) {
        change(&mut self.wanted());
        self.changed.notify_all();
    }
}

impl Copies {
    pub fn new(store: &Store, log: Log) -> Self {
        let shared = Arc::<Shared>::default();
        let this = Self(shared.clone());
        match store.share() {
            Ok(store) => drop(thread::spawn(move || write(&store, &log, &shared))),
            Err(error) => log.write(&format!("no files of Calls are written: {error}")),
        }
        this
    }

    /// What still waits belongs to the old folder, so it goes away.
    pub fn use_folder(&self, folder: Option<PathBuf>) {
        self.0.change(|wanted| {
            if wanted.folder != folder {
                (wanted.folder, wanted.calls) = (folder, Vec::new());
            }
        });
    }

    pub fn add(&self, call: CallId) {
        self.0.change(|wanted| {
            if wanted.folder.is_some() && !wanted.calls.contains(&call) {
                wanted.calls.push(call);
            }
        });
    }

    pub fn forget(&self, call: CallId) {
        self.0.change(|wanted| wanted.calls.retain(|other| *other != call));
    }

    /// Lets the last ones land when the owner quits right after a change, but not for longer than this.
    pub fn finish(&self, most: Duration) {
        let is_busy = |wanted: &mut Wanted| wanted.is_writing || !wanted.calls.is_empty();
        drop(self.0.changed.wait_timeout_while(self.0.wanted(), most, is_busy));
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        self.0.change(|wanted| wanted.is_over = true);
    }
}

fn write(store: &Store, log: &Log, shared: &Shared) {
    let mut has_failed = false;
    loop {
        let mut wanted = shared.wanted();
        if has_failed {
            // Not at once again.
            let waits = |wanted: &mut Wanted| !wanted.is_over && !wanted.calls.is_empty();
            let waited = shared.changed.wait_timeout_while(wanted, RETRY, waits);
            wanted = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        let is_idle = |wanted: &mut Wanted| !wanted.is_over && wanted.calls.is_empty();
        wanted = shared.changed.wait_while(wanted, is_idle).unwrap_or_else(PoisonError::into_inner);
        if wanted.is_over {
            return;
        }
        let call = wanted.calls.remove(0);
        let folder = wanted.folder.clone().expect("a Call only waits for a folder");
        wanted.is_writing = true;
        drop(wanted);
        let result = store.write_markdown(call, &folder, || shared.wanted().folder.as_ref() == Some(&folder));
        let can_work_later = matches!(result, Err(Error::DiskFull | Error::Database(_)));
        if let Err(error) = result.as_ref().map(drop)
            && !std::mem::replace(&mut has_failed, true)
        {
            log.write(&format!("the file of a Call isn't written: {error}"));
        }
        has_failed = result.is_err();
        shared.change(|wanted| {
            wanted.is_writing = false;
            if can_work_later && wanted.folder.as_ref() == Some(&folder) && !wanted.calls.contains(&call) {
                wanted.calls.push(call);
            }
        });
    }
}
