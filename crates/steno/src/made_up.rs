//! What the tests of the Engine make up: people who talk in tones, a key store and a tiny disk.
//!
//! Every word is a tone of its own. So the words that a model "hears" prove which sound it got.
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Role, TestAppContext, Window,
    test::{ElementSnapshot, TestQueryExt, TestWindowExt},
};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
};
use steno_core::SAMPLE_RATE;
use steno_store::{Error, KeyStore, SecretStore};
use tempfile::TempDir;

pub const SECOND: usize = SAMPLE_RATE as usize;
/// A word takes 0.3 seconds, and 0.1 seconds of silence follow.
pub const WORD: usize = SECOND * 3 / 10;
pub const PAUSE: usize = SECOND / 10;
#[rustfmt::skip]
pub const WORDS: [&str; 20] = [
    "uh", "we", "meet", "on", "friday", "at", "ten", "with", "the", "textile", "team", "and", "then", "have", "lunch",
    "aisle", "my", "address", "again", "text",
];

/// "..." is a second of silence.
pub fn say(text: &str) -> Vec<f32> {
    let mut sound = Vec::new();
    for word in text.split_whitespace() {
        if word == "..." {
            sound.extend([0.; SECOND]);
            continue;
        }
        let half = 5 + WORDS.iter().position(|known| *known == word).expect("a word from the list");
        sound.extend((0..WORD).map(|at| if at / half % 2 == 0 { 0.1 } else { -0.1 }));
        sound.extend([0.; PAUSE]);
    }
    sound
}

/// The words in this sound, and where each of them starts and ends.
pub fn hear(sound: &[f32]) -> Vec<(&'static str, usize, usize)> {
    let mut words = Vec::new();
    let mut at = 0;
    for tone in sound.chunk_by(|a, b| (a.abs() > 0.01) == (b.abs() > 0.01)) {
        let turns = tone.windows(2).filter(|pair| pair[0] * pair[1] < 0.).count();
        // Less than a third of a word can't be understood.
        if turns > 0 && tone.len() > WORD / 3 {
            let half = tone.len() as f32 / (turns as f32 + 0.5);
            words.push((WORDS[half.round() as usize - 5], at, at + tone.len()));
        }
        at += tone.len();
    }
    words
}

pub fn text(words: &[(&'static str, usize, usize)]) -> String {
    words.iter().map(|(word, ..)| *word).collect::<Vec<_>>().join(" ")
}

/// Keeps the key as a file, and can lock it away.
pub struct Keys(PathBuf, AtomicBool);

impl Keys {
    pub fn new(folder: PathBuf) -> Self {
        Self(folder, AtomicBool::new(false))
    }

    pub fn lock(&self, is_locked: bool) {
        self.1.store(is_locked, Ordering::Relaxed);
    }
}

impl KeyStore for Keys {
    fn read(&self, name: &str) -> steno_store::Result<Vec<u8>> {
        if self.1.load(Ordering::Relaxed) {
            return Err(Error::KeyLocked("locked".into()));
        }
        fs::read(self.0.join(name)).map_err(|_| Error::KeyMissing)
    }

    fn write(&self, name: &str, key: &[u8]) -> steno_store::Result<()> {
        if self.1.load(Ordering::Relaxed) {
            return Err(Error::KeyLocked("locked".into()));
        }
        fs::create_dir_all(&self.0)?;
        Ok(fs::write(self.0.join(name), key)?)
    }
}

impl SecretStore for Keys {
    fn delete(&self, name: &str) -> steno_store::Result<()> {
        if self.1.load(Ordering::Relaxed) {
            return Err(Error::KeyLocked("locked".into()));
        }
        Ok(fs::remove_file(self.0.join(name))?)
    }
}

/// A disk of a few megabytes, which macOS shows nowhere.
pub struct Disk(TempDir);

impl Disk {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (image, disk) = (folder.path().join("disk.dmg"), folder.path().join("disk"));
        fs::create_dir(&disk).unwrap();
        let run = |arguments: &[&str]| {
            let output = Command::new("hdiutil").args(arguments).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        };
        let (image, disk) = (image.to_str().unwrap(), disk.to_str().unwrap());
        run(&["create", "-size", "8m", "-fs", "HFS+", "-volname", "Steno test", image]);
        run(&["attach", "-nobrowse", "-noautoopen", "-mountpoint", disk, image]);
        Self(folder)
    }

    pub fn path(&self) -> PathBuf {
        self.0.path().join("disk")
    }

    pub fn fill(&self) {
        use std::io::Write;
        let mut ballast = fs::File::create(self.path().join("ballast")).unwrap();
        for size in [1 << 16, 1 << 12, 1] {
            while ballast.write_all(&vec![1; size]).and_then(|()| ballast.sync_all()).is_ok() {}
        }
    }

    pub fn make_room(&self) {
        fs::remove_file(self.path().join("ballast")).unwrap();
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = Command::new("hdiutil").args(["detach", "-force"]).arg(self.path()).output();
    }
}

/// Somebody who uses a window with the keyboard and the mouse.
pub struct Hands(pub AnyWindowHandle);

impl Hands {
    /// Does one thing and lets the app answer, as between two key presses.
    pub fn step<T>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        let result = cx.update_window(self.0, |_, window, cx| act(window, cx)).unwrap();
        cx.run_until_parked();
        cx.update_window(self.0, |_, window, cx| window.render_frame(cx)).unwrap();
        result
    }

    pub fn press(&self, key: &str, cx: &mut TestAppContext) {
        self.step(cx, |window, cx| window.press(key, cx));
    }

    pub fn elements(&self, cx: &mut TestAppContext) -> Vec<ElementSnapshot> {
        self.step(cx, |window, _| window.elements())
    }

    /// Goes to a control the way the keyboard does.
    pub fn tab_to(&self, name: &str, cx: &mut TestAppContext) {
        for _ in 0..120 {
            if self.elements(cx).iter().any(|element| element.label() == Some(name) && has_focus(element)) {
                return;
            }
            self.press("tab", cx);
        }
        panic!("Tab never reaches {name}");
    }
}

pub fn has_focus(element: &ElementSnapshot) -> bool {
    element.try_focused() == Ok(Some(true))
}

pub fn is_control(element: &ElementSnapshot) -> bool {
    matches!(
        element.role(),
        Some(
            Role::Button | Role::Switch | Role::Tab | Role::TextInput | Role::SearchInput | Role::Link | Role::CheckBox
        )
    )
}
