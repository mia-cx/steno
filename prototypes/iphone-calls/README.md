# In-person Calls on the iPhone

A throwaway app for [issue 26](https://github.com/mia-cx/steno/issues/26). It records the people around the phone, writes down what they say and tells the Speakers apart, all on the phone.

- `Core` is the shared part: Nemotron Labs Unified for words and Nemotron 3 Diarization for Speakers, through [FluidAudio](https://github.com/FluidInference/FluidAudio) on the Neural Engine. `check` plays a WAV file through it on the Mac, and `clean` cleans the transcript that comes out.
- `App` is the iPhone app. It downloads 0.7 GB of models on first use.
- Every recording keeps `audio.caf`, `transcript.json`, `cleaned.json` and `report.json` in the app's Documents folder. The report has the delay, memory, battery and heat every 5 seconds, and whether the phone was locked.

## Results on the Mac (29 December 2026, base M4)

Four public [AMI](https://groups.inf.ed.ac.uk/ami/corpus/) meetings, ten minutes each, with four people around one table microphone. A word counts as wrong when it is missed, misheard or given to the wrong Speaker (cpWER).

| Meeting | Words wrong | Speakers found |
| --- | --- | --- |
| TS3003b | 16.7% | 4 of 4 |
| ES2004c | 19.5% | 4 of 4 |
| TS3003a | 28.7% | 2 of 4 |
| IS1009a | 28.1% | 4 of 4 |
| **All** | **23.1%** | |

- Most of these errors are words it missed, often when people talk at once.
- The words model gives a word a moment later than it was said, so the last word of a turn went to the next Speaker. Looking 0.15 seconds earlier fixes most of those. It was 23.7% without.
- It runs about 43 times faster than real time.
- In a made-up conversation it told three computer voices apart, but took two similar ones (Samantha and Karen) for one person.

### Changing language

The words model drops the first words when the language changes, and sticks the rest to the sentence before: "My name is Mia. Wij hebben geconstateerd" became "My name is Miastateerd". A fresh start after a pause of 0.75 seconds fixes that for one person near the phone. In the meetings it raised the words wrong from 23.7% to 27.2% (both without the 0.15 seconds), because quiet people count as a pause. So it is a switch in the app, "Just me", and off by default. The setting for the language made no difference to either.

## Results on the iPhone 15 Pro Max (iOS 27.0.1)

- **App open, 2 minutes:** never more than 0.3 seconds behind, 1 second of work for every 12 seconds of audio, 770 MB of memory. The phone stayed cool, and the text matched the Mac's word for word.
- **Phone locked, 50 seconds:** the same delay, and no gap in the text.
- **Loading** normally takes 0.3 to 0.4 seconds from opening the app, with "Just me". Right after an install or update it takes 17.6 seconds, because iOS then prepares the models again. With the model that tells Speakers apart, that was 48 seconds. The microphone starts at once either way, and the models catch up. iOS pauses the loading while the app isn't open.
- A group and a long recording with a locked phone are not measured yet.

## Names and clean-up

The words model wrote "Sonic 4.5" for "Sonnet 4.5" and "Ivy and Bob" for "IBM Bob" in a podcast that the iPhone recorded. The app cleans every turn while people talk, in this order:

1. **Corrections** change a word that is always heard wrong.
2. **The dictionary** fixes a term of several words when one of them was heard right and the others sound like it.
3. **Apple's own on-device model** fixes other misheard words, punctuation and capitals, and drops hesitations. It knows the dictionary, and needs no download.
4. **A guard** undoes what the model may not do: adding, leaving out or replacing words that sound different. When it rewrote or translated a piece, that piece stays as it was.
5. **Text replacements** turn a short phrase into a longer text, with "Just me" only.

Tried on the Mac with `clean`, on ten minutes of that podcast and on two minutes of mixed Dutch and English:

- All changes that were left in the podcast were right: "Sonic", "saunic" and "sauna" became "Sonnet", "Aster" became "Astra", "edding" became "editing". The rules were made with this recording, so they need others.
- Without the guard the model repeated earlier text, turned "Bob" into "Bobalytics", and translated the Dutch.
- "Ivy and Bob" stays wrong, until it is a correction.
- A piece of 25 to 60 words takes about 0.5 seconds, and 1.3 at most.

On the iPhone, with the same two recordings played back through the app:

- "As great as Sonic 4.5 is, and yes, Sonic 4.5 is the model used by Ivy and Bob" came out as "Sonnet 4.5" twice and "IBM Bob", with "Sonnet 4.5" in the dictionary and "Ivy and Bob" as a correction.
- One change was wrong: "Bobolytics" became "Bob analytics". That word wasn't in the dictionary.
- A piece took 1.9 seconds on average and 4.0 at most.
- The models were ready after 52 seconds, right after an update. They then went through those 52 seconds of audio in 3 seconds, and stayed less than a second behind.

What didn't work:

- **A second speech model that listens for the dictionary's words** fixed "Sonic 4.5" too, but turned "bottleneck" into "Steno", costs about 130 MB, and knows only English.
- **Letting a small model choose between two versions** of a sentence: Apple's and Qwen3.5 2B both mostly answered "A".

## Run it

To test on the iPhone without its microphone, play an earlier recording back. The result lands in the folder `replay`:

```sh
xcrun devicectl device process launch --console --device <iPhone> cx.mia.steno.phonetest -- -replay <folder> -seconds 95 -justMe NO
```

On the Mac:

```sh
cd Core && swift build -c release --product check
.build/release/check talk.wav en <folder for the models>   # add just-me for one person
```

For the iPhone, sign in to Xcode with the team's Apple account, connect the phone, and then:

```sh
xcodebuild -project StenoPhoneTest.xcodeproj -scheme StenoPhoneTest -destination 'platform=iOS,name=<iPhone>' -allowProvisioningUpdates build
```

`measure` has the scripts behind the table: `voices.py` makes a conversation, `meetings.py` cuts the meetings from the [AMI copy on Hugging Face](https://huggingface.co/datasets/diarizers-community/ami), and `score.py` compares the result with AMI's own transcripts.
