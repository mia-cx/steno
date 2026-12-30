# A Call with real models

Measured on 30 December 2026 on a base M4 with 16 GB. Two AMI meetings played at the same time and at their own speed, ES2004c as the microphone and IS1009a as the app, for ten minutes. The speech helper, Apple's model for clean-up and Ministral 3 3B (Q4_K_M) for the Notes were real. Only the sound came from files. `crates/steno/src/calls/real.rs` repeats this.

## Answer

**Everything keeps up on a Mac with 16 GB.** The words come 1.2 seconds after they were said, and the Notes grow about once a minute. The last pass over the Notes takes too long and leaves doubles.

| | |
| --- | ---: |
| Half of the words are on the screen within | 1.2 s |
| 95 of 100 words within | 2.6 s |
| First Notes | after 83 s |
| Everything done after the end of the Call | 170 s |

## Memory

The most that each part took. The Notes model itself is a file of 2.1 GB that macOS reads into memory and can drop again, so it isn't in these numbers.

| | MB |
| --- | ---: |
| The app | 114 |
| Speech helper | 467 |
| Llama server | 651 |
| Together | 1,232 |

The app was a debug build.

## The Notes

- During the Call they grew to 36 lines. Six of them were compared with the transcript: five lead to the right place, and one to 19 seconds later.
- One decision turned the meaning around: "ease of use is prioritized", where the speaker said that it comes third.
- **The last pass made 69 lines out of 39.** It reads the whole Call again and adds many lines that say the same in other words. One step that joins doubles then took 5 away. This belongs to [issue 55](https://github.com/mia-cx/steno/issues/55).
- Two meetings in one conversation are harder than any real Call. A run of 80 seconds ended with 5 lines, and was done 18 seconds after the end.

## The transcript

- The microphone is one person, "You", beside an app. The four people of ES2004c therefore all became "You" here, as they would in a real room. Such a Call has to start with only the microphone.
- The app's side got four Speakers, and IS1009a has four people. Whether each of them is the right one wasn't checked here. [Speech on the Mac](speech-on-the-mac.md) has those numbers.
- A pause of 1.5 seconds ends a turn, also in the middle of a sentence. The window shows such turns as lines under one name.

## The window

One picture of a transcript of two hours takes 0.6 ms of work while it grows and scrolls, and the longest of 600 took 0.8 ms. A screen gives 8 ms or more. This is without the time of the graphics chip.

## What may be heard

`crates/steno/src/calls/borders.rs` plays sound in which every sample says when it was made and by which side. An owner starts, mutes, dictates, ends Calls and quits at random moments, also while the disk is slow, while Steno starts again, or before Talk heard the last key. The sound comes late, and Steno is busy or dies in between. The owner writes down what they did, with their own numbers for Calls, so the test never asks Steno. Afterwards the test reads every sample on the disk and every one that a model got. Each of them has to be from a moment that the owner allowed, and what is missing has to be a gap that the transcript shows.

- 150 of these owners, for 40 seconds or more each, gave no sample outside and no hole inside. The normal test plays 20.
- Three rules were broken on purpose, one at a time, and the test noticed each: a click counts from its own moment while the disk is busy, every press of the key to talk waits for its own answer, and a Call goes on after a restart only when the owner did nothing in the meantime.
- A border takes 10 milliseconds more than the click on each side, because every device and the echo canceller blend neighbouring samples.
- The moment of a click is when Steno's window gets it from macOS. While the window is busy, that can be some milliseconds after the finger.
