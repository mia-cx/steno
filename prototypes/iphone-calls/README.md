# In-person Calls on the iPhone

A throwaway app for [issue 26](https://github.com/mia-cx/steno/issues/26). It records the people around the phone, writes down what they say and tells the Speakers apart, all on the phone.

- `Core` is the shared part: Nemotron Labs Unified for words and Nemotron 3 Diarization for Speakers, through [FluidAudio](https://github.com/FluidInference/FluidAudio) on the Neural Engine. `check` plays a WAV file through it on the Mac.
- `App` is the iPhone app. It downloads 0.7 GB of models on first use.
- Every recording keeps `audio.caf`, `transcript.json` and `report.json` in the app's Documents folder. The report has the delay, memory, battery and heat every 5 seconds, and whether the phone was locked.

## Results on the Mac (29 December 2026, base M4)

Four public [AMI](https://groups.inf.ed.ac.uk/ami/corpus/) meetings, ten minutes each, with four people around one table microphone. A word counts as wrong when it is missed, misheard or given to the wrong Speaker (cpWER).

| Meeting | Words wrong | Speakers found |
| --- | --- | --- |
| TS3003b | 16.8% | 4 of 4 |
| ES2004c | 20.5% | 4 of 4 |
| TS3003a | 28.7% | 2 of 4 |
| IS1009a | 28.9% | 4 of 4 |
| **All** | **23.7%** | |

- Most of these errors are words it missed, often when people talk at once.
- It runs about 43 times faster than real time.
- In a made-up conversation it told three computer voices apart, but took two similar ones (Samantha and Karen) for one person.

### Changing language

The words model drops the first words when the language changes, and sticks the rest to the sentence before: "My name is Mia. Wij hebben geconstateerd" became "My name is Miastateerd". A fresh start after a pause of 0.75 seconds fixes that for one person near the phone. In the meetings it raised the words wrong from 23.7% to 27.2%, because quiet people count as a pause. So it is a switch in the app, "Just me", and off by default. The setting for the language made no difference to either.

## Results on the iPhone 15 Pro Max (iOS 27.0.1)

One recording of 2 minutes and 12 seconds with the app open:

- It never fell more than 0.3 seconds behind the microphone, and took 1 second of work for every 12 seconds of audio.
- It used 770 MB of memory. The phone stayed cool.
- The text matched the Mac's word for word.
- The locked phone, a group, and a long recording are not measured yet.

## Run it

```sh
cd Core && swift build -c release --product check
.build/release/check talk.wav en <folder for the models>
```

For the iPhone, sign in to Xcode with the team's Apple account, connect the phone, and then:

```sh
xcodebuild -project StenoPhoneTest.xcodeproj -scheme StenoPhoneTest -destination 'platform=iOS,name=<iPhone>' -allowProvisioningUpdates build
```

`measure` has the scripts behind the table: `voices.py` makes a conversation, `meetings.py` cuts the meetings from the [AMI copy on Hugging Face](https://huggingface.co/datasets/diarizers-community/ami), and `score.py` compares the result with AMI's own transcripts.
