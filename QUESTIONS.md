# Open questions

## 1. Which audio can we use to test the speech models?

No published test covers Dutch and English mixed in one sentence, so your own speech decides which models Steno uses. The test needs 20 to 30 minutes of you talking the way you normally do.

- **A recording you already have**, if everyone in it is fine with that.
- **A script I write** for you to read out.

Recommended: a recording you already have, because read-aloud speech is cleaner than real speech.

Needed for: [Benchmark speech and clean-up models on the Mac](https://github.com/mia-cx/steno/issues/9)

## 2. What does T3 Code do in Steno?

Claude Code and Codex can be held to reading one project and writing only drafts. T3 Code can't, because new threads start with the project's default permissions, which T3 Code ships as full access.

- **A "Send to T3 Code" button.** Claude Code and Codex write the drafts. You click the button on a finished spec, and T3 Code starts a thread in that project to build it.
- **T3 Code writes drafts too**, with whatever access that project's threads normally get.

Recommended: the button.

Needed for: [Artifact kinds, and how each is made, shown and edited](https://github.com/mia-cx/steno/issues/16)

## 3. Which Mac are we building for?

The macOS version, the chip and the memory, from  > About This Mac. The macOS version decides which permission Steno needs, and the memory decides which speech models fit.

Needed for: every test on the Mac

## 4. What should the bot say when Steno records a Discord call?

Textile's bot now posts "I'm relaying voice in this channel to an AI agent." That doesn't tell people that Steno keeps their words.

Recommended, posted only when an app records: "I'm recording and transcribing this channel for {your name}. Audio is deleted after 30 days. Transcripts are kept."

Needed for: any recorded Discord call with other people
