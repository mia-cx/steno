//! What the owner lets Steno do, and the way to the settings for it.
use crate::Error;
use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use objc2_application_services::{AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CFType};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestPostEventAccess, CGRequestScreenCaptureAccess};
use objc2_foundation::{NSNumber, NSProcessInfo, NSString, NSURL, NSUserDefaults};
use std::{
    ffi::CStr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Microphone {
    NotAsked,
    Allowed,
    Denied,
}

/// Control over other apps, which reading and writing in their fields needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Nowhere,
    /// Since macOS 27.3 the owner can choose apps. [`may_control`] tells for one app.
    ChosenApps,
    Everywhere,
}

/// Recording what an app plays. Apple has no public question for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppSound {
    NotAsked,
    Allowed,
    Denied,
    /// This macOS doesn't tell. Without the permission, an app is recorded as silence.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permissions {
    pub microphone: Microphone,
    pub app_sound: AppSound,
    /// Pictures of other windows. macOS only tells a program that starts after the owner allowed it.
    pub screen: bool,
    pub control: Control,
    /// macOS writes no grey text of its own behind the cursor, where Tab wants to write.
    pub is_quiet: bool,
}

impl Permissions {
    pub fn now() -> Self {
        Self {
            microphone: microphone(),
            app_sound: app_sound(),
            screen: CGPreflightScreenCaptureAccess(),
            control: control(),
            is_quiet: is_quiet(),
        }
    }

    /// Calls back with the state now and after every change, from a thread of its own.
    pub fn watch(mut on_change: impl FnMut(Self) + Send + 'static) -> Watch {
        const POLL: Duration = Duration::from_secs(1);
        let is_on = Arc::new(AtomicBool::new(true));
        let watch = Watch(is_on.clone());
        std::thread::spawn(move || {
            let mut last = None;
            while is_on.load(Ordering::Relaxed) {
                let now = Self::now();
                if last.replace(now) != Some(now) {
                    on_change(now);
                }
                std::thread::sleep(POLL);
            }
        });
        watch
    }
}

/// Keeps [`Permissions::watch`] going until it is dropped.
pub struct Watch(Arc<AtomicBool>);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// It is on until somebody turns it off.
fn is_quiet() -> bool {
    let name = NSString::from_str("NSAutomaticInlinePredictionEnabled");
    let set = NSUserDefaults::standardUserDefaults().objectForKey(&name);
    set.and_then(|set| set.downcast::<NSNumber>().ok()).is_some_and(|set| !set.boolValue())
}

pub(crate) fn microphone() -> Microphone {
    // SAFETY: the constant is there on every macOS that Steno runs on, and the question shows nothing.
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(AVMediaTypeAudio.expect("audio exists")) };
    match status {
        AVAuthorizationStatus::Authorized => Microphone::Allowed,
        AVAuthorizationStatus::NotDetermined => Microphone::NotAsked,
        _ => Microphone::Denied,
    }
}

/// Lets macOS ask the owner, once. After that only the settings can change the answer. The app needs
/// `NSMicrophoneUsageDescription` in its `Info.plist`, or macOS ends it.
pub fn ask_for_microphone() {
    // `watch` reports the answer.
    let ignore = RcBlock::new(|_: Bool| {});
    // SAFETY: as in `microphone`. macOS keeps its own copy of the block.
    unsafe {
        let audio = AVMediaTypeAudio.expect("audio exists");
        AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &ignore);
    }
}

/// Lets macOS ask the owner whether Steno may see other windows, the first time. After that, macOS shows nothing, and only
/// the settings can change the answer. Then this gives false.
pub fn ask_for_screen() -> bool {
    let is_new = tcc(c"kTCCServiceScreenCapture") == Some(2);
    if is_new {
        CGRequestScreenCaptureAccess();
    }
    is_new
}

/// The right for the whole screen doesn't count here. macOS 27.3 still says "not asked" for the sound of an app that has it.
fn app_sound() -> AppSound {
    match tcc(c"kTCCServiceAudioCapture") {
        Some(0) => AppSound::Allowed,
        Some(1) => AppSound::Denied,
        Some(2) => AppSound::NotAsked,
        _ => AppSound::Unknown,
    }
}

/// Asks the part of macOS that keeps the permissions, without showing anything: 0 is allowed, 1 is denied and 2 is never
/// asked. Apple doesn't document it, so it is looked up by name.
fn tcc(service: &CStr) -> Option<i32> {
    type Ask = unsafe extern "C" fn(*const CFString, *const CFDictionary) -> i32;
    static LIBRARY: &CStr = c"/System/Library/PrivateFrameworks/TCC.framework/TCC";
    // SAFETY: AudioCap (github.com/insidegui/AudioCap) declares it with this type. The second argument may be null.
    unsafe {
        let library = libc::dlopen(LIBRARY.as_ptr(), libc::RTLD_LAZY);
        let ask = if library.is_null() { library } else { libc::dlsym(library, c"TCCAccessPreflight".as_ptr()) };
        std::mem::transmute::<*mut libc::c_void, Option<Ask>>(ask)
            .map(|ask| ask(&*CFString::from_str(&service.to_string_lossy()), std::ptr::null()))
    }
}

/// Whether a Call may hear an app without macOS asking anything.
pub(crate) fn check_app_sound() -> Result<(), Error> {
    if NSProcessInfo::processInfo().operatingSystemVersion().majorVersion < 15 {
        return Err(Error::NeedsMacOs15);
    }
    match app_sound() {
        AppSound::Allowed | AppSound::Unknown => Ok(()),
        AppSound::NotAsked | AppSound::Denied => Err(Error::NoAppSoundPermission),
    }
}

/// Lets macOS ask the owner whether Steno may record what apps play. [`Permissions::watch`] reports the answer. The app
/// needs `NSAudioCaptureUsageDescription` in its `Info.plist`.
pub fn ask_for_app_sound() {
    // It blocks while the question is open. An answer of no shows in the state, so the error says nothing new.
    std::thread::spawn(|| drop(crate::call::make_macos_ask()));
}

/// A text constant that only macOS 27.3 and later have.
fn constant(name: &CStr) -> Option<&'static CFString> {
    // SAFETY: the name belongs to a constant that points to a text and lives as long as the process.
    unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()).cast::<*const CFString>().as_ref()?.as_ref() }
}

/// `None` before macOS 27.3, which can't answer for one app.
fn may_control_target(target: &CFString) -> Option<bool> {
    let key = constant(c"kAXTrustedCheckOptionTargetBundleIdentifier")?;
    let options = CFDictionary::<CFString, CFType>::from_slices(&[key], &[target]);
    // SAFETY: the option takes a text. Without the prompt option, this shows nothing.
    Some(unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) })
}

pub(crate) fn is_trusted() -> bool {
    // SAFETY: a question without arguments.
    unsafe { AXIsProcessTrusted() }
}

/// Whether Steno may control the app with this bundle ID.
pub fn may_control(id: &str) -> bool {
    may_control_target(&CFString::from_str(id)).unwrap_or_else(is_trusted)
}

fn control() -> Control {
    let everywhere = constant(c"kAXTrustedCheckTargetAllApplications").and_then(may_control_target);
    // Before 27.3 there was one permission for all apps.
    if everywhere.unwrap_or_else(is_trusted) {
        Control::Everywhere
    } else if everywhere.is_some() && (is_trusted() || may_control_an_open_app()) {
        Control::ChosenApps
    } else {
        Control::Nowhere
    }
}

/// `AXIsProcessTrusted` can say no while chosen apps do work, so this asks about every open app with a Dock icon.
fn may_control_an_open_app() -> bool {
    let has_icon = |app: &NSRunningApplication| app.activationPolicy() == NSApplicationActivationPolicy::Regular;
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    apps.iter()
        .filter(|app| has_icon(app))
        .filter_map(|app| app.bundleIdentifier())
        .any(|id| may_control(&id.to_string()))
}

/// A page of Privacy & Security in System Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Microphone,
    AppSound,
    Screen,
    Control,
}

impl Pane {
    /// What this version of macOS calls the page, to guide the owner there.
    pub fn name(self) -> &'static str {
        let version = NSProcessInfo::processInfo().operatingSystemVersion();
        self.name_on(version.majorVersion, version.minorVersion)
    }

    fn name_on(self, major: isize, minor: isize) -> &'static str {
        match (self, major, minor) {
            (Self::Microphone, ..) => "Microphone",
            (Self::AppSound | Self::Screen, ..) => "Screen & System Audio Recording",
            (Self::Control, ..27, _) => "Accessibility",
            (Self::Control, 27, ..3) => "Device Control and Data Access",
            (Self::Control, ..) => "System & App Protection Override",
        }
    }

    /// Opens the page. For [`Pane::Control`] this also asks macOS for the permission, which lists Steno there on
    /// some versions, and shows macOS's own question on others.
    pub fn open(self) {
        let page = match self {
            Self::Microphone => "Privacy_Microphone",
            // It has a list for sound alone below the one for the screen.
            Self::AppSound | Self::Screen => "Privacy_ScreenCapture",
            // The link kept its old name. On 27.3 `Privacy_AccessibilityApps` is the page for assistive tools.
            Self::Control => "Privacy_Accessibility",
        };
        if self == Self::Control {
            // SAFETY: the option takes a yes or no, and the second call takes nothing.
            unsafe {
                let ask = [kAXTrustedCheckOptionPrompt];
                let options = CFDictionary::<CFString, CFBoolean>::from_slices(&ask, &[CFBoolean::new(true)]);
                AXIsProcessTrustedWithOptions(Some(options.as_opaque()));
            }
            CGRequestPostEventAccess();
        }
        let link = format!("x-apple.systempreferences:com.apple.preference.security?{page}");
        if let Some(link) = NSURL::URLWithString(&NSString::from_str(&link)) {
            NSWorkspace::sharedWorkspace().openURL(&link);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_named_for_the_version_of_macos() {
        let name = |major, minor| Pane::Control.name_on(major, minor);
        assert_eq!(name(15, 7), "Accessibility");
        assert_eq!(name(26, 4), "Accessibility");
        assert_eq!(name(27, 0), "Device Control and Data Access");
        assert_eq!(name(27, 2), "Device Control and Data Access");
        assert_eq!(name(27, 3), "System & App Protection Override");
        assert_eq!(name(28, 0), "System & App Protection Override");
    }
}
