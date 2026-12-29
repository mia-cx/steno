//! The way from a device's callback to the rest of Steno.
use super::{core_audio::check, track::Packet};
use crate::Error;
use objc2_core_audio::*;
use objc2_core_audio_types::{AudioBufferList, AudioTimeStamp, AudioTimeStampFlags};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{ffi::c_void, ptr::NonNull};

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
    /// Gives every packet, until the callback says no. Says whether nothing is left.
    pub fn empty(&mut self, mut on_packet: impl FnMut(&Packet) -> bool) -> bool {
        while let Ok(header) = self.headers.pop() {
            self.packet.resize(header.samples, 0.);
            // The samples go in before their header.
            self.samples.pop_entire_slice(&mut self.packet).expect("a header comes after its samples");
            let (time, channels) = (header.time, header.channels);
            if !on_packet(&Packet { time, rate: self.rate, channels, samples: &self.packet }) {
                return self.headers.is_empty();
            }
        }
        true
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
    // SAFETY: `input_format` checked that the device gives 32-bit floats, and the size is that of the buffer.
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

// SAFETY: only `drop` uses the pointer, and it waits for the callback first. Core Audio takes calls on any thread.
unsafe impl Send for Stream {}

impl Stream {
    /// Never changes the device's rate or takes it for itself, so other apps notice nothing. The device has to deliver
    /// 32-bit floats, as [`input_format`](super::core_audio::input_format) checks.
    pub fn open(device: AudioObjectID, rate: f64) -> Result<(Self, Outlet), Error> {
        let (inlet, outlet) = pipe(rate);
        let inlet = Box::into_raw(Box::new(inlet));
        let mut stream = Self { device, callback: None, inlet };
        // SAFETY: `inlet` stays alive until `drop` has stopped the callback, and `take` has the right type.
        unsafe {
            let out = NonNull::from(&mut stream.callback);
            check("open a sound device", AudioDeviceCreateIOProcID(device, Some(take), inlet.cast(), out))?;
            check("start a sound device", AudioDeviceStart(device, stream.callback))?;
        }
        Ok((stream, outlet))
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
        outlet.empty(|packet| {
            sizes.push(packet.samples.len());
            true
        });
        assert_eq!(sizes, [100_000, 100_000]);
        deliver(&mut inlet, now(), 2, &mut packet[..8]);
        outlet.empty(|packet| (packet.samples.len(), packet.channels) == (8, 2) || panic!("another packet"));
    }
}
