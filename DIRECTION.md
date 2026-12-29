# Steno

Steno is one app for autocomplete, dictation and call transcription. The three share models, accounts and clean-up, so Steno builds those once. The owner uses it first; a public release comes later.

## Current state

Planning. The issue labelled `wayfinder:map` holds the open decisions. It ends in build plans for the Engine, Talk, Call and Tab.

## Direction

### App

- Steno is one Rust app with a GPUI interface, built on GPUI Kit. It is not a web view.
- One local Engine serves all three Modes.
- The build order is Talk, then Call, then Tab. Talk proves the mic, local model, clean-up and text insertion. Call builds on it.
- Tab replaces StenoTab, the Swift autocomplete app. StenoTab stays as it is until Tab can take over.
- Steno's settings window and menu bar menu start as copies of StenoTab's, rebuilt in GPUI. Menu items show their current state.
- macOS on Apple Silicon comes first. Windows and Linux follow, so platform code stays behind a clear boundary.
- From macOS 27.3 an app can't ask for control of other apps with a pop-up. Steno opens the right settings pane and guides the owner through adding it.
- The full Mac app is a direct download. The Mac App Store requires Apple's sandbox, which blocks the accessibility access Tab needs.
- The iPhone app ships in the App Store and shares Steno's Rust core.

### iPhone

- The first version is dictation for notes: the owner speaks, and a cleaned note lands in Obsidian or Apple Notes.
- The Action button is the main way to start a note, from any app and without opening Steno. This still needs a test on a real iPhone.
- An Obsidian community plugin puts the text at the cursor. Apple Notes has no known plugin system, so Shortcuts adds the text to the end of a chosen note.
- The Steno app does the recording, because an Obsidian plugin stops recording when the phone locks or Obsidian leaves the screen.
- In-person Calls, synced transcripts and a dictation keyboard with swipe typing come after that.
- The iPhone app does not record phone or video calls, because iOS gives other apps silence during them.
- What Steno learns syncs between devices with end-to-end encryption. What the iPhone keyboard learns stays with that keyboard, because App Store rules limit how a keyboard uses what people type.
- The platform findings are in [issue 24](https://github.com/mia-cx/steno/issues/24).

### Models

- Everything is local unless the owner picks a cloud model.
- Every Stage has its own setting, such as local transcription with cloud Artifacts.
- Local speech and text models run from GGUF files, with many models to choose from. Apple Silicon is supported from the start.
- Cloud models are reached with the owner's API key, or through a Harness such as Claude Code, Codex or T3 Code.
- Steno drives a Harness the way T3 Code does: it sends context and prompts to the installed tool and never handles its Claude or ChatGPT login.
- T3 Code is a full Harness. Steno starts a thread in the picked project, or a scratch thread without one, and picks its model and permission mode. The owner approves Steno once inside T3 Code.
- Dutch and English come first, including both in one conversation. German, French, Mandarin and Japanese get tested later.

### Call

- A Call records the mic and one chosen app, such as MiCollab, Teams or Discord. A mic-only Call covers in-person conversations.
- Speakers come from separate audio streams where the app offers them, and from voice separation elsewhere.
- Discord servers use a bot hosted on Textile, which already sends each Speaker's audio separately. Discord audio passes through Textile and is not stored there.
- Steno tells the people in a Discord channel, in its own words, that it records and how long it keeps things. That message replaces Textile's default notice, and Textile's terms will require it to be truthful and verifiable ([Textile issue 249](https://github.com/mia-cx/textile/issues/249)).
- The Call window is made of panes that dock, split and stack as tabs, like Ditherette's.
- It shows the transcript with a switch between raw and cleaned, live Notes, and Artifacts.
- The Raw Transcript never changes. The Cleaned Transcript keeps every turn. Notes and Artifacts settle contradictions.
- The owner or the agent can start an Artifact during a Call. Each one gets a last pass against the full transcript afterwards.
- An agent reads the transcript, the Notes and one project folder picked for the Call. It is asked for drafts only. Saving to a repo, filing issues or sending waits for a click.
- Call audio is deleted after 30 days. Transcripts stay.

### Talk

- One person speaks, and Steno inserts cleaned text in whichever app has the cursor.

## Prior art to borrow from

- [Anarlog](https://github.com/fastrepl/anarlog) (MIT, Rust and GPUI): recording and transcription code. Its `tools/meeting-capture` helper records the mic and one chosen app. It knows two audio channels, so it does not cover separate Speakers.
- [Handy](https://github.com/cjpais/Handy) (MIT): offline dictation.
- [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp) (MIT): GGUF speech models with Rust bindings.
