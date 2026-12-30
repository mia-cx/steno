//! Which apps can be heard, and which processes make their sound.
use crate::sound::core_audio::{SYSTEM, list, one};
use objc2::AnyThread;
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSBitmapImageFileType, NSBitmapImageRep, NSRunningApplication, NSWorkspace,
};
use objc2_core_audio::*;
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSDictionary, NSString};

/// How sure it is that an app can be heard, the least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sound {
    /// It is open, and made no sound yet.
    None,
    /// It is ready to make sound.
    Ready,
    Playing,
    /// It plays sound and uses the microphone, so it is probably in a call.
    InCall,
}

/// An open app that a Call can hear.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// The bundle ID, such as `com.microsoft.teams2`.
    pub id: String,
    pub name: String,
    pub sound: Sound,
    path: Option<String>,
}

impl App {
    /// Its icon as a PNG of 64 points.
    pub fn icon(&self) -> Option<Vec<u8>> {
        let path = NSString::from_str(self.path.as_ref()?);
        let icon = NSWorkspace::sharedWorkspace().iconForFile(&path);
        let mut size = CGRect::default();
        (size.size.width, size.size.height) = (64., 64.);
        // SAFETY: `size` is a rectangle on our stack, and the last two may be left out.
        let picture = unsafe { icon.CGImageForProposedRect_context_hints(&mut size, None, None) }?;
        let picture = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &picture);
        // SAFETY: a PNG needs no properties.
        let png =
            unsafe { picture.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
        Some(png?.to_vec())
    }
}

/// A process that Core Audio knows, because it made or heard sound, or is ready to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Process {
    pub object: AudioObjectID,
    pub pid: i32,
    pub hears: bool,
    pub plays: bool,
}

pub fn processes() -> Vec<Process> {
    // SAFETY: the types are the ones that Core Audio documents: a list of object IDs, a process and two switches.
    unsafe {
        let global = kAudioObjectPropertyScopeGlobal;
        let objects = list::<AudioObjectID>(SYSTEM, kAudioHardwarePropertyProcessObjectList, global);
        let is_on = |object, selector| one::<u32>(object, selector, global).is_ok_and(|is_on| is_on != 0);
        let describe = |object| {
            Some(Process {
                object,
                pid: one::<i32>(object, kAudioProcessPropertyPID, global).ok()?,
                hears: is_on(object, kAudioProcessPropertyIsRunningInput),
                plays: is_on(object, kAudioProcessPropertyIsRunningOutput),
            })
        };
        objects.unwrap_or_default().into_iter().filter_map(describe).collect()
    }
}

/// What macOS tells about where processes come from. A test makes one up.
pub trait Family {
    fn parent(&self, pid: i32) -> Option<i32>;
    /// The process that macOS holds responsible for this one. That is how Safari's sound is found, because macOS
    /// itself starts the process that makes it.
    fn responsible(&self, pid: i32) -> Option<i32>;
    /// Whether this is an app of its own, and not a helper.
    fn is_app(&self, pid: i32) -> bool;
}

/// The app that a process belongs to. An app that was started by another app belongs to itself.
fn owner(family: &impl Family, pid: i32) -> Option<i32> {
    /// Deeper than any helper seen. It also stops a loop in a list that changes meanwhile.
    const DEEPEST: usize = 32;
    let line = std::iter::successors(Some(pid), |pid| family.parent(*pid).filter(|parent| *parent > 1));
    line.take(DEEPEST).find_map(|pid| {
        if family.is_app(pid) { Some(pid) } else { family.responsible(pid).filter(|pid| family.is_app(*pid)) }
    })
}

/// This Mac now.
struct Mac {
    apps: Vec<i32>,
}

impl Family for Mac {
    fn parent(&self, pid: i32) -> Option<i32> {
        // SAFETY: all zeros is valid for this plain structure, and the call says how much of it was filled.
        unsafe {
            let mut about: libc::proc_bsdinfo = std::mem::zeroed();
            let size = size_of_val(&about) as i32;
            let filled = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut about).cast(), size);
            (filled == size).then_some(about.pbi_ppid as i32)
        }
    }

    fn responsible(&self, pid: i32) -> Option<i32> {
        type Ask = unsafe extern "C" fn(i32) -> i32;
        // SAFETY: Apple doesn't document it, so it is looked up by name, and without it helpers are found by their
        // parents alone. Chromium declares it with this type.
        unsafe {
            let ask = libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_get_pid_responsible_for_pid".as_ptr());
            let ask = std::mem::transmute::<*mut libc::c_void, Option<Ask>>(ask)?;
            Some(ask(pid)).filter(|pid| *pid > 0)
        }
    }

    fn is_app(&self, pid: i32) -> bool {
        self.apps.contains(&pid)
    }
}

fn open_apps() -> Vec<objc2::rc::Retained<NSRunningApplication>> {
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    let own = std::process::id() as i32;
    let has_icon = |app: &NSRunningApplication| app.activationPolicy() == NSApplicationActivationPolicy::Regular;
    apps.iter().filter(|app| has_icon(app) && app.processIdentifier() != own).collect()
}

/// Every open app with a Dock icon, the likeliest first.
pub fn apps() -> Vec<App> {
    let open = open_apps();
    let family = Mac { apps: open.iter().map(|app| app.processIdentifier()).collect() };
    let sounds: Vec<_> =
        processes().into_iter().filter_map(|process| Some((owner(&family, process.pid)?, process))).collect();
    let describe = |app: &NSRunningApplication| {
        let own = sounds.iter().filter(|(owner, _)| *owner == app.processIdentifier()).map(|(_, process)| process);
        Some(App {
            id: app.bundleIdentifier()?.to_string(),
            name: app.localizedName()?.to_string(),
            sound: sound(own),
            path: app.bundleURL().and_then(|url| url.path()).map(|path| path.to_string()),
        })
    };
    let mut apps: Vec<App> = open.iter().filter_map(|app| describe(app)).collect();
    apps.sort_by(|a, b| b.sound.cmp(&a.sound).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    apps
}

fn sound<'a>(processes: impl Iterator<Item = &'a Process>) -> Sound {
    let processes: Vec<_> = processes.collect();
    let plays = processes.iter().any(|process| process.plays);
    match () {
        _ if processes.is_empty() => Sound::None,
        // The two can be in different helpers.
        _ if plays && processes.iter().any(|process| process.hears) => Sound::InCall,
        _ if plays => Sound::Playing,
        _ => Sound::Ready,
    }
}

/// Everything that makes the sound of the app with this bundle ID, now.
pub fn processes_of(id: &str) -> Vec<Process> {
    let open = open_apps();
    let is_chosen = |app: &NSRunningApplication| app.bundleIdentifier().is_some_and(|found| found.to_string() == id);
    let chosen: Vec<i32> = open.iter().filter(|app| is_chosen(app)).map(|app| app.processIdentifier()).collect();
    let family = Mac { apps: open.iter().map(|app| app.processIdentifier()).collect() };
    belonging(&family, &chosen, processes())
}

fn belonging(family: &impl Family, apps: &[i32], processes: Vec<Process>) -> Vec<Process> {
    let belongs = |process: &Process| owner(family, process.pid).is_some_and(|owner| apps.contains(&owner));
    processes.into_iter().filter(belongs).collect()
}

/// The name of the open app with this bundle ID.
pub fn name_of(id: &str) -> Option<String> {
    let app = open_apps().into_iter().find(|app| app.bundleIdentifier().is_some_and(|found| found.to_string() == id));
    app?.localizedName().map(|name| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Process, parent, responsible process, and whether it is an app.
    struct MadeUp(Vec<(i32, i32, i32, bool)>);

    impl MadeUp {
        fn find(&self, pid: i32) -> Option<&(i32, i32, i32, bool)> {
            self.0.iter().find(|process| process.0 == pid)
        }
    }

    impl Family for MadeUp {
        fn parent(&self, pid: i32) -> Option<i32> {
            self.find(pid).map(|process| process.1)
        }
        fn responsible(&self, pid: i32) -> Option<i32> {
            self.find(pid).map(|process| process.2)
        }
        fn is_app(&self, pid: i32) -> bool {
            self.find(pid).is_some_and(|process| process.3)
        }
    }

    const BROWSER: i32 = 100;
    const SAFARI: i32 = 200;
    const EDITOR: i32 = 300;

    fn family() -> MadeUp {
        MadeUp(vec![
            (BROWSER, 1, BROWSER, true),
            // Its sound comes from a helper of a helper.
            (101, BROWSER, BROWSER, false),
            (102, 101, 0, false),
            (SAFARI, 1, SAFARI, true),
            // macOS starts Safari's sound, so only the responsible process leads to Safari.
            (201, 1, SAFARI, false),
            // The same kind of process, for another app that shows web pages.
            (202, 1, EDITOR, false),
            (EDITOR, 1, EDITOR, true),
            // An app that the editor started is an app of its own.
            (400, EDITOR, EDITOR, true),
            (401, 400, 400, false),
            // Nobody's.
            (500, 1, 500, false),
        ])
    }

    fn found(family: &MadeUp, app: i32, playing: &[i32]) -> Vec<i32> {
        let process = |pid: &i32| Process { object: *pid as u32, pid: *pid, hears: false, plays: true };
        belonging(family, &[app], playing.iter().map(process).collect()).iter().map(|process| process.pid).collect()
    }

    #[test]
    fn every_helper_is_found_and_no_stranger() {
        let family = family();
        let all: Vec<i32> = family.0.iter().map(|process| process.0).collect();
        assert_eq!(found(&family, BROWSER, &all), [BROWSER, 101, 102]);
        assert_eq!(found(&family, SAFARI, &all), [SAFARI, 201]);
        assert_eq!(found(&family, EDITOR, &all), [202, EDITOR]);
        assert_eq!(found(&family, 400, &all), [400, 401]);
    }

    #[test]
    fn a_late_helper_joins_and_a_loop_ends() {
        let mut family = family();
        assert_eq!(found(&family, BROWSER, &[BROWSER, 101]), [BROWSER, 101]);
        family.0.push((103, 102, 0, false));
        assert_eq!(found(&family, BROWSER, &[BROWSER, 101, 103]), [BROWSER, 101, 103]);
        family.0.extend([(600, 601, 0, false), (601, 600, 0, false)]);
        assert!(found(&family, BROWSER, &[600]).is_empty());
    }

    #[test]
    fn an_app_that_plays_and_hears_is_probably_in_a_call() {
        let process = |hears, plays| Process { object: 1, pid: 1, hears, plays };
        assert_eq!(sound([].iter()), Sound::None);
        assert_eq!(sound([process(false, false)].iter()), Sound::Ready);
        assert_eq!(sound([process(true, false)].iter()), Sound::Ready);
        assert_eq!(sound([process(false, true), process(false, false)].iter()), Sound::Playing);
        assert_eq!(sound([process(false, true), process(true, false)].iter()), Sound::InCall);
    }

    #[test]
    fn this_mac_can_be_asked() {
        // It depends on the Mac which ones there are. Looking opens nothing.
        let apps = apps();
        assert!(apps.iter().all(|app| !app.id.is_empty() && !app.name.is_empty()));
        assert!(apps.windows(2).all(|pair| pair[0].sound >= pair[1].sound));
        assert!(apps.first().is_none_or(|app| app.icon().is_some_and(|png| png.starts_with(b"\x89PNG"))));
        let mac = Mac { apps: Vec::new() };
        assert_eq!(mac.parent(std::process::id() as i32), Some(std::os::unix::process::parent_id() as i32));
        assert!(mac.responsible(std::process::id() as i32).is_some());
    }
}
