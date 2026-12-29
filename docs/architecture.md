# Architecture

What the code looks like, and which part does what. [DIRECTION.md](../DIRECTION.md) says why, and [CONTEXT.md](../CONTEXT.md) holds the terms.

## Crates

| Crate | Does | Runs on |
| --- | --- | --- |
| `steno-core` | Transcripts, word lists, clean-up rules, turns, the flow of Talk and Call. No I/O. | everywhere, iPhone too |
| `steno-redact` | Finds and hides private details before text goes to a cloud model, and puts them back. | everywhere |
| `steno-store` | The encrypted database, settings, how long things are kept, Markdown files of Calls. | everywhere |
| `steno-text` | Text models: llama servers, cloud APIs and Harnesses. | everywhere |
| `steno-tab` | What Tab suggests, from the text around the cursor to a cleaned suggestion. No I/O. | everywhere |
| `steno-speech` | Speech models in a helper process, and the client that starts it. Model downloads. | Mac first |
| `steno-mac` | Everything macOS: other apps' text fields, shortcuts, clipboard, audio, permissions, Apple's own model. | Mac |
| `steno` | The app: windows, menu bar, and the Engine that joins the parts above. | Mac first |

`apps/iphone` is the iPhone app and `apps/obsidian` the Obsidian plugin.

## Rules

- The app depends on every crate. Crates depend on `steno-core` at most, so each one can be built and tested alone.
- `steno-core`, `steno-redact` and `steno-tab` take text or numbers and return them. They don't read files, the clock or the network.
- Only `steno-mac` and `steno` hold macOS code. Another platform gets its own crate beside `steno-mac`.
- Speech models run in the helper process, never in the app. When the helper crashes, the recording goes on, and the client starts it again and sends the audio that was not transcribed yet.
- Audio is mono `f32` at 16 kHz everywhere, except in the code that talks to a device.
- One error type per crate, with `thiserror`. The app decides what to show.
- Logs never hold what somebody typed or said, or the names of windows.

## Building

- `scripts/cargo` runs cargo. On the Mac it allows one build at a time with 4 jobs, and stops when the disk is nearly full. Never call `cargo build` directly there.
- `scripts/check` runs the format check, clippy and the tests. It has to pass before a merge. Name a crate to check only that one.
