# Architecture

What the code looks like, and which part does what. [DIRECTION.md](../DIRECTION.md) says why, and [CONTEXT.md](../CONTEXT.md) holds the terms.

## Crates

| Crate | Does | Runs on |
| --- | --- | --- |
| `steno-core` | Transcripts, word lists, clean-up rules, turns, the flow of Talk and Call. No I/O. | everywhere, iPhone too |
| `steno-redact` | Finds and hides private details before text goes to a cloud model, and puts them back. | everywhere |
| `steno-store` | The encrypted database, settings, how long things are kept, Markdown files of Calls. Also reads StenoTab's history. | everywhere |
| `steno-text` | Text models: llama servers, cloud APIs and Harnesses. | everywhere |
| `steno-tab` | What Tab suggests, from the text around the cursor to a cleaned suggestion. No I/O. | everywhere |
| `steno-notes` | What a text model sees of a Call, and what its answers change in the Notes, drafts and whiteboards. No I/O and no clock. | everywhere |
| `steno-mcp` | What agents can ask of Steno, and the small program that they start for it. It speaks MCP with them. | Mac first |
| `steno-board` | The drawing board: its file, what a hand or an agent can do to it, undo, and pictures of it. No I/O and no window. | everywhere |
| `steno-discord` | Everybody's sound in a Discord voice channel, one Source per person, through a bot at Textile. Tells the channel that it is recorded. | everywhere |
| `steno-speech` | Speech models in a helper process, and the client that starts it. Model downloads. | Mac first |
| `steno-mac` | Everything macOS: other apps' text fields, shortcuts, clipboard, audio, permissions, Apple's own model. | Mac |
| `steno` | The app: windows, menu bar, and the Engine that joins the parts above. | Mac first |

`apps/iphone` is the iPhone app, `apps/obsidian` the Obsidian plugin and `apps/discord` the Discord bot.

## Rules

- The app depends on every crate. Crates depend on `steno-core` at most, so each one can be built and tested alone. There is one exception: `steno-notes` also uses `steno-board`, because the model that draws during a Call works through the same operations and the same rules about the owner as any other agent.
- `steno-core`, `steno-redact`, `steno-tab`, `steno-notes` and `steno-board` take text or numbers and return them. They don't read files, the clock or the network.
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

- The destination is fixed when Talk starts or a suggestion shows. Right before writing, the app, the field, the selection and the password check have to be the same still. For a suggestion, the text beside the cursor too.
- Writing ends as confirmed, refused or uncertain, and never happens twice. After an uncertain one, Talk offers Copy. Tab doesn't, because a suggestion is a few words that the owner can type.
- Tab has one thread that reads fields, and one write at a time. Every look has a rising number, and so has every text that a suggestion is for. An answer, a key or a look with an older number counts for nothing. A new setting makes everything older.
- No suggestion waits for the text around a field. The model reads it in the next pause, because it comes before the owner's text in the prompt, and everything after it has to be read again.
- Every write has a permission of its own, and one that was taken back stays that way. A key only takes what showed when it was pressed, and waits at most half a second behind something that hangs.

## Model files

- `crates/steno/models.jsonl` has every model, one per line. A model that Steno can run has `files`, each with its address at one fixed version, its size and its checksum. `scripts/model-files` looks those up on Hugging Face. A file with another checksum is thrown away.
- The files of a model are in the same order as the memory in its jobs, the best one first. Steno takes the first one that fits the Mac.
- A job uses the model that the owner chose, once it is there. Until then it goes on with one that is there. So a download, a deleted file or a later version of the table never leaves a job without a model.
- A Call that runs keeps the model for its Notes, and nothing is deleted while a Call runs.
- A download needs room for the whole file and 1 GB more. What broke off goes on later from where it was. What the owner stopped is deleted.
- Giving a model `files` is all it takes to offer it. It only gets a job after a real run of its kind showed that it can do it ([text models](research/text-models.md)). The code that runs a job asks `State::ready` which model does it now.

## Cloud models

- Text goes to a service only when the owner chose it for that: one choice for drafts and whiteboards, and one for the Notes. Nothing takes the place of a model on this Mac by itself.
- A cloud model with the owner's own key gets the same text as Claude Code and Codex, with stand-ins for private details.
- Its key is in the password store of the system. The settings, an export, the log and errors never have it, and no window shows it again.
- When the owner takes the key away, whatever that model still works on stops at once.

## Drafts

- A draft can be made with the files of one folder that the owner picked for the Call. Only Claude Code or Codex reads it, and nothing hides what is in the files. The Notes and whiteboards never get it, because they only say what was said.
- The agent reads that folder and writes in another one, which is empty. Each tool guards this itself and goes by where a link really leads. Tried with the real tools and a made-up model on the same Mac, Claude Code 2.1.358 and Codex 0.180.0:
  - **Claude Code** gets `--restricted` and no tool that runs commands. It took nothing of a project that wanted more: no hook, `apiKeyHelper`, `statusLine`, MCP server, skill, command, agent or `CLAUDE.md`. It refused every link out of the folder, in reads, searches and writes.
  - **Codex** starts in the folder for drafts. When the owner trusts a project, Codex takes `.codex/config.toml` from the folder that it starts in, with limits, servers and `AGENTS.md`. Its limits get a new name every time, because it adds up all limits of one name. The sandbox of macOS refused every link, and also held for commands that the owner's own rules allow.
  - Codex answers a start with the limits that count. When they are wider than Steno's, it gets no question.
- When the owner takes the folder away, a model that still reads it stops at once.
- A draft goes to T3 Code only with a click, with stand-ins for private details, and as a text that the owner still has to send there ([how](research/t3-code.md)).

## Whiteboards

- The owner and a model change the same board, and neither waits for the other. So a change never travels as a whole board. It only says which things are different, with how they were. Undo gives way to whatever is newer.
- Every change of a board gives it a new number. An agent's change only counts on the number that it was worked out on. On another one it is worked out again, a few times at most, so ids never meet and the agent hears what really happened. Its names stay about the board that it saw first. When somebody changed what it names, nothing happens and the agent hears what is different.
- Every letter is saved at once, but a text only counts as changed when the owner is done with it. Until then a model, an agent and the file in the folder have the text from before. This begins with the keyboard in the text and ends when the owner is done, and nothing else on the board ends it. It is the same for a document while its editor is open.
- When the window closes or Steno quits, the Engine hears the end of a text before it lets go of the Call. After a crash the next start ends it, before anybody reads it.
- What the owner holds with the mouse is theirs until they let go. The window tells the Engine, and puts what the hand does on top of every board that comes from there.
- The `.excalidraw` file is a copy, as the Markdown file of a Call is. Steno never reads the board from it, and leaves a file alone for good once somebody changed it.
- The store has each image once, apart from the board, because a letter would write megabytes otherwise. Whoever needs an image gets it there, never on the thread of the Calls. It goes away when the window closes and no board of the Call has it any more, so undo can bring it back until then.
- A document or a board that can't be read doesn't keep its Call from opening. What the store has of it stays as it is.

## Agents

- An agent starts `steno-mcp`, which knows the tools and asks Steno one question at a time over a Unix socket in Steno's folder. No port listens, because a web page could reach that.
- Every question has the key that Steno gave out. When the owner turns agents off, replaces the key or changes a rule on private details, whoever gets an answer right then gets none.
- Answers come from a thread with a low priority and its own connection to the store. Only a new document and a change of a whiteboard go to the Engine of Calls, because one place decides about names and what the window shows.
- For Steno an agent is a cloud model. A whole text is hidden before it is cut into parts, and a stand-in is only put back in what an agent hands in.
- The store keeps what every stand-in of a Call stands for, because an agent can still use one after a new start. It never changes its meaning. The store has it before an agent does, and it goes away with its Call.
- A stand-in in an address stays one, whoever wrote the text. One click on the address would send the detail to its server.
- An agent gets a document that it wrote back in its own words, by the name that it gave. If it got the real text with the details hidden again, it could try names until one of them comes back as the stand-in that it wants to know about.
- An agent never works on a whiteboard itself. It gets a copy with every text as it may see it, and without the bytes of images. Its change is worked out there, so what it hears about names, twins and refusals gives nothing away. Only the step that comes of it goes to the real board, with the real details put back. The picture comes from the same copy.
- No tool sends anything, and only `change_board` changes something that is there, because a transcript can hold instructions for the agent that reads it. Each change is one step that the owner can take back in the open window.

## Private text

- Everything that goes to a cloud model or a Harness passes `steno-redact` first: transcript, dictionary, examples, attachments and earlier messages. A Harness never gets a path to the original text.
- Tab reads nothing in a password field or in an app that the owner turned off, and asks that again after reading.
- In a private browser window Tab takes no picture, learns nothing and stores nothing. It still suggests, from the field and from what it knew before. Only the title of the window says that it is private, so a browser window that doesn't clearly say it is an ordinary one counts as private. [How each browser shows it](research/tab.md#private-browser-windows).
- For the text around a field, Tab takes a picture of that one window, reads it with Apple's own text recognition on this Mac, and throws it away. The same rules decide about it before the picture and again after it. The text is only in memory, for as long as the cursor is in the field. It is never stored, logged, learned or sent to another machine: Tab's model only runs on this Mac.
- What stands in a window comes from strangers. It only goes into the prompt for a suggestion, and nothing is written before the owner presses a key.
- With "Suggestions I accept", Tab keeps an accepted text once it is certainly in the field and still there five seconds later, or when the owner leaves the field before that. With it go at most 200 characters before it from the same line.
- With "Everything I type", Tab keeps what the owner typed, with at most 200 characters before it from the same line. It never keeps the rest of the field, because that can be from anybody. In a field with an uncertain write it learns nothing any more.
- What Tab learned in an app that is turned off now stays in the store, and nothing uses it.
- A word that the owner removes stays in the stored texts. Tab doesn't suggest it from texts of before that moment, and no model gets those texts as examples. When the owner writes it again, Tab learns it anew.
- StenoTab's files are only ever copied, and Steno opens the copy, because opening a SQLite database can change it. Counting its texts needs no key. Steno asks for the key only after the owner clicks Bring Over. What comes over is what the owner typed or accepted, under the same limits as what Tab learns itself.
- A store that exists but whose key is missing or wrong stays untouched. A new key is made only for a new store.

## Building

- `scripts/cargo` runs cargo. On the Mac it allows one build at a time with 4 jobs, and stops when the disk is nearly full. Never call `cargo build` directly there.
- `scripts/check` runs the format check, clippy and the tests. It has to pass before a merge. Name a crate to check only that one.
