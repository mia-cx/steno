# Steno

Steno is one app for autocomplete, dictation and call transcription. The three share models, accounts and clean-up, so Steno builds those once. The owner uses it first; a public release comes later.

## Current state

The owner has used Steno on the Mac since 31 December 2026. Talk, Calls and Tab pass their tests with made-up sound and fields, and real use shows what those miss. The iPhone app is on the owner's phone and hasn't been opened yet.

The parts and the rules between them are in [docs/architecture.md](docs/architecture.md), and each piece of work is an issue labelled `slice`. Product choices that the owner still has to check are in [QUESTIONS.md](QUESTIONS.md).

The drawing board is in the Call window, and the owner's agents can read Calls, add documents and draw over MCP. Next come automatic Speaker names, which need real calls. Boards in the owner's own tldraw wait for tldraw: its server only draws while the board is open in a browser, and it has to approve Steno first ([study](docs/research/tldraw.md)). For every job the owner can choose, download and delete models, and Tab reads the window around the field. What the owner notices in real use goes first. Not built yet: an app icon and updates. Training Tab on the owner's writing works on a Mac with 16 GB and helped two of three writers, but only from about 5,000 texts ([study](docs/research/training-on-the-mac.md)). So it comes later, and whether it also comes to the cloud is for the owner to decide ([issue 42](https://github.com/mia-cx/steno/issues/42)). Discord waits for two changes in Textile ([Textile issue 260](https://github.com/mia-cx/textile/issues/260)).

## Direction

### App

- Steno is one Rust app with a GPUI interface, built on GPUI Kit. It is not a web view.
- One local Engine serves all three Modes. It is part of the app, so there is one app and one permission. Closing the windows leaves Steno in the menu bar.
- Models run in a helper that Steno starts, so a crashing model doesn't stop a recording.
- Each Mode can be turned off by itself, which frees its memory and its shortcut. One menu bar icon covers everything, and each Mode can get its own.
- Other programs can't use Steno's models. Sharing works the other way: Steno uses a model server that already runs.
- The build order is Talk, the iPhone app, Call, then Tab. Talk proves the mic, local model, clean-up and text insertion. The iPhone app adds in-person Calls, and Call on the Mac builds on both.
- Tab replaces StenoTab, the Swift autocomplete app. StenoTab stays as it is until Tab can take over.
- Steno's settings window and menu bar menu start as copies of StenoTab's, rebuilt in GPUI. Menu items show their current state.
- macOS on Apple Silicon comes first. Windows and Linux follow, so platform code stays behind a clear boundary.
- From macOS 27.3 an app can't ask for control of other apps with a pop-up. Steno opens the right settings pane and guides the owner through adding it.
- The full Mac app is a direct download. The Mac App Store requires Apple's sandbox, which blocks the accessibility access Tab needs.
- The iPhone app ships in the App Store and shares Steno's Rust core.

### iPhone

- The first version does two things: dictated notes and in-person Calls.
- For a dictated note, the owner speaks and a cleaned note lands in Obsidian or Apple Notes. Recording starts at once, also while the models still load. Steno then catches up and goes on live.
- An in-person Call records the people around the phone. It transcribes and separates the Speakers on the phone itself.
- Speech models on the iPhone run as Core ML on the Neural Engine, because iOS blocks the graphics chip while an app is in the background or the phone is locked. The models are the same as on the Mac: Nemotron Labs Unified for words and Nemotron 3 Diarization for Speakers. They ran on a real iPhone, also with the phone locked. A group and a long recording are still to be tested ([issue 26](https://github.com/mia-cx/steno/issues/26)).
- The Action button is the main way to start a note, from any app and without opening Steno. This still needs a test on a real iPhone.
- An Obsidian community plugin puts the text at the cursor. Apple Notes has no known plugin system, so Shortcuts adds the text to the end of a chosen note.
- The Steno app does the recording, because an Obsidian plugin stops recording when the phone locks or Obsidian leaves the screen.
- Synced transcripts and a dictation keyboard with swipe typing come after that.
- The iPhone app does not record phone or video calls, because iOS gives other apps silence during them.
- What Steno learns syncs between devices with end-to-end encryption. What the iPhone keyboard learns stays with that keyboard, because App Store rules limit how a keyboard uses what people type.
- The platform findings are in [issue 24](https://github.com/mia-cx/steno/issues/24).

### Models

- Everything is local unless the owner picks a cloud model.
- A default model only has to be good enough for most people: accurate in English, wide in languages, small, and working without setup. No single other language decides it. The owner can switch any model at any time.
- On first start Steno checks the machine and picks the defaults that suit it, the way games set their video quality on "auto". The owner can run the check again or choose by hand.
- The default speech model is Nemotron Labs Unified, for both Talk and live Calls. Really limited machines get Whisper small.
- The default models fit an 8 GB MacBook Air. The candidates are in the [small-model research](https://github.com/mia-cx/steno/blob/research/small-models/docs/research/small-models/small-models.md).
- For text models, Steno uses a llama server that already runs on this Mac and starts its own when there is none. It checks that the port really answers as llama. A shared llama service gets asked to load Steno's model. A plain server without that model is left alone, and Steno starts its own beside it. Settings can force either choice or name an OpenAI-compatible server elsewhere.
- Speech models always run inside Steno.
- Talk writes its text from finished pieces of sound, between two pauses. The live words are only for the bar, because finished pieces have fewer mistakes and take the dictionary ([study](docs/research/talk.md)). A Call uses the live words ([study](docs/research/speech-on-the-mac.md)).
- Notes use Ministral 3 3B, during the Call with 16 GB or more and after it with less. Drafts need a cloud model or a Harness, because small local models make them worse.
- Every Stage has its own setting, such as local transcription with cloud Artifacts.
- The Models page is one table of supported Hugging Face models. It greys out or hides what doesn't work for a Mode or doesn't fit the Mac, and shows which models can learn the owner's style on it.
- On the Mac, local speech and text models run from GGUF files, with many models to choose from. Apple Silicon is supported from the start.
- On Apple devices, clean-up uses Apple's own on-device model by default. It needs no download and knows the dictionary. Steno undoes everything it changes beyond misheard words, punctuation, capitals and hesitations, because it sometimes rewrites or translates. Results are in the [iPhone test app](https://github.com/mia-cx/steno/blob/prototype/iphone-calls/prototypes/iphone-calls/README.md#names-and-clean-up).
- Cloud models are reached with the owner's API key, or through a Harness such as Claude Code or Codex. There is one cloud model with a key at a time, chosen apart for drafts with whiteboards and for the Notes. Its key is only in the system's password store.
- Steno drives a Harness the way T3 Code does: it sends context and prompts to the installed tool and never handles its Claude or ChatGPT login.
- A finished draft opens in T3 Code with one click, in a new thread with the text filled in. The owner picks the project, model and mode there, and sends it. Steno starting threads by itself would need an approval that ends every 30 days, so that waits until the owner wants it ([findings](docs/research/t3-code.md)).
- The owner uses Dutch and English, sometimes in one conversation, so those get tested first. German, French, Mandarin and Japanese follow.

### Storage

- Steno keeps everything in one database on the Mac. An optional folder, such as an Obsidian vault, also gets every Call as a Markdown file.
- The database and the audio are encrypted in a way that works on macOS, Windows and Linux. The key sits in the system's own password store. The Markdown files are plain text.
- Steno offers to bring over StenoTab's writing history on first start.
- Dictated text is kept for 90 days and its audio for 7 days. Both can be changed.

### Privacy

- The owner chooses what Steno hides before text goes to a cloud model, with a switch per kind of text. Passwords, keys, bank details, payment cards and ID numbers are hidden by default. Names, dates, addresses, phone numbers and e-mail addresses can be hidden too.
- A cloud model sees a stand-in such as "[person 1]", the same one for the same detail. Steno puts the real details back on the device when the answer returns.
- The patterns, country formats, name lists and switches come from [topdesk-mcp](https://github.com/mia-cx/topdesk-mcp), ported to Rust.

### Learning

- Tab picks up the owner's words and way of writing without any training, as StenoTab did and as the keyboard of an iPhone does. It learns from what the owner types from the first day, and a switch turns that off. Privacy shows the learned words, and each can be deleted. A description of the owner's style and examples about the same subject didn't help enough in a test, so they are left out ([study](docs/research/training-on-the-mac.md)). Training an Adapter comes on top of that.
- Tab reads the text in the window the owner types in, as StenoTab did, so that a suggestion fits the message being answered. It takes a picture of that one window, reads it on the Mac and throws it away. The text stays in memory for the current field, and only the model on the Mac gets it ([issue 127](https://github.com/mia-cx/steno/issues/127)).
- In a private browser window Tab learns nothing and reads only the field. When it can't tell whether a window is private, it counts as private ([issue 134](https://github.com/mia-cx/steno/issues/134)).
- Tab learns the owner's style by training a small Adapter on the same Mac. Its model has to be small enough to do that on 8 GB.
- Training runs only when the Mac is plugged in and idle, between 01:00 and 05:00 unless the owner changes the schedule. Tab pauses meanwhile and returns when the owner starts typing. Settings show the last training and have a "Train now" button.
- The owner can let Steno wake the Mac for training and put it back to sleep, with clear steps for the permission. Steno never replaces the Mac's own repeating wake and sleep schedule, because macOS keeps only one.
- A server on another machine works without the Adapter at first, and settings say that text goes there.

### Call

- A Call records the mic and one chosen app, such as MiCollab, Teams or Discord. A mic-only Call covers in-person conversations.
- Speakers come from separate audio streams where the app offers them, and from voice separation elsewhere.
- Discord servers use a bot hosted on Textile, which already sends each Speaker's audio separately. Discord audio passes through Textile and is not stored there.
- Steno tells the people in a Discord channel, in its own words, that it records and how long it keeps things. That message replaces Textile's default notice, and Textile's terms will require it to be truthful and verifiable ([Textile issue 249](https://github.com/mia-cx/textile/issues/249)).
- Steno follows the call app's own mute. Muted speech stays out of the Call, so the owner can mute and dictate elsewhere. Unmuted speech goes in, also while dictating.
- When Steno can't read the mute, it keeps recording, says so, and offers its own mute for that Call. Dictations stay out of the Call then.
- Tab pauses during a Call only when memory is short. Notes then follow after the Call. Larger Macs keep everything on.
- When a Call starts, Steno reminds the owner to tell people about the recording, with a sentence to paste into the chat. The reminder can be turned off.
- After a crash, Steno reopens by itself, continues the same Call and marks the gap. It asks before quitting during a Call.
- The Call window is made of panes that dock, split and stack as tabs, like Ditherette's.
- It shows the transcript with a switch between raw and cleaned, live Notes, and Artifacts.
- The Raw Transcript never changes. The Cleaned Transcript keeps every turn. Notes and Artifacts settle contradictions.
- The owner or the agent can start an Artifact during a Call. Each one gets a last pass against the full transcript afterwards.
- A whiteboard becomes a real drawing board, as in Excalidraw and tldraw, that agents can use too ([issue 77](https://github.com/mia-cx/steno/issues/77)).
- Where boards live is a setting, like local and cloud models. The default is Steno's own board on this Mac. Whoever wants their own tldraw picks that, and then tldraw does the sync.
- An agent reads the transcript, the Notes and one project folder picked for the Call. It is asked for drafts only. Saving to a repo, filing issues or sending waits for a click.
- Call audio is deleted after 30 days. Transcripts stay.

### Talk

- One person speaks, and Steno inserts cleaned text in whichever app has the cursor.
- Holding 🌐 (Fn) starts it, and letting go inserts the text. 🌐 is the default, and the owner can choose any other key, combination or extra mouse button ([issue 128](https://github.com/mia-cx/steno/issues/128)).
- While the owner talks, a small pill follows their voice, as in Wispr Flow. It grows to show the words live, and each finished piece turns into its cleaned text there ([issue 110](https://github.com/mia-cx/steno/issues/110)).
- Talk has a dictionary, corrections and text replacements, like Wispr Flow and Hex. The dictionary holds names and terms to recognise. Corrections fix words that Steno keeps getting wrong. Text replacements turn a short phrase into a longer text.
- Call and Tab also use the dictionary and corrections. Steno asks before it saves a correction it noticed.

## Later

- Steno on one device, local and without sync, stays free. That is the current leaning.
- The first paid extra is training Tab's Adapter in the cloud, on Modal. The Adapter comes back to the Mac, and Tab keeps running there. It waits until the training on the Mac has shown that an Adapter makes Tab better ([issue 42](https://github.com/mia-cx/steno/issues/42)).
- Hosted models that use the owner's Adapter come after that, if at all. They shut down when nobody uses them, and a slow first answer is fine. No GPU stays on.
- Syncing the Adapter between devices is not decided.
- Hosted models and cloud training read the owner's text, so end-to-end encryption can cover the sync but not those two.

## Prior art to borrow from

- [Anarlog](https://github.com/fastrepl/anarlog) (MIT, Rust and GPUI): recording and transcription code. Its `tools/meeting-capture` helper records the mic and one chosen app. It knows two audio channels, so it does not cover separate Speakers.
- [Handy](https://github.com/cjpais/Handy) (MIT): offline dictation.
- [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp) (MIT): GGUF speech models with Rust bindings.
