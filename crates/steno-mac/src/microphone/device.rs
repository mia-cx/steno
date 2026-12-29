//! Core Audio: which microphones there are, and what one of them delivers.
use super::track::Packet;
use crate::Error;
use objc2_core_audio::*;
use objc2_core_audio_types::{
    AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp, AudioTimeStampFlags, kAudioFormatFlagIsFloat,
};
use objc2_core_foundation::{CFRetained, CFString};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{ffi::c_void, ptr::NonNull};

/// A microphone that the owner can choose. The ID stays the same when it is unplugged and comes back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;
const DOING: &str = "read the microphone";

fn address(selector: AudioObjectPropertySelector, scope: AudioObjectPropertyScope) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain }
}

fn check(doing: &'static str, code: i32) -> Result<(), Error> {
    if code == 0 { Ok(()) } else { Err(Error::Os { doing, code }) }
}

/// Reads a list of plain values.
///
/// # Safety
/// `T` has to be the type that Core Audio documents for this property, and any bytes have to be a valid `T`.
unsafe fn list<T: Copy>(
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    scope: AudioObjectPropertyScope,
) -> Result<Vec<T>, Error> {
    let mut address = address(selector, scope);
    let address = NonNull::from(&mut address);
    let mut size = 0u32;
    // SAFETY: both pointers are to values on our stack.
    check(DOING, unsafe {
        AudioObjectGetPropertyDataSize(object, address, 0, std::ptr::null(), NonNull::from(&mut size))
    })?;
    let mut values = Vec::<T>::with_capacity(size as usize / size_of::<T>());
    let mut size = (values.capacity().min(size as usize / size_of::<T>()) * size_of::<T>()) as u32;
    let out = NonNull::new(values.as_mut_ptr().cast::<c_void>()).expect("a vector's pointer is never null");
    // SAFETY: `size` is the room in `values`, and Core Audio changes it to what it filled.
    unsafe {
        check(DOING, AudioObjectGetPropertyData(object, address, 0, std::ptr::null(), NonNull::from(&mut size), out))?;
        values.set_len(size as usize / size_of::<T>());
    }
    Ok(values)
}

/// Reads one plain value.
///
/// # Safety
/// As for [`list`].
unsafe fn one<T: Copy>(
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    scope: AudioObjectPropertyScope,
) -> Result<T, Error> {
    // SAFETY: the caller promises it.
    unsafe { list::<T>(object, selector, scope) }?.first().copied().ok_or(Error::Os { doing: DOING, code: 0 })
}

fn text(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Result<String, Error> {
    // SAFETY: only used for names and IDs, which are texts that the caller has to release.
    let text = unsafe { one::<*mut CFString>(object, selector, kAudioObjectPropertyScopeGlobal) }?;
    let text = NonNull::new(text).ok_or(Error::Os { doing: DOING, code: 0 })?;
    // SAFETY: as above, so it is ours.
    Ok(unsafe { CFRetained::from_raw(text) }.to_string())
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
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub device: AudioObjectID,
    pub name: String,
    pub rate: f64,
    pub channels: u32,
}

/// The chosen device when it is there, or else the Mac's default input.
pub fn find(chosen: Option<&str>) -> Option<Setup> {
    let is_chosen = |device: &AudioObjectID| {
        chosen.is_some_and(|id| text(*device, kAudioDevicePropertyDeviceUID).is_ok_and(|found| found == id))
    };
    let chosen = chosen.and_then(|_| all().into_iter().find(is_chosen));
    // SAFETY: the property is one object ID, and it is 0 when there is no microphone.
    let default = || unsafe {
        one::<AudioObjectID>(SYSTEM, kAudioHardwarePropertyDefaultInputDevice, kAudioObjectPropertyScopeGlobal).ok()
    };
    let device = chosen.or_else(default).filter(|device| *device != kAudioObjectUnknown)?;
    // SAFETY: the property is this description.
    let format: AudioStreamBasicDescription =
        unsafe { one(device, kAudioDevicePropertyStreamFormat, kAudioObjectPropertyScopeInput) }.ok()?;
    let is_float = format.mFormatFlags & kAudioFormatFlagIsFloat != 0 && format.mBitsPerChannel == 32;
    let name = text(device, kAudioObjectPropertyName).ok()?;
    (is_float && format.mSampleRate > 0.).then_some(Setup {
        device,
        name,
        rate: format.mSampleRate,
        channels: format.mChannelsPerFrame,
    })
}

unsafe extern "C" {
    safe fn clock_gettime_nsec_np(clock: libc::clockid_t) -> u64;
}

/// Now, in nanoseconds on the clock that also runs while the Mac sleeps.
pub fn now() -> u64 {
    clock_gettime_nsec_np(libc::CLOCK_MONOTONIC_RAW)
}

/// Core Audio's clock stands still while the Mac sleeps, so the time slept so far is added.
fn with_sleep(host_time: u64) -> u64 {
    let slept = now().saturating_sub(clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW));
    // SAFETY: a calculation. Neither this nor the clocks block, so the callback may use them.
    unsafe { AudioConvertHostTimeToNanos(host_time) + slept }
}

struct Header {
    time: u64,
    channels: usize,
    samples: usize,
}

/// The end where a device's callback puts its samples. When it is full, a packet is dropped whole, and its time shows
/// the gap.
pub struct Inlet {
    samples: Producer<f32>,
    headers: Producer<Header>,
}

/// The end where they come out, in order.
pub struct Outlet {
    samples: Consumer<f32>,
    headers: Consumer<Header>,
    rate: f64,
    packet: Vec<f32>,
}

pub fn pipe(rate: f64) -> (Inlet, Outlet) {
    // Five seconds of 48 kHz mono, while it is emptied 50 times a second.
    let (samples, samples_out) = RingBuffer::new(1 << 18);
    let (headers, headers_out) = RingBuffer::new(1 << 10);
    (Inlet { samples, headers }, Outlet { samples: samples_out, headers: headers_out, rate, packet: Vec::new() })
}

impl Outlet {
    pub fn empty(&mut self, mut on_packet: impl FnMut(&Packet)) {
        while let Ok(header) = self.headers.pop() {
            self.packet.resize(header.samples, 0.);
            // The samples go in before their header.
            self.samples.pop_entire_slice(&mut self.packet).expect("a header comes after its samples");
            on_packet(&Packet { time: header.time, rate: self.rate, channels: header.channels, samples: &self.packet });
        }
    }
}

/// What Core Audio calls with new samples, on its own thread with a deadline. It only copies.
///
/// # Safety
/// `inlet` has to be an [`Inlet`] that nothing else uses during the call.
pub unsafe extern "C-unwind" fn take(
    _: AudioObjectID,
    _: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    heard: NonNull<AudioTimeStamp>,
    _: NonNull<AudioBufferList>,
    _: NonNull<AudioTimeStamp>,
    inlet: *mut c_void,
) -> i32 {
    // SAFETY: the caller promises it for `inlet`. Core Audio keeps the other two alive during the call.
    let (inlet, input, heard) = unsafe { (&mut *inlet.cast::<Inlet>(), input.as_ref(), heard.as_ref()) };
    // A device with more streams has its microphone in the first one.
    let [buffer] = input.mBuffers;
    if input.mNumberBuffers == 0 || buffer.mData.is_null() || buffer.mNumberChannels == 0 {
        return 0;
    }
    // SAFETY: `find` checked that the device gives 32-bit floats, and the size is that of the buffer.
    let samples = unsafe { std::slice::from_raw_parts(buffer.mData.cast::<f32>(), buffer.mDataByteSize as usize / 4) };
    let has_time = heard.mFlags.contains(AudioTimeStampFlags::HostTimeValid);
    let time = if has_time { with_sleep(heard.mHostTime) } else { now() };
    if !inlet.headers.is_full() && inlet.samples.push_entire_slice(samples).is_ok() {
        let header = Header { time, channels: buffer.mNumberChannels as usize, samples: samples.len() };
        // There is room, because only this thread adds any.
        let _ = inlet.headers.push(header);
    }
    0
}

/// A device that is delivering. It stops when dropped.
pub struct Stream {
    device: AudioObjectID,
    callback: AudioDeviceIOProcID,
    inlet: *mut Inlet,
}

impl Stream {
    /// Never changes the device's rate or takes it for itself, so other apps notice nothing.
    pub fn open(setup: &Setup, inlet: Inlet) -> Result<Self, Error> {
        let inlet = Box::into_raw(Box::new(inlet));
        let mut stream = Self { device: setup.device, callback: None, inlet };
        // SAFETY: `inlet` stays alive until `drop` has stopped the callback, and `take` has the right type.
        unsafe {
            let out = NonNull::from(&mut stream.callback);
            check("open the microphone", AudioDeviceCreateIOProcID(setup.device, Some(take), inlet.cast(), out))?;
            check("start the microphone", AudioDeviceStart(setup.device, stream.callback))?;
        }
        Ok(stream)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: stopping waits for a callback that is running, so after it nothing uses `inlet` any more. A device
        // that is gone refuses both calls, and it no longer calls back either.
        unsafe {
            if self.callback.is_some() {
                AudioDeviceStop(self.device, self.callback);
                AudioDeviceDestroyIOProcID(self.device, self.callback);
            }
            drop(Box::from_raw(self.inlet));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use objc2_core_audio_types::AudioBuffer;

    /// Calls `take` the way Core Audio does. `time` is in nanoseconds on [`now`]'s clock.
    pub fn deliver(inlet: &mut Inlet, time: u64, channels: u32, samples: &mut [f32]) {
        // SAFETY: all zeros is valid for these plain C structures, and every pointer is to something on our stack.
        unsafe {
            let mut heard: AudioTimeStamp = std::mem::zeroed();
            let slept = now() - clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW);
            heard.mHostTime = AudioConvertNanosToHostTime(time - slept);
            heard.mFlags = AudioTimeStampFlags::HostTimeValid;
            let (size, data) = (size_of_val(samples) as u32, samples.as_mut_ptr().cast());
            let buffer = AudioBuffer { mNumberChannels: channels, mDataByteSize: size, mData: data };
            let mut list = AudioBufferList { mNumberBuffers: 1, mBuffers: [buffer] };
            let (time, list) = (NonNull::from(&mut heard), NonNull::from(&mut list));
            take(0, time, list, time, list, time, (&raw mut *inlet).cast());
        }
    }

    #[test]
    fn a_full_pipe_drops_whole_packets_and_goes_on() {
        let (mut inlet, mut outlet) = pipe(48_000.);
        let mut packet = vec![0.25; 100_000];
        for time in 1..=4 {
            deliver(&mut inlet, now() + time * 1_000_000_000, 1, &mut packet);
        }
        let mut sizes = Vec::new();
        outlet.empty(|packet| sizes.push(packet.samples.len()));
        assert_eq!(sizes, [100_000, 100_000]);
        deliver(&mut inlet, now(), 2, &mut packet[..8]);
        outlet.empty(|packet| assert_eq!((packet.samples.len(), packet.channels), (8, 2)));
    }
}
