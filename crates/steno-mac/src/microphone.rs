//! The microphone as 16 kHz mono, whatever the device does.
use crate::{
    Error, permissions,
    sound::{
        Hearing, Look, Source,
        core_audio::{SYSTEM, default_device, input_format, list, text},
        pipe::{Outlet, Stream, now},
    },
};
use objc2_core_audio::*;

pub use crate::sound::{Chunk, Event, loudness::Loudness};

/// A microphone that the owner can choose. The ID stays the same when it is unplugged and comes back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

fn all() -> Vec<AudioObjectID> {
    // SAFETY: this property is a list of object IDs, and so is the list of streams.
    let devices = unsafe { list(SYSTEM, kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal) };
    let hears = |device: &AudioObjectID| unsafe {
        list::<AudioObjectID>(*device, kAudioDevicePropertyStreams, kAudioObjectPropertyScopeInput)
            .is_ok_and(|streams| !streams.is_empty())
    };
    devices.unwrap_or_default().into_iter().filter(hears).collect()
}

/// Every microphone that is connected now. Looking doesn't open any.
pub fn devices() -> Vec<Device> {
    let describe = |device| {
        Some(Device {
            id: text(device, kAudioDevicePropertyDeviceUID).ok()?,
            name: text(device, kAudioObjectPropertyName).ok()?,
        })
    };
    all().into_iter().filter_map(describe).collect()
}

/// A device and how it delivers. When any of it changes, it has to be opened again.
#[derive(Clone, PartialEq)]
struct Setup {
    device: AudioObjectID,
    name: String,
    rate: f64,
    /// Not used for the sound, but another count tells that a call app took the microphone over or let it go.
    channels: u32,
}

/// The chosen device when it is there, or else the Mac's default input.
fn find(chosen: Option<&str>) -> Option<Setup> {
    let is_chosen = |device: &AudioObjectID| {
        chosen.is_some_and(|id| text(*device, kAudioDevicePropertyDeviceUID).is_ok_and(|found| found == id))
    };
    let chosen = chosen.and_then(|_| all().into_iter().find(is_chosen));
    let device = chosen.or_else(|| default_device(kAudioHardwarePropertyDefaultInputDevice))?;
    let (rate, channels) = input_format(device)?;
    Some(Setup { device, name: text(device, kAudioObjectPropertyName).ok()?, rate, channels })
}

pub(crate) struct Microphone {
    chosen: Option<String>,
    found: Option<Setup>,
    open: Option<(Setup, Stream)>,
}

impl Microphone {
    pub fn new(chosen: Option<String>) -> Self {
        Self { chosen, found: None, open: None }
    }
}

impl Source for Microphone {
    fn look(&mut self) -> Look {
        self.found = find(self.chosen.as_deref());
        match (&self.found, &self.open) {
            (None, _) => Look::Gone,
            (Some(found), Some((open, _))) if found == open => Look::Same,
            _ => Look::Changed,
        }
    }

    fn open(&mut self) -> Result<Outlet, Error> {
        let setup = self.found.clone().ok_or(Error::Os { doing: "find a microphone", code: 0 })?;
        let (stream, outlet) = Stream::open(setup.device, setup.rate)?;
        self.open = Some((setup, stream));
        Ok(outlet)
    }

    fn close(&mut self) {
        self.open = None;
    }

    fn name(&self) -> String {
        self.open.as_ref().map(|(setup, _)| setup.name.clone()).unwrap_or_default()
    }

    /// Every room makes some noise.
    fn should_sound(&self) -> bool {
        true
    }
}

/// The microphone while it is open. macOS shows its orange dot for exactly this long.
pub struct Recording(Hearing);

impl Recording {
    /// Starts to hear the device with this ID, or the Mac's default input. When the chosen one is gone, the default
    /// takes over until it is back. No change of device ever ends the recording.
    ///
    /// Call this at the key press itself, because time counts from here. The callback runs on a thread of its own.
    pub fn start(device: Option<String>, on_event: impl FnMut(Event) + Send + 'static) -> Result<Self, Error> {
        let began = now();
        if permissions::microphone() != permissions::Microphone::Allowed {
            return Err(Error::NoMicrophonePermission);
        }
        let mut hearing = Hearing::new(began);
        hearing.add(Microphone::new(device), on_event);
        Ok(Self(hearing))
    }

    /// Ends it now, and waits until everything that was said has come out. That takes up to 0.2 seconds, or as long as
    /// the callback needs for what it still gets, so don't call this on the main thread. Dropping the recording ends it
    /// at the same moment without waiting: the callback goes away after the last of it, and with it a channel that it
    /// sends to.
    pub fn stop(self) {
        self.0.stop(now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_at_the_microphones_opens_none() {
        // It depends on the Mac which ones there are, but each has a name and an ID.
        assert!(devices().iter().all(|device| !device.id.is_empty() && !device.name.is_empty()));
    }
}
