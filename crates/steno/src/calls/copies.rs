//! Every Call as a Markdown file and its whiteboards as Excalidraw files, in a folder of the owner's.
//!
//! These are copies of what the store has. The folder can be on a full disk or on a server that doesn't answer, so every
//! folder has a thread and a connection of its own, and nobody waits for them.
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

/// The setting with the Calls whose files are still behind, for the next start.
const LATE: &str = "late_copies";

/// Writes to one folder at a time. The thread of the last one ends as soon as its folder lets it.
pub struct Copies {
    log: Log,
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
    is_over: bool,
}

impl Folder {
    fn wanted(&self) -> MutexGuard<'_, Wanted> {
        self.wanted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Also stores which files are still behind. When that fails, a crash leaves them so until their Call changes again.
    fn change(&self, store: &Store, change: impl FnOnce(&mut Wanted)) {
        let mut wanted = self.wanted();
        change(&mut wanted);
        // Another folder can be the one that counts by now.
        if !wanted.is_over {
            let late: Vec<_> = wanted.writing.iter().chain(&wanted.calls).map(|call| call.0).collect();
            let _ = store.set_setting(LATE, &late);
        }
        drop(wanted);
        self.changed.notify_all();
    }

    fn end(&self) {
        *self.wanted() = Wanted { is_over: true, ..Wanted::default() };
        self.changed.notify_all();
    }
}

impl Copies {
    pub fn new(log: Log) -> Self {
        Self { log, folder: Mutex::default() }
    }

    fn folder(&self) -> MutexGuard<'_, Option<Arc<Folder>>> {
        self.folder.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Uses the folder from the last time, and writes what a crash or a quit left behind.
    pub fn start(&self, store: &Store, path: Option<PathBuf>) {
        let late: Vec<i64> = store.setting(LATE).ok().flatten().unwrap_or_default();
        let is_there = |call: &CallId| store.call(*call).is_ok();
        let late = late.into_iter().map(CallId).filter(is_there).collect();
        self.go_to(store, path, late);
    }

    /// What still waits belongs to the old folder, so it goes away.
    pub fn use_folder(&self, store: &Store, path: Option<PathBuf>) {
        self.go_to(store, path, Vec::new());
    }

    fn go_to(&self, store: &Store, path: Option<PathBuf>, late: Vec<CallId>) {
        let new = path.and_then(|path| {
            let folder = Arc::new(Folder { path, wanted: Mutex::default(), changed: Condvar::new() });
            let (log, for_thread) = (self.log.clone(), folder.clone());
            match store.share() {
                Ok(store) => drop(thread::spawn(move || write(&store, &log, &for_thread))),
                Err(error) => {
                    log.write(&format!("no files of Calls are written: {error}"));
                    return None;
                }
            }
            Some(folder)
        });
        let mut folder = self.folder();
        if let Some(old) = std::mem::replace(&mut *folder, new) {
            old.end();
        }
        match &*folder {
            Some(new) => new.change(store, |wanted| wanted.calls = late),
            None => drop(store.set_setting(LATE, &[(); 0])),
        }
    }

    pub fn add(&self, store: &Store, call: CallId) {
        if let Some(folder) = &*self.folder() {
            folder.change(store, |wanted| {
                if !wanted.calls.contains(&call) {
                    wanted.calls.push(call);
                }
            });
        }
    }

    pub fn forget(&self, store: &Store, call: CallId) {
        if let Some(folder) = &*self.folder() {
            folder.change(store, |wanted| {
                wanted.calls.retain(|other| *other != call);
                wanted.writing.take_if(|writing| *writing == call);
            });
        }
    }

    /// Lets the last ones land when the owner quits right after a change, but not for longer than this.
    pub fn finish(&self, most: Duration) {
        let is_busy = |wanted: &mut Wanted| wanted.writing.is_some() || !wanted.calls.is_empty();
        if let Some(folder) = &*self.folder() {
            drop(folder.changed.wait_timeout_while(folder.wanted(), most, is_busy));
        }
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        if let Some(folder) = self.folder().take() {
            folder.wanted().is_over = true;
            folder.changed.notify_all();
        }
    }
}

fn write(store: &Store, log: &Log, folder: &Folder) {
    let mut has_failed = false;
    loop {
        let mut wanted = folder.wanted();
        if has_failed {
            // Not at once again.
            let waits = |wanted: &mut Wanted| !wanted.is_over && !wanted.calls.is_empty();
            let waited = folder.changed.wait_timeout_while(wanted, RETRY, waits);
            wanted = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        let is_idle = |wanted: &mut Wanted| !wanted.is_over && wanted.calls.is_empty();
        wanted = folder.changed.wait_while(wanted, is_idle).unwrap_or_else(PoisonError::into_inner);
        if wanted.is_over {
            return;
        }
        let call = wanted.calls.remove(0);
        wanted.writing = Some(call);
        drop(wanted);
        let is_wanted = || folder.wanted().writing == Some(call);
        let result = store.write_markdown(call, &folder.path, is_wanted);
        let result = result.and_then(|_| store.write_boards(call, &folder.path, is_wanted));
        let can_work_later = matches!(result, Err(Error::DiskFull | Error::Database(_)));
        if let Err(error) = &result
            && !std::mem::replace(&mut has_failed, true)
        {
            log.write(&format!("the file of a Call isn't written: {error}"));
        }
        has_failed = result.is_err();
        folder.change(store, |wanted| {
            // Nobody wants it any more when the Call was deleted or the folder is another one.
            if wanted.writing.take().is_some() && can_work_later && !wanted.calls.contains(&call) {
                wanted.calls.push(call);
            }
        });
    }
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
        let copies = Copies::new(Log::to(folder.path().join("steno.log")));
        copies.use_folder(&store, Some(folders[0].clone()));
        copies.add(&store, call);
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
        copies.add(&store, call);
        let began = Instant::now();
        while files(&next) == 0 {
            assert!(began.elapsed() < Duration::from_secs(5), "it waits for the old folder");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_file_that_a_crash_left_behind_comes_after_the_next_start_and_only_once() {
        let (_folder, mut store, call, copies, [first, _], file) = hanging();
        // The app dies while the file still waits, and then the folder answers again.
        drop(copies);
        fs::remove_file(&file).unwrap();
        let start = |store: &Store| {
            let copies = Copies::new(Log::to(first.with_file_name("steno.log")));
            copies.start(store, Some(first.clone()));
            copies.finish(Duration::from_secs(20));
        };
        start(&store);
        assert!(fs::read_to_string(&file).unwrap().contains("# Plan"));
        // The owner moves it away, and no later start brings it back.
        fs::remove_file(&file).unwrap();
        start(&store);
        assert_eq!(files(&first), 0);
        // A Call that was deleted right before the crash stays away as well.
        store.stop_call(call, std::time::SystemTime::now()).unwrap();
        store.complete_call(call).unwrap();
        store.set_setting(LATE, &[call.0]).unwrap();
        store.delete_call(call).unwrap();
        start(&store);
        assert_eq!((files(&first), store.setting::<Vec<i64>>(LATE).unwrap()), (0, Some(vec![])));
    }

    #[test]
    fn quitting_waits_for_a_folder_that_hangs_only_for_a_moment() {
        let (_folder, _store, _, copies, ..) = hanging();
        let began = Instant::now();
        copies.finish(Duration::from_millis(200));
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    /// The same when the owner turns the files off or picks another folder, also for those that still wait.
    #[test]
    fn a_call_that_is_deleted_during_its_copy_gets_no_file() {
        gets_no_file(|copies, store, call| copies.forget(store, call));
        gets_no_file(|copies, store, _| copies.use_folder(store, None));
        gets_no_file(|copies, store, call| {
            let now = std::time::SystemTime::now();
            store.stop_call(call, now).unwrap();
            store.complete_call(call).unwrap();
            let next = store.start_call("Next", now).unwrap();
            copies.add(store, next);
            copies.use_folder(store, None);
        });
    }

    fn gets_no_file(stop: impl FnOnce(&Copies, &Store, CallId)) {
        let (_folder, store, call, copies, [first, _], file) = hanging();
        stop(&copies, &store, call);
        // Now the folder answers. This is somebody else's file, so the copy would go beside it. It looks at the name from
        // the last time and at the one from now.
        for _ in 0..2 {
            // This fails when it meets the end of the look before, and then the next one still waits for it.
            while fs::write(&file, "mine").is_err() {}
        }
        thread::sleep(Duration::from_millis(300));
        assert_eq!(files(&first), 1);
    }
}
