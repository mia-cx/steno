//! The sound of one app, through a Core Audio process tap. The app keeps playing, and nobody hears a difference.
use super::apps::{Process, name_of, processes_of};
use crate::{
    Error,
    sound::{
        Look, Source,
        core_audio::{address, check, default_device, input_format, text},
        pipe::{Outlet, Stream},
    },
};
use objc2::{AnyThread, rc::Retained};
use objc2_core_audio::*;
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFType};
use objc2_foundation::{NSArray, NSNumber, NSString, NSUUID};
use std::{ffi::CStr, ptr::NonNull};

/// A tap, and the private device that makes it readable. Only the tap is in that device. With the Mac's output in it as
/// well, choosing another output would break the recording, and some interfaces would give their input instead.
struct Tap {
    /// Stops before the rest goes away.
    stream: Option<Stream>,
    device: AudioObjectID,
    tap: AudioObjectID,
    description: Retained<CATapDescription>,
    /// What it was made for. When one of these changes, it has to be made again.
    made_for: (Option<String>, Option<(f64, u32)>),
}

// SAFETY: one thread uses it at a time, and macOS takes these calls on any thread.
unsafe impl Send for Tap {}

fn numbers(processes: &[Process]) -> Retained<NSArray<NSNumber>> {
    let numbers: Vec<_> = processes.iter().map(|process| NSNumber::new_u32(process.object)).collect();
    NSArray::from_retained_slice(&numbers)
}

fn key(name: &'static CStr) -> CFRetained<CFString> {
    CFString::from_static_str(name.to_str().expect("Core Audio's names are ASCII"))
}

/// The Mac's output. A tap has the rate of the device that the app plays on, which mostly is this one.
fn output() -> Option<String> {
    default_device(kAudioHardwarePropertyDefaultOutputDevice)
        .and_then(|device| text(device, kAudioDevicePropertyDeviceUID).ok())
}

impl Tap {
    /// Makes a tap for these processes, but doesn't start it.
    fn new(description: Retained<CATapDescription>) -> Result<Self, Error> {
        let id = NSUUID::new();
        // SAFETY: plain settings of our own description. "Private" hides it from other programs.
        unsafe {
            description.setUUID(&id);
            description.setName(&NSString::from_str("Steno"));
            description.setPrivate(true);
            description.setMuteBehavior(CATapMuteBehavior::Unmuted);
        }
        let made_for = (output(), None);
        let mut made = Self { stream: None, device: 0, tap: 0, description, made_for };
        // SAFETY: both places are for one number, and `drop` cleans up whatever was made.
        unsafe {
            check("listen to an app", AudioHardwareCreateProcessTap(Some(&made.description), &mut made.tap))?;
            let device = private_device(&id.UUIDString().to_string());
            let out = NonNull::from(&mut made.device);
            check("listen to an app", AudioHardwareCreateAggregateDevice(device.as_opaque(), out))?;
        }
        made.made_for.1 = input_format(made.device);
        Ok(made)
    }

    fn start(&mut self) -> Result<Outlet, Error> {
        let (rate, _) = self.made_for.1.ok_or(Error::Os { doing: "listen to an app", code: 0 })?;
        let (stream, outlet) = Stream::open(self.device, rate)?;
        self.stream = Some(stream);
        Ok(outlet)
    }

    /// Takes helpers in and out while it runs, so that one that starts in the middle of a call joins without a gap.
    fn change(&self, processes: &[Process]) -> Result<(), Error> {
        let mut address = address(kAudioTapPropertyDescription, kAudioObjectPropertyScopeGlobal);
        let description: *const CATapDescription = &*self.description;
        let size = size_of_val(&description) as u32;
        // SAFETY: the property is a pointer to a description, and ours lives on.
        unsafe {
            self.description.setProcesses(&numbers(processes));
            let (address, value) = (NonNull::from(&mut address), NonNull::from(&description).cast());
            check(
                "listen to another process",
                AudioObjectSetPropertyData(self.tap, address, 0, std::ptr::null(), size, value),
            )
        }
    }

    fn is_right_still(&self) -> bool {
        self.made_for == (output(), input_format(self.device))
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        self.stream = None;
        // SAFETY: nothing reads from them any more. A number that was never filled in is 0, which macOS refuses.
        unsafe {
            AudioHardwareDestroyAggregateDevice(self.device);
            AudioHardwareDestroyProcessTap(self.tap);
        }
    }
}

fn private_device(tap: &str) -> CFRetained<CFDictionary<CFString, CFType>> {
    let text = |text: &str| CFString::from_str(text);
    let part = CFDictionary::<CFString, CFType>::from_slices(
        &[&*key(kAudioSubTapUIDKey), &*key(kAudioSubTapDriftCompensationKey)],
        &[text(tap).as_ref(), CFBoolean::new(true).as_ref()],
    );
    let parts = CFArray::<CFDictionary<CFString, CFType>>::from_objects(&[&*part]);
    CFDictionary::<CFString, CFType>::from_slices(
        &[
            &*key(kAudioAggregateDeviceUIDKey),
            &*key(kAudioAggregateDeviceNameKey),
            &*key(kAudioAggregateDeviceIsPrivateKey),
            &*key(kAudioAggregateDeviceTapListKey),
            &*key(kAudioAggregateDeviceTapAutoStartKey),
        ],
        &[
            text(&format!("cx.mia.steno.{tap}")).as_ref(),
            text("Steno").as_ref(),
            CFBoolean::new(true).as_ref(),
            parts.as_ref(),
            CFBoolean::new(true).as_ref(),
        ],
    )
}

type Find = Box<dyn FnMut() -> Vec<Process> + Send>;

/// One app and every helper that belongs to it, also after it quits and returns.
pub struct AppSound {
    name: Box<dyn Fn() -> String + Send>,
    find: Find,
    processes: Vec<Process>,
    tap: Option<Tap>,
}

impl AppSound {
    pub fn new(id: String) -> Self {
        let named = id.clone();
        Self::from(Box::new(move || name_of(&named).unwrap_or_default()), Box::new(move || processes_of(&id)))
    }

    pub fn from(name: Box<dyn Fn() -> String + Send>, find: Find) -> Self {
        Self { name, find, processes: Vec::new(), tap: None }
    }
}

impl Source for AppSound {
    fn look(&mut self) -> Look {
        let mut found = (self.find)();
        found.sort_by_key(|process| process.object);
        let objects = |processes: &[Process]| processes.iter().map(|process| process.object).collect::<Vec<_>>();
        let is_same = objects(&found) == objects(&self.processes);
        self.processes = found;
        let Some(tap) = self.tap.as_ref().filter(|_| !self.processes.is_empty()) else {
            return if self.processes.is_empty() { Look::Gone } else { Look::Changed };
        };
        let is_right = tap.is_right_still() && (is_same || tap.change(&self.processes).is_ok());
        if is_right { Look::Same } else { Look::Changed }
    }

    fn open(&mut self) -> Result<Outlet, Error> {
        // SAFETY: a list of process numbers is what it takes.
        let description = unsafe {
            CATapDescription::initStereoMixdownOfProcesses(CATapDescription::alloc(), &numbers(&self.processes))
        };
        let mut tap = Tap::new(description)?;
        let outlet = tap.start()?;
        self.tap = Some(tap);
        Ok(outlet)
    }

    fn close(&mut self) {
        self.tap = None;
    }

    fn name(&self) -> String {
        (self.name)()
    }

    /// A tap delivers nothing while its app plays nothing.
    fn should_sound(&self) -> bool {
        self.processes.iter().any(|process| process.plays)
    }
}

/// Starts to listen to everything for a moment and throws it away, because that is what makes macOS ask the owner. It
/// blocks until there is an answer.
pub fn make_macos_ask() -> Result<(), Error> {
    // SAFETY: an empty list leaves no process out.
    let description =
        unsafe { CATapDescription::initStereoGlobalTapButExcludeProcesses(CATapDescription::alloc(), &NSArray::new()) };
    Tap::new(description)?.start().map(drop)
}
