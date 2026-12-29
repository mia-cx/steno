//! Taps a real program: a second process of this test, which plays a tone at -80 dB that nobody can hear.
//!
//! macOS asks the owner the first time that a program records another one. No test may cause that question, so this only
//! runs where the answer is yes already, and otherwise doesn't even start the player. To allow it, open the page for
//! system audio in Privacy & Security and add the terminal.
use objc2_core_audio::*;
use objc2_core_audio_types::{AudioBufferList, AudioTimeStamp};
use std::{
    ffi::c_void,
    process::{Command, ExitCode},
    ptr::NonNull,
    sync::mpsc,
    time::{Duration, Instant},
};
use steno_mac::{
    call::hear_process,
    microphone::Event,
    permissions::{AppSound, Permissions},
};

const VOLUME: f32 = 1e-4;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("player") {
        play();
        return ExitCode::SUCCESS;
    }
    let allowed = Permissions::now().app_sound;
    if allowed != AppSound::Allowed {
        println!("SKIP a real tap, because this terminal may not record what apps play: {allowed:?}");
        return ExitCode::SUCCESS;
    }
    let mut player =
        Command::new(std::env::current_exe().expect("own path")).arg("player").spawn().expect("a second process");
    let level = hear(player.id() as i32);
    let _ = player.kill();
    let _ = player.wait();
    let is_right = level.is_some_and(|level| (VOLUME * 0.5..VOLUME).contains(&level));
    println!("{} a real program is heard, at a level of {level:?}", if is_right { "PASS" } else { "FAIL" });
    if is_right { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// The level of the first sound that lasts for a second.
fn hear(pid: i32) -> Option<f32> {
    let (send, events) = mpsc::channel();
    let _hearing = hear_process(pid, move |event| {
        let _ = send.send(event);
    })
    .expect("the permission is there");
    let end = Instant::now() + Duration::from_secs(10);
    let (mut energy, mut count) = (0f32, 0);
    while count < 16_000 {
        let event = events.recv_timeout(end.saturating_duration_since(Instant::now())).ok()?;
        if let Event::Audio(chunk) = event
            && chunk.level() > 0.
        {
            energy += chunk.samples.iter().map(|sample| sample * sample).sum::<f32>();
            count += chunk.samples.len();
        }
    }
    Some((energy / count as f32).sqrt())
}

/// Plays on the Mac's output for as long as this process lives, but no longer than the test needs.
fn play() {
    let mut device: AudioObjectID = 0;
    let mut size = size_of_val(&device) as u32;
    let mut address = AudioObjectPropertyAddress {
        mSelector: kAudioHardwarePropertyDefaultOutputDevice,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut callback: AudioDeviceIOProcID = None;
    // SAFETY: every pointer is to a value on our stack, and the callback uses nothing of ours.
    unsafe {
        let (address, out) = (NonNull::from(&mut address), NonNull::from(&mut device).cast());
        let system = kAudioObjectSystemObject as u32;
        AudioObjectGetPropertyData(system, address, 0, std::ptr::null(), NonNull::from(&mut size), out);
        AudioDeviceCreateIOProcID(device, Some(tone), std::ptr::null_mut(), NonNull::from(&mut callback));
        AudioDeviceStart(device, callback);
    }
    std::thread::sleep(Duration::from_secs(12));
}

/// Fills every channel with a low tone, by the device's own count of samples.
unsafe extern "C-unwind" fn tone(
    _: AudioObjectID,
    _: NonNull<AudioTimeStamp>,
    _: NonNull<AudioBufferList>,
    _: NonNull<AudioTimeStamp>,
    output: NonNull<AudioBufferList>,
    when: NonNull<AudioTimeStamp>,
    _: *mut c_void,
) -> i32 {
    // SAFETY: Core Audio gives room for as many 32-bit floats as it says.
    unsafe {
        let buffer = output.as_ref().mBuffers[0];
        let samples = std::slice::from_raw_parts_mut(buffer.mData.cast::<f32>(), buffer.mDataByteSize as usize / 4);
        let start = when.as_ref().mSampleTime;
        for (n, frame) in samples.chunks_mut(buffer.mNumberChannels as usize).enumerate() {
            frame.fill(((start + n as f64) * 0.04).sin() as f32 * VOLUME);
        }
    }
    0
}
