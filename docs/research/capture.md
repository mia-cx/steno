# Recording the mic and one chosen app on macOS, from Rust

Researched 2026-12-25 from source code, Apple's docs and headers, and bug reports. Nothing was built or run.

## Answer

- **App:** a Core Audio process tap on the chosen app and all its helper processes, called from Rust through the `cidre` crate.
- **Mic:** read the input device directly, with no Apple voice processing. Keep it as its own Source.
- **Time:** place both Sources on the Mac's host clock. Correct slow drift by nudging the resampler.
- **Echo:** save both Sources raw. Remove echo in Rust with `sonora-aec3`, using the app Source as the reference.
- **Disk:** append 32-bit float audio every second, plus a small journal. Compress after the Call.
- **Start from:** Anarlog's new `tools/meeting-capture`, a Swift helper that already records one app and the mic (MIT). Port its logic to Rust.
- **Lowest version:** the API needs macOS 14.2. I recommend macOS 15 for Call.
- **Biggest risk:** while a call app uses Apple's voice processing, a MacBook's built-in mic can reach Steno 26 to 53 dB too quiet, or silent.

Marks: **[source]** read in source or a header. **[docs]** documented by the vendor. **[report]** another developer's test or bug report. **[inferred]** my conclusion.

## The seven points

| # | Point | Recommended route |
|---|---|---|
| 1 | Recording one app | Process tap. Not ScreenCaptureKit, which needs screen recording permission. |
| 2 | Helper processes | Tap every audio process whose parent chain or "responsible" process is the chosen app. Update the running tap when the process list changes. |
| 3 | Device changes, rates, sleep | Keep the output device out of the tap. Rebuild a Source when its device, rate or audio service changes, or when it stalls. Fill gaps with silence. Never end the Call. |
| 4 | Staying in time | Host timestamps on every buffer. Smooth resampler correction, with a hard re-anchor only for real gaps. |
| 5 | Echo | Software removal in Rust, on a copy. Apple's voice processing stays off. |
| 6 | Disturbing the call | Taps are unmuted, and mics are shared. Steno never changes device settings. Boost a quiet mic before any 16-bit step. |
| 7 | Crash safety | Append-only float files with an open-ended header, a journal, and a disk sync every 5 seconds. |

## 1. Process taps

**How it works**

- A tap is an input stream that mixes the output of the processes you list ([docs][tapdesc]). [docs]
- You put the tap in a private aggregate device and read it like a mic ([Apple sample][sample]). [docs]
- The app keeps playing normally when the tap's mute setting is "unmuted" ([header][catap]). [source]

**Lowest version: 14.2, not 14.4**

- Apple's docs and header both say 14.2 for [creating a tap][createtap] and for the [permission text][usage] ([header][tapping]). [docs] [source]
- Chromium also turns taps on from 14.2 ([source][crswitch]). [source]
- 14.4 comes from [AudioCap][audiocap] and [flexaudio's version check][flexversion]. I found no Apple source for it.

**Why I recommend macOS 15 for Call**

- Chromium notes that taps on macOS 14 do not handle sample rate mismatches, and that macOS 15 fixes it ([source][crcatap]). [source]
- One macOS 14.6.1 user got no audio at all when a browser's video helper was in the tap. The developer could not reproduce it on 26 or 27 ([issue 791][mt791]). [report]
- Anarlog's helper requires macOS 15 ([README][mcreadme]). [source]

**Permission**

- Steno needs two texts in its `Info.plist`: `NSMicrophoneUsageDescription` and `NSAudioCaptureUsageDescription`.
- macOS asks for system audio the first time recording starts from a device that holds a tap ([docs][sample]). [docs]
- Starting can block while that prompt is open. One test waited 90 seconds ([findings][samfind]). Start off the main thread. [report]
- There is no public call to check the permission ([AudioCap][audiocap]). Without it, a tap runs and returns silence ([AudioSplit][audiosplit]). [report]
- Chromium has a public workaround: read the tap's description and write it back. If that fails, it reports missing permission ([source][crcatap]). Copy this. [source]
- Taps reportedly do not work in the App Sandbox, so plan on a direct download, not the Mac App Store ([AudioSplit][audiosplit]). [report]

**Compared with ScreenCaptureKit**

| | Process tap | ScreenCaptureKit |
|---|---|---|
| Lowest version for audio | 14.2 | [13.0][sckaudio]; mic from [15.0][sckmic] |
| Permission | System audio only | Screen recording |
| Repeat prompts | None found in my sources | [Monthly since macOS 15][monthly] |
| Choosing an app | By process | By [app and its windows][sckfilter] on a display |
| Helper processes | You find them | Not documented; I found no test |

Chromium switched its ScreenCaptureKit audio route off from macOS 15 "due to problems with permission prompt" ([source][crswitch]). [source]

## 2. Helper processes

**What each app does**

| App | What plays the sound | Evidence |
|---|---|---|
| Chrome | One audio helper for all tabs, a child of Chrome | [findings][samfind] [report] |
| Safari | `com.apple.WebKit.GPU`, started by the system, not by Safari | [AudioSplit][audiosplit] [report] |
| Teams | `ModuleHost`, or sometimes the main process | [LokalBot 601][lb601], [Pipit 239][pipit] [report] |
| Discord, MiCollab | Not confirmed | Test on the Mac |

**The rule**

1. List Core Audio's process objects (`kAudioHardwarePropertyProcessObjectList`).
2. Keep a process if it is the app, or if its parent chain leads to the app. Anarlog does this ([CallAudio.swift][callaudio]). [source]
3. Also keep it if macOS names the app as its "responsible" process. This is what catches Safari ([BarTune 475][bartune]). [report]
4. Listen for changes to the list and update the running tap in place. Helpers that start mid-call then join without a gap ([CallAudio.swift][callaudio]). [source]

Anarlog does only steps 1, 2 and 4, so it would miss Safari. [inferred]

**Things to know**

- Step 3 uses `responsibility_get_pid_responsible_for_pid`. Apple does not document it, but Chromium calls it too ([source][crresp]). Look it up at run time, and fall back to step 2 if it is gone. [source]
- Tap all matching processes, silent ones included. Picking only the one playing now caused missed Teams audio in [LokalBot][lb601]. [report]
- macOS 26 can tap by bundle ID ([docs][bundleids]). Do not rely on it: in one test it caught Chrome's helper but never Safari's ([findings][samfind]). [report]
- macOS 26 can also restore a tapped app after it restarts ([docs][restore]). One test found this on by default ([findings][samfind]). On macOS 15, find the app again by bundle ID. [report]
- **A browser Call records every tab.** Chrome sends all tabs through one process, so a tap cannot separate the call tab from a music tab. [inferred]

## 3. Device changes, sample rates and sleep

**App Source**

- Put only the tap in the aggregate device, never the output device. Switching outputs then removes nothing underneath it ([CallAudio.swift][callaudio]). [source]
- This also avoids a known bug. One recorder read an audio interface's input instead of the tap, because the output device was in the aggregate ([issue 699][mt699]). The developer believes this is the cause; it was not confirmed on that Mac. [report]
- Rebuild the tap on a new default output, a changed tap format, or an audio service restart ([CallAudio.swift][callaudio]). [source]
- Rebuild it too if it goes quiet for 3 seconds while its processes still play. Anarlog checks this twice a second. [source]
- A tap sends no buffers until something plays ([findings][samfind]). No buffers at the start is normal, not a fault. [report]

**Mic Source**

- Follow the Mac's default input unless the owner picked a mic. [inferred]
- AirPods can change rate when they switch between music and call mode. Read the rate again on every rebuild ([VoiceMicrophone.swift][voicemic]). [source]
- Rebuild if no buffers arrive for 2 seconds. A working mic sends buffers even in a silent room. [source]
- Much of Anarlog's mic code works around `AVAudioEngine`, which moves devices by itself and throws errors Swift cannot catch ([guard][guard]). Reading the device directly should avoid most of that. [inferred]

**Sleep**

- The host clock stops while the Mac sleeps ([docs][machabs]). Audio times would skip the sleep, and clock times would be wrong after it. [docs]
- I found no sleep handling in Anarlog's helper files. [source]
- During a Call, hold a "no idle sleep" request. Closing the lid still sleeps the Mac ([docs][nosleep]). [docs]
- On [sleep][willsleep], sync the files. On [wake][didwake], rebuild both Sources and write a journal line with the sleep length, taken from a [clock that keeps running][machcont]. [inferred]

**The two Anarlog issues**

- [4276][i4276]: device switches used up a limited restart count, and an auto-stop feature read them as the end of the meeting. Both were fixed. Lesson: never limit retries, and never end a Call because a device changed.
- [4846][i4846]: closed, with no cause given in the comments. Later comments report stops outside Discord too, so it may not be about Discord.

## 4. Keeping the Sources in time

- Mic and output devices run on their own clocks. A 50 parts per million error adds up to 360 ms over two hours. [inferred]
- Every buffer arrives with a host time. Use it, never the time the callback ran ([Timeline.swift][timeline]). [source]
- Anarlog places samples by count and jumps back to host time once it is 5 ms off. Gaps become silence ([AudioTrack.swift][audiotrack]). The error stays bounded for any length of Call. [source]
- That is enough for transcripts. But a 5 ms jump may upset echo removal, which has learned the old delay. [inferred]
- So correct small drift smoothly. The [`rubato`][rubato] resampler can change its ratio while running ([source][rubatosrc]). Jump only for real gaps. [source]
- Write 48 kHz to disk, and make 16 kHz mono copies for the speech models.
- The speech model finding still applies: two live Sources need two loaded copies of a live model.

## 5. Echo

| | Apple's voice processing | Software removal in Rust |
|---|---|---|
| Quality | Tuned by Apple for its hardware | Good, needs testing in real rooms |
| Other sound | Lowers it. Anarlog measured the call 8 dB quieter at the lowest setting | Untouched |
| Turning that off | [No public way][mcreadme]; the API offers only [levels][duck] | Not needed |
| Effect on the call app | Reports of [worse outgoing sound][vela8] | None expected |
| Raw mic kept | No | Yes |
| Windows and Linux | No | Same code |

**Choose software removal**

- [`sonora-aec3`][sonora] is a pure Rust port of WebRTC's echo canceller. BSD-3-Clause, tested on Apple Silicon. [source]
- Its authors measured 13.3 microseconds for each 10 ms of 48 kHz mono on an M4 Max, with noise and volume control on ([README][sonora]). That is about 0.1% of one core. [report]
- Backup: [`webrtc-audio-processing`][tonarino] wraps the original C++ code, but needs extra build tools.
- Anarlog uses small ONNX models at 16 kHz ([crate][aec]). Check the licence of the model files before reusing them. [source]

**How to run it**

- Run it always, on headphones too. Guessing "speakers or headphones" goes wrong: Anarlog took Bluetooth speakers for headphones and recorded echo ([issue 9253][i9253]). [report]
- Keep the raw mic. If a better canceller comes along, the Call can be processed again within the 30 days.
- The reference is only the chosen app. Music from another app will stay in the mic. [inferred]

## 6. Can recording disturb the call?

**Two apps, one mic: allowed**

- A device is open to all processes unless one takes exclusive access, called hog mode ([header][hog]). [source]
- Steno must never take hog mode, change a device's rate, or change the default device. [inferred]

**The main risk: the call app can make Steno's mic nearly silent**

- When any app uses Apple's voice processing on the built-in mic, macOS gives every other app three raw, very quiet channels.
- A [Mozilla bug][moz] has measurements from an M2, M3 and M5 Mac. On the M5 the level fell from -22.8 to -71.7 dBFS. [report]
- Another recorder measured 26 to 53 dB. Saved as 16-bit, the track gave no transcript at all. With 50 dB of gain added first, word errors were close to normal ([PR 1118][mt1118]). [report]
- Exact silence has also been reported, from [converting three channels to mono][vd30] without choosing one. [report]
- A FaceTime call [stopped another recorder's mic][quill2] after 1.7 seconds, with no error. [report]

What Steno should do:

1. Read the first channel directly. Never let a converter mix three channels.
2. Keep 32-bit float all the way to disk.
3. When the built-in mic shows three channels, boost the copy sent to echo removal and speech models. Save the original.
4. Treat a changed channel count as a reason to rebuild.
5. Warn the owner when a Source stays near silent while its app is playing.

**This affects Talk too.** Dictating during a call hits the same quiet mic. Put the fix in the shared mic code, which Talk builds first.

**The other direction:** if Steno used voice processing, it could cause the same drop in the call app. That is one more reason to leave it off. [inferred]

## 7. What to write to disk

One folder per Call:

- `mic.caf` and `app.caf`: 48 kHz, mono, 32-bit float, raw.
- `journal.jsonl`: one line per event, such as start, device change, gap, sleep and stop.

Rules:

- Write the audio header with the size set to -1. The format allows this, and the data then runs to the end of the file ([CAF spec][caf]). A crash leaves a readable file. [docs]
- Append about once a second. If Steno crashes, written data stays with macOS, so at most that second is lost. [inferred]
- Call `sync_data` every 5 seconds. On Apple systems Rust turns this into a full disk flush ([source][fsync]). A power cut then loses about 5 seconds. [source]
- On the next start, a journal without a stop line means the Call was cut off. Recover it from the file length. Anarlog does this in Rust ([recovery.rs][recovery]). [source]
- Never let a slow speech model block recording. Anarlog's helper fails the capture when its reader falls behind ([README][mcreadme]). Steno should read behind from disk instead. [inferred]

Size: about 1.4 GB per Source for two hours, so 2.8 GB per Call. After the Call, compress to 24-bit FLAC, check the result, then delete the raw files. [inferred]

## What to reuse

| Code | Licence | Use |
|---|---|---|
| Anarlog [`tools/meeting-capture`][mcreadme] | MIT | **Best starting point.** Port the tap, timeline and recovery logic. Its tests list the hard cases. |
| Anarlog [`recovery.rs`][recovery] | MIT | Crash recovery, already Rust. |
| [`cidre`][cidre] 0.30.1 | MIT | Tap, aggregate device, process list, change listeners, live tap updates ([source][cidretap]). |
| [`sonora-aec3`][sonora] 0.3.0 | BSD-3-Clause | Echo removal. |
| [`rubato`][rubato] 5.1.1 | MIT or Apache-2.0 | Resampling and drift correction. |
| [`flexaudio`][flex] 0.8.2 | MIT | Read for Windows and Linux. Do not use on macOS. |

- **Licence history:** the Anarlog helper was ported from Char, which is GPL-3.0. Anarlog says the owner, Fastrepl, allowed MIT use on 2026-11-19 ([README][mcreadme]). Keep a copy of that statement with the ported code.
- **Maturity:** Anarlog's release builds do not include the helper yet, and it still lists Bluetooth, USB and input switching as unqualified ([README][mcreadme]).
- **flexaudio on macOS:** it taps exactly one process ([process.rs][flexprocess]), so it misses helpers. It also stamps buffers with the time the callback ran, not the device's time ([tap.rs][flextap]). [source]
- The `lightningrodlabs` repo is a fork. The crate comes from [`Studio-Sadola/flexaudio`][flex], which has 10 stars.

## Windows and Linux

- **Windows:** WASAPI process loopback records a process and its children, so helpers come for free. Microsoft lists build 20348 as the minimum, so in practice Windows 11 ([docs][winloop]). [docs]
- **Linux:** PipeWire streams can target one node ([docs][pipewire]). Steno would follow all of the app's output nodes and mix them. [inferred]
- Files, journal, clock logic, echo removal and drift correction can be shared. Only "open the mic", "list an app's processes" and "open the app" differ per system. [inferred]

## Test on the Mac

Do test 1 first. It decides whether the mic plan holds.

1. **Quiet mic:** for MiCollab, Teams, Discord, and Meet in Chrome and Safari, join a call on the built-in mic. Log the mic's channel count and level before, during and after. Repeat with AirPods and a USB mic.
2. **Who plays the sound:** for each app, list its audio processes with parent, responsible process and bundle ID. Discord and MiCollab are unknown.
3. **Late helpers:** start recording before the call begins, then join. Quit and reopen the app mid-Call.
4. **Device changes:** AirPods in and out, a USB headset, and a speaker chosen inside Teams that is not the Mac's default.
5. **Drift:** a two-hour recording with a click played every 10 minutes. Measure the offset between Sources.
6. **Echo:** built-in speakers at normal volume, both people talking at once. Repeat on headphones to check that removal does no harm, and on a Bluetooth speaker for its longer delay.
7. **The other side:** ask them whether anything changes when Steno starts and stops.
8. **Sleep:** close the lid for a minute mid-Call.
9. **Crash:** force quit during a Call, then recover. Also check that the next start does not hang, as [one tester saw][sam12] after a force quit.
10. **Permission:** refuse it, allow it later, and update the app. Check that Steno notices each time.

[tapdesc]: https://developer.apple.com/documentation/coreaudio/catapdescription
[sample]: https://developer.apple.com/documentation/coreaudio/capturing-system-audio-with-core-audio-taps
[createtap]: https://developer.apple.com/documentation/coreaudio/audiohardwarecreateprocesstap(_:_:)
[usage]: https://developer.apple.com/documentation/bundleresources/information-property-list/nsaudiocaptureusagedescription
[bundleids]: https://developer.apple.com/documentation/coreaudio/catapdescription/bundleids
[restore]: https://developer.apple.com/documentation/coreaudio/catapdescription/isprocessrestoreenabled
[catap]: https://github.com/alexey-lysiuk/macos-sdk/blob/896cd40df984b847d486723edce50e247385617e/MacOSX26.5.sdk/System/Library/Frameworks/CoreAudio.framework/Versions/A/Headers/CATapDescription.h
[tapping]: https://github.com/alexey-lysiuk/macos-sdk/blob/896cd40df984b847d486723edce50e247385617e/MacOSX26.5.sdk/System/Library/Frameworks/CoreAudio.framework/Versions/A/Headers/AudioHardwareTapping.h#L44
[hog]: https://github.com/alexey-lysiuk/macos-sdk/blob/896cd40df984b847d486723edce50e247385617e/MacOSX26.5.sdk/System/Library/Frameworks/CoreAudio.framework/Versions/A/Headers/AudioHardware.h#L932
[duck]: https://developer.apple.com/documentation/avfaudio/avaudioinputnode/voiceprocessingotheraudioduckingconfiguration
[sckaudio]: https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/capturesaudio
[sckmic]: https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/capturemicrophone
[sckfilter]: https://developer.apple.com/documentation/screencapturekit/sccontentfilter/init(display:including:exceptingwindows:)
[monthly]: https://9to5mac.com/2024/08/14/macos-sequoia-screen-recording-prompt-monthly/
[machabs]: https://developer.apple.com/documentation/kernel/1462446-mach_absolute_time
[machcont]: https://developer.apple.com/documentation/kernel/1646199-mach_continuous_time
[nosleep]: https://developer.apple.com/documentation/iokit/kiopmassertiontypepreventuseridlesystemsleep
[willsleep]: https://developer.apple.com/documentation/appkit/nsworkspace/willsleepnotification
[didwake]: https://developer.apple.com/documentation/appkit/nsworkspace/didwakenotification
[caf]: https://developer.apple.com/library/archive/documentation/MusicAudio/Reference/CAFSpec/CAF_spec/CAF_spec.html
[crswitch]: https://github.com/chromium/chromium/blob/e6a4439fb63574c9a44703d3cacfbf198ab0883d/media/base/media_switches.cc#L2036
[crcatap]: https://github.com/chromium/chromium/blob/e6a4439fb63574c9a44703d3cacfbf198ab0883d/media/audio/mac/catap_audio_input_stream.mm#L139
[crresp]: https://github.com/chromium/chromium/blob/e6a4439fb63574c9a44703d3cacfbf198ab0883d/base/process/process_info_mac.mm
[mcreadme]: https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/tools/meeting-capture/README.md
[callaudio]: https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/tools/meeting-capture/Sources/CaptureCore/CallAudio.swift
[voicemic]: https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/tools/meeting-capture/Sources/CaptureCore/VoiceMicrophone.swift
[audiotrack]: https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/tools/meeting-capture/Sources/CaptureCore/AudioTrack.swift
[timeline]: https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/tools/meeting-capture/Sources/CaptureCore/Timeline.swift
[guard]: https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/tools/meeting-capture/Sources/AudioEngineGuard/include/AudioEngineGuard.h
[recovery]: https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/audio-actual/src/native_meeting/recovery.rs
[aec]: https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/aec/src/onnx/model.rs
[i4276]: https://github.com/fastrepl/anarlog/issues/4276
[i4846]: https://github.com/fastrepl/anarlog/issues/4846
[i9253]: https://github.com/fastrepl/anarlog/issues/9253
[audiocap]: https://github.com/insidegui/AudioCap
[audiosplit]: https://github.com/Ramch16/AudioSplit
[samfind]: https://github.com/SamWongML/macos-audio-recording/blob/prototype/tap-browser-capture/prototypes/tap-browser-capture/FINDINGS.md
[sam12]: https://github.com/SamWongML/macos-audio-recording/issues/12
[bartune]: https://github.com/TrigrD3/bartune/pull/475
[lb601]: https://github.com/stevyhacker/LokalBot/pull/601
[pipit]: https://github.com/Neeeser/Pipit/pull/239
[mt699]: https://github.com/pasrom/meeting-transcriber/issues/699
[mt791]: https://github.com/pasrom/meeting-transcriber/issues/791
[mt1118]: https://github.com/pasrom/meeting-transcriber/pull/1118
[vd30]: https://github.com/gapsong/mac-voice-dictation/pull/30
[quill2]: https://github.com/humanitas-labs/quill/pull/2
[vela8]: https://github.com/imRahul05/vela/pull/8
[moz]: https://bugzilla.mozilla.org/show_bug.cgi?id=1896938
[cidre]: https://github.com/yury/cidre
[cidretap]: https://github.com/yury/cidre/blob/5cc2fa532d8c79176140102628ae4dd9e31c420e/cidre/src/core_audio/hardware_tapping.rs
[sonora]: https://github.com/dignifiedquire/sonora
[tonarino]: https://github.com/tonarino/webrtc-audio-processing
[rubato]: https://crates.io/crates/rubato
[rubatosrc]: https://github.com/HEnquist/rubato/blob/master/src/lib.rs
[flex]: https://github.com/Studio-Sadola/flexaudio
[flexversion]: https://github.com/lightningrodlabs/flexaudio/blob/dd3659e0baa0c62259b6b9954653db84a350cbde/crates/flexaudio-os-macos/src/version.rs
[flexprocess]: https://github.com/lightningrodlabs/flexaudio/blob/dd3659e0baa0c62259b6b9954653db84a350cbde/crates/flexaudio-os-macos/src/process.rs
[flextap]: https://github.com/lightningrodlabs/flexaudio/blob/dd3659e0baa0c62259b6b9954653db84a350cbde/crates/flexaudio-os-macos/src/tap.rs
[fsync]: https://github.com/rust-lang/rust/blob/main/library/std/src/sys/fs/unix.rs
[winloop]: https://learn.microsoft.com/en-us/windows/win32/api/audioclientactivationparams/ns-audioclientactivationparams-audioclient_process_loopback_params
[pipewire]: https://docs.pipewire.org/page_streams.html
