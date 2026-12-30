//! Questions to Core Audio, which answers about everything by number.
use crate::Error;
use objc2_core_audio::*;
use objc2_core_audio_types::{AudioStreamBasicDescription, kAudioFormatFlagIsFloat};
use objc2_core_foundation::{CFRetained, CFString};
use std::{ffi::c_void, ptr::NonNull};

pub const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;
const DOING: &str = "ask about sound";

pub fn address(selector: AudioObjectPropertySelector, scope: AudioObjectPropertyScope) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain }
}

pub fn check(doing: &'static str, code: i32) -> Result<(), Error> {
    if code == 0 { Ok(()) } else { Err(Error::Os { doing, code }) }
}

/// Reads a list of plain values.
///
/// # Safety
/// `T` has to be the type that Core Audio documents for this property, and any bytes have to be a valid `T`.
pub unsafe fn list<T: Copy>(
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
pub unsafe fn one<T: Copy>(
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    scope: AudioObjectPropertyScope,
) -> Result<T, Error> {
    // SAFETY: the caller promises it.
    unsafe { list::<T>(object, selector, scope) }?.first().copied().ok_or(Error::Os { doing: DOING, code: 0 })
}

pub fn text(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Result<String, Error> {
    // SAFETY: only used for names and IDs, which are texts that the caller has to release.
    let text = unsafe { one::<*mut CFString>(object, selector, kAudioObjectPropertyScopeGlobal) }?;
    let text = NonNull::new(text).ok_or(Error::Os { doing: DOING, code: 0 })?;
    // SAFETY: as above, so it is ours.
    Ok(unsafe { CFRetained::from_raw(text) }.to_string())
}

/// The rate and the channels that a device delivers. `None` when it delivers no 32-bit floats, which all ordinary
/// devices do.
pub fn input_format(device: AudioObjectID) -> Option<(f64, u32)> {
    // SAFETY: the property is this description.
    let format: AudioStreamBasicDescription =
        unsafe { one(device, kAudioDevicePropertyStreamFormat, kAudioObjectPropertyScopeInput) }.ok()?;
    let is_float = format.mFormatFlags & kAudioFormatFlagIsFloat != 0 && format.mBitsPerChannel == 32;
    (is_float && format.mSampleRate > 0.).then_some((format.mSampleRate, format.mChannelsPerFrame))
}

/// The device that the Mac uses for input or output. `None` when there is none.
pub fn default_device(selector: AudioObjectPropertySelector) -> Option<AudioObjectID> {
    // SAFETY: both of these properties are one object ID, and it is 0 when there is no device.
    let device = unsafe { one::<AudioObjectID>(SYSTEM, selector, kAudioObjectPropertyScopeGlobal) }.ok()?;
    (device != kAudioObjectUnknown).then_some(device)
}
