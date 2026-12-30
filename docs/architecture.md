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
| `steno-notes` | What a text model sees of a Call, and what its answers change in the Notes, drafts and whiteboards. No I/O and no clock. | everywhere |
| `steno-discord` | Everybody's sound in a Discord voice channel, one Source per person, through a bot at Textile. Tells the channel that it is recorded. | everywhere |
| `steno-speech` | Speech models in a helper process, and the client that starts it. Model downloads. | Mac first |
| `steno-mac` | Everything macOS: other apps' text fields, shortcuts, clipboard, audio, permissions, Apple's own model. | Mac |
| `steno` | The app: windows, menu bar, and the Engine that joins the parts above. | Mac first |

`apps/iphone` is the iPhone app, `apps/obsidian` the Obsidian plugin and `apps/discord` the Discord bot.

## Rules

- The app depends on every crate. Crates depend on `steno-core` at most, so each one can be built and tested alone.
- `steno-core`, `steno-redact`, `steno-tab` and `steno-notes` take text or numbers and return them. They don't read files, the clock or the network.
- Only `steno-mac` and `steno` hold macOS code. Another platform gets its own crate beside `steno-mac`.
- One error type per crate, with `thiserror`. The app decides what to show.
- Logs never hold what somebody typed or said, or the names of windows.

## Time and names

- A moment is a whole number of samples at 16 kHz since the recording began. Seconds exist only where a person reads them.
- A Call has one or more Sources, and each Source has its own transcript and its own words that can still change. The Call's transcript is all finished turns together, sorted by when they start.
- A turn and a Speaker carry the Source they belong to, and keep their identity when somebody renames, merges or sorts them. Notes and the Cleaned Transcript point to turns by that identity.

## Audio

- One piece of code reads the microphone, for Talk and Call together. It keeps the device's own format and timestamps until the channels are mixed and the rate is changed. What comes out is mono `f32` at 16 kHz, and that is what speech models hear.
- The callback of a device only copies samples. Models, files and memory allocation happen elsewhere.
- Muted speech is left out before anything of a Call is written, also to recovery files. Talk still gets it.
- Audio goes to disk before it goes to a model.

## Recovery

- Speech models run in a helper process, never in the app. The app talks to it over the helper's own stdin and stdout.
- A live model starts afresh every now and then: at a pause, or after a longest time. Everything before that moment is final, silence included. That moment is the only place to resume from.
- When the helper dies or hangs, its client starts it again, sends the audio since that moment once more, and drops the words that the app already has. The app sees a delay and nothing else.
- When the app dies, the recording on disk is whole up to the last few seconds, and the database holds the final words and the moment to resume from. The next start continues from there and marks the real gap.
- Speaker numbers only mean something within one run of the model. After a restart they are matched on the audio that both runs heard.

## Memory

- When memory runs short, recording goes first, then speech, then clean-up. Notes wait and Tab pauses. Steno never stops a model server that it didn't start.

## Writing into other apps

- The destination is fixed when Talk starts or a suggestion shows. Right before writing, the app, the field, the selection and the password check have to be the same still.
- Writing ends as confirmed, refused or uncertain. An uncertain result offers Copy and never writes a second time. Tab only learns from confirmed ones.

## Private text

- Everything that goes to a cloud model or a Harness passes `steno-redact` first: transcript, dictionary, examples, attachments and earlier messages. A Harness never gets a path to the original text.
- A store that exists but whose key is missing or wrong stays untouched. A new key is made only for a new store.

## Building

- `scripts/cargo` runs cargo. On the Mac it allows one build at a time with 4 jobs, and stops when the disk is nearly full. Never call `cargo build` directly there.
- `scripts/check` runs the format check, clippy and the tests. It has to pass before a merge. Name a crate to check only that one.
