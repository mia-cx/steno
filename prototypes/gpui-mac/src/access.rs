//! What macOS lets Steno do, asked again and again so the window follows every change by itself.
use crate::{ax::{self, Reply}, keys, notices, results::Pass, steno::Event};
use futures::channel::mpsc::UnboundedSender;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_application_services::{AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CFType};
use objc2_foundation::NSString;
use std::{collections::BTreeSet, ffi::CStr, process::Command, time::{Duration, Instant}};

/// macOS's own name for this link is "Accessibility", but on 27.3 it opens System & App Protection Override.
/// The Accessibility pane for assistive tools is `Privacy_AccessibilityApps`.
const PANE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
pub const PANE_NAME: &str = "System & App Protection Override";

const POLL: Duration = Duration::from_millis(300);
/// How often the front app itself is asked, and how often a fresh process looks for a new permission.
const ASK: Duration = Duration::from_secs(2);
/// How long an allowed app may keep refusing before a restart.
const STUCK: Duration = Duration::from_secs(4);

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightPostEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub pid: i32,
    pub id: String,
    pub name: String,
}

/// Everything the window shows about the permission right now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// `AXIsProcessTrusted`: allowed for at least something.
    pub trusted: bool,
    /// Allowed in every app. `None` before macOS 27.3, which had no such question.
    pub everywhere: Option<bool>,
    /// `CGPreflightPostEventAccess`: may send keys to every app.
    pub keys: bool,
    /// Listed apps that macOS allows by name.
    pub allowed: BTreeSet<String>,
    pub front: Option<App>,
    pub reply: Option<Reply>,
    /// Some app answered since Steno started, whatever the flags say.
    pub worked: bool,
    /// The app that turned on secure keyboard entry.
    pub secure_input: Option<String>,
}

impl Status {
    /// The flags can say no while chosen apps do work, so an answer from an app counts as well.
    pub fn pass(&self) -> Pass {
        match self.everywhere {
            Some(true) => Pass::AllApps,
            None if self.trusted => Pass::AllApps,
            _ if self.trusted || self.worked || !self.allowed.is_empty() => Pass::ChosenApps,
            _ => Pass::NoPermission,
        }
    }

    pub fn allows(&self, id: &str) -> bool {
        self.pass() == Pass::AllApps || self.allowed.contains(id) || (self.reply == Some(Reply::Answers) && self.front.as_ref().is_some_and(|app| app.id == id))
    }
}

/// A text constant that only macOS 27.3 and later have.
fn constant(name: &CStr) -> Option<&'static CFString> {
    unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()).cast::<*const CFString>().as_ref()?.as_ref() }
}

fn ask_about(target: &CFString) -> Option<bool> {
    let key = constant(c"kAXTrustedCheckOptionTargetBundleIdentifier")?;
    let options = CFDictionary::<CFString, CFType>::from_slices(&[key], &[target]);
    Some(unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) })
}

fn everywhere() -> Option<bool> {
    ask_about(constant(c"kAXTrustedCheckTargetAllApplications")?)
}

fn allowed(apps: &[String]) -> BTreeSet<String> {
    apps.iter().filter(|id| ask_about(&CFString::from_str(id)) == Some(true)).cloned().collect()
}

/// A line that `fresh` reads back: allowed at all, allowed everywhere, and the number of allowed apps.
pub fn describe(apps: &[String]) -> String {
    format!("{} {} {}", unsafe { AXIsProcessTrusted() }, everywhere() == Some(true), allowed(apps).len())
}

/// Asks from a new process, because a running app may keep an old answer.
fn fresh(apps: &[String]) -> Option<String> {
    let output = Command::new(std::env::current_exe().ok()?).arg("--access").args(apps).output().ok()?;
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Opens the pane. On 27.3 the two requests show nothing, but they may list Steno under Recently Requested.
pub fn open_pane() {
    unsafe {
        let options = CFDictionary::<CFString, CFBoolean>::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions(Some(options.as_opaque()));
        CGRequestPostEventAccess();
    }
    if let Err(error) = Command::new("open").arg(PANE).spawn() {
        crate::log(&format!("could not open System Settings: {error}"));
    }
}

fn name_of(pid: i32) -> Option<String> {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?.localizedName().map(|name| name.to_string())
}

/// Where an app is installed, or `None` when it isn't.
pub fn place_of(id: &str) -> Option<String> {
    NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&NSString::from_str(id))?.path().map(|path| path.to_string())
}

/// Reports every change. Asks for a restart when a new process has a permission that this one doesn't get.
pub fn watch(apps: Vec<String>, may_restart: bool, send: UnboundedSender<Event>) {
    let mut last = Status::default();
    let mut asked = Instant::now() - ASK;
    let mut stuck: Option<Instant> = None;
    let mut may_restart = may_restart;
    loop {
        let front = notices::other_app().map(|(pid, id)| App { pid, name: name_of(pid).unwrap_or_else(|| id.clone()), id });
        let mut now = Status {
            trusted: unsafe { AXIsProcessTrusted() },
            everywhere: everywhere(),
            keys: unsafe { CGPreflightPostEventAccess() },
            secure_input: keys::secure_input_is_on().then(|| keys::secure_input_owner().and_then(name_of).unwrap_or("another app".into())),
            front,
            ..last.clone()
        };
        let changed_app = now.front != last.front;
        if changed_app || asked.elapsed() >= ASK {
            asked = Instant::now();
            now.allowed = allowed(&apps);
            now.reply = now.front.as_ref().map(|app| ax::reply(app.pid));
            now.worked |= now.reply == Some(Reply::Answers);
            if may_restart {
                let refused = now.reply == Some(Reply::Refused) && now.front.as_ref().is_some_and(|app| now.everywhere == Some(true) || now.allowed.contains(&app.id));
                stuck = if refused { stuck.or(Some(Instant::now())) } else { None };
                let behind = now.pass() == Pass::NoPermission && fresh(&apps).is_some_and(|answer| answer != "false false 0" && !answer.is_empty());
                if behind || stuck.is_some_and(|since| since.elapsed() > STUCK) {
                    may_restart = false;
                    let _ = send.unbounded_send(Event::Restart);
                }
            }
        }
        if now != last {
            last = now.clone();
            if send.unbounded_send(Event::Status(now)).is_err() {
                return;
            }
        }
        std::thread::sleep(POLL);
    }
}
