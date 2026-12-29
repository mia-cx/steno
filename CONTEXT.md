# Steno

One app for the words a person types, says and hears: autocomplete, dictation and call transcription on shared models.

## Language

### The app

**Engine**:
The local part of Steno that runs models, talks to Providers and Harnesses, and keeps history for every Mode.
_Avoid_: Server, daemon, backend

**Mode**:
One of the three things Steno does: Tab, Talk or Call.
_Avoid_: Feature, app, tool

**Tab**:
The Mode that suggests how a sentence continues in the focused text field.
_Avoid_: StenoTab (the earlier Swift app), completion mode

**Talk**:
The Mode where one person speaks and Steno inserts cleaned text at the cursor.
_Avoid_: StenoTalk, voice typing

### Models

**Provider**:
Something that answers model requests: a local model, a model server the owner runs, or a cloud API reached with the owner's key.
_Avoid_: Backend, vendor

**Adapter**:
The small file that holds what Tab learned from the owner's writing. It loads beside an unchanged model.
_Avoid_: Fine-tune, LoRA, personal model

**Harness**:
A coding agent the owner already has installed and signed in to, such as Claude Code, Codex or T3 Code. Steno sends it context and prompts, and never handles its login.
_Avoid_: CLI provider, subscription login

**Stage**:
One kind of model work with its own Provider or Harness setting, such as transcribing, cleaning up, taking Notes or making Artifacts.
_Avoid_: Step, task, pipeline

### Words

**Dictionary**:
The names and terms that Steno should recognise, shared by all three Modes.
_Avoid_: Vocabulary, word list, hotwords

**Correction**:
A word that Steno keeps getting wrong, with the right one. All three Modes use it.
_Avoid_: Fix, remapping

**Text Replacement**:
A short spoken phrase that Talk turns into a longer text.
_Avoid_: Snippet, shortcut, macro

### Calls

**Call**:
One recorded conversation, online or in person, with its transcripts, Notes and Artifacts. Also the Mode that records it.
_Avoid_: Meeting, session, recording

**Source**:
One audio stream in a Call, such as the mic, one chosen app, or one Discord speaker.
_Avoid_: Channel, track, input

**Speaker**:
A person heard in a Call. A Source can carry one Speaker or several.
_Avoid_: User, participant

**Raw Transcript**:
The words as the speech model heard them. Steno never rewrites it.
_Avoid_: Original, log

**Cleaned Transcript**:
The Raw Transcript with hesitations, stutters and corrections within one turn removed. It keeps every turn, even when a later turn contradicts it.
_Avoid_: Summary, polished transcript

**Notes**:
The running page of decisions, to-dos and open questions in a Call. When Speakers change their minds, Notes hold only where they ended up.
_Avoid_: Summary, minutes

**Artifact**:
A document made from a Call, such as a spec, a whiteboard or a PDF. It is a draft until the owner sends or saves it somewhere.
_Avoid_: Output, attachment, file
