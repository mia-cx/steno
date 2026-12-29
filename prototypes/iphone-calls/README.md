# In-person Calls on the iPhone

A throwaway app for [issue 26](https://github.com/mia-cx/steno/issues/26). It records the people around the phone, writes down what they say and tells the Speakers apart, all on the phone.

- `Core` is the shared part: Nemotron Labs Unified for words and Nemotron 3 Diarization for Speakers, through [FluidAudio](https://github.com/FluidInference/FluidAudio) on the Neural Engine. `check` plays a WAV file through it on the Mac.
- `App` is the iPhone app. It downloads 0.7 GB of models on first use.
- Every recording keeps `audio.caf`, `transcript.json` and `report.json` in the app's Documents folder. The report has the delay, memory, battery and heat every 5 seconds, and whether the phone was locked.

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
- **Loading** took 48 seconds right after an install, 34 of them for the model that tells Speakers apart. So the microphone now starts at once and the models catch up, and "Just me" leaves that model out. How long that takes now isn't measured yet.
- A group and a long recording with a locked phone are not measured yet.

## Names and clean-up

Tried on the Mac, on ten minutes of a podcast that the iPhone recorded. The words model wrote "Sonic 4.5" for "Sonnet 4.5" and "Ivy and Bob" for "IBM Bob".

- **Dictionary by sound:** a second small model (English only, about 130 MB) listens for the dictionary's words. It fixed "Sonic 4.5" all four times, but also turned "bottleneck" into "Steno". In that recording, a swap was right when it scored at least 4 points better on sound and had the same digits: that kept all 11 right swaps and 2 wrong ones out of 24. The limit was picked on this one recording, so it needs others. It missed "Ivy and Bob".
- **Clean-up by a small text model:** Apple's own on-device model needs no download. With the whole conversation as context it fixed punctuation and capitals in about a second per turn. It fixed "Sonic" only with the dictionary, and without it once put a word into a good sentence. Qwen3.5 2B did about the same.
- **Letting those models choose between two versions** failed: both mostly answered "A".

## Run it

```sh
cd Core && swift build -c release --product check
.build/release/check talk.wav en <folder for the models>   # add just-me for one person
```

For the iPhone, sign in to Xcode with the team's Apple account, connect the phone, and then:

```sh
xcodebuild -project StenoPhoneTest.xcodeproj -scheme StenoPhoneTest -destination 'platform=iOS,name=<iPhone>' -allowProvisioningUpdates build
```

`measure` has the scripts behind the table: `voices.py` makes a conversation, `meetings.py` cuts the meetings from the [AMI copy on Hugging Face](https://huggingface.co/datasets/diarizers-community/ami), and `score.py` compares the result with AMI's own transcripts.
