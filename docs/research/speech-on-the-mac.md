# Speech models on the Mac

Measured on 29 December 2026 on a base M4 with 16 GB, with transcribe.cpp 0.6.0 and Metal. The code is `crates/steno-speech`. The comparison is with the [iPhone test app](https://github.com/mia-cx/steno/blob/prototype/iphone-calls/prototypes/iphone-calls/README.md), which runs the same two models as Core ML on the Neural Engine.

## Answer

**The default for an 8 GB Mac is Nemotron Labs Unified 0.6B (Q8_0, 740 MB) with 1.12 seconds of delay, and Nemotron 3 Diarization (Q8_0, 109 MB) when there are several people.** I expect that to fit, but nothing here ran on an 8 GB Mac.

- Use 1.12 seconds for Talk too. 0.56 seconds takes three times the graphics chip, and makes more mistakes.
- For a whole recording afterwards, Cohere Transcribe 2.0 Nano (Q8_0, 528 MB) is slightly more accurate and much faster than the live model.

## Accuracy

Words wrong. In the meetings (cpWER) a word also counts as wrong when it goes to the wrong Speaker.

| | iPhone test app, 2.08 s | Mac, 1.12 s | Mac, 2.08 s |
| --- | ---: | ---: | ---: |
| TS3003b | 16.7% | 15.5% | 16.1% |
| ES2004c | 19.5% | 22.1% | 22.5% |
| TS3003a | 28.7% | 29.4% | 28.9% |
| IS1009a | 28.1% | 31.2% | 29.7% |
| **All four meetings** | **23.1%** | **24.7%** | **24.5%** |
| All four, no matter who said it | 22.0% | 23.3% | 22.7% |

English FLEURS, the same 100 clips (15 minutes, 2,082 words) for every row, with the language given:

| | Words wrong |
| --- | ---: |
| Nemotron Labs Unified, live, 0.56 s | 6.5% |
| Nemotron Labs Unified, live, 1.12 s | 6.0% |
| Nemotron Labs Unified, whole recording | 5.3% |
| Cohere Transcribe 2.0 Nano, whole recording | 5.0% |

The last two differ by 6 words. They took 1/45 and 1/69 of the length of the sound.

The meetings come out 1.6 points worse than in the iPhone test app, which used 2.08 seconds of delay:

- About 1.3 points are words that were missed or misheard. 0.6 of those go away at 2.08 seconds. The rest stays with the same model and the same delay, and I didn't look for its cause.
- The remaining 0.3 points are words that went to the wrong Speaker. It found 3 of the 4 people in two of the meetings. transcribe.cpp only says who talks from when to when, and the iPhone app uses how sure the model is.
- Turns come from `steno-core`. On TS3003b it scores the same 15.7% as a copy of the Swift rules on the same words, so the port isn't the cause.
- Every number is from one run. Fresh starts at other moments move a single meeting by a point or more: without any, IS1009a had 29.6%, and all four together 24.5%.

## Cost of live sound

One minute of a meeting in real time. Load is the share of one processor core, and the share of time that the graphics chip works for Steno.

| | Delay, middle | Delay, slowest 5% | Processor | Graphics | Memory |
| --- | ---: | ---: | ---: | ---: | ---: |
| One stream, 1.12 s | 0.96 s | 1.20 s | 14% | 10% | 206 MB |
| One stream, 0.56 s | 0.56 s | 0.66 s | 27% | 33% | 207 MB |
| One stream with Speakers, 1.12 s | 0.95 s | 1.21 s | 20% | 18% | 325 MB |
| One stream with Speakers, 0.56 s | 0.57 s | 0.66 s | 33% | 44% | 330 MB |
| Two streams, 1.12 s | 0.96 s | 1.19 s | 25% | 20% | 268 MB |
| Two streams with Speakers, 1.12 s | 0.96 s | 1.21 s | 31% | 32% | 519 MB |

- Delay runs from the end of a word, as the model times it, to the moment its final text is there.
- Memory is the most that the process held for itself. The model files come on top: 740 MB for words and 109 MB for Speakers, once, however many streams there are. They are mapped from disk, so the system can drop them and read them again, and Activity Monitor doesn't count them.
- Loading took 0.1 to 0.2 seconds, and up to 1 second when the models hadn't been used for a while. The very first time took 5.8 seconds.
- Faster than real time, it does a meeting with Speakers at 2 to 5 times real time. The iPhone app reached 20 to 43 on the Neural Engine. So catching up after a crash is slow: three minutes of audio take about a minute.

## A long recording

transcribe.cpp keeps all audio and text of a live stream until it ends, 230 MB per hour. So the words model starts afresh every 2 to 3 minutes, between two words. In 30 minutes of meetings with Speakers, played as fast as it goes, it did that 14 times, and memory stayed between 410 and 520 MB without a trend.

Starting in the middle of a meeting is a gamble. In TS3003a, 42 streams started at different moments, and each one was compared with the stream that ran from the beginning:

- 10 of them found less than 70% of its words in their first 12 seconds, and 8 of those nothing at all. In the 30 seconds after that, they still missed a quarter.
- The other 32 found 99% of its words in the 30 seconds after.

So the old stream goes on until a new one has found the same words in the 12 seconds before it takes over. A new one that doesn't is dropped, and the next try comes at least 10 seconds later. With a try every 20 seconds through that whole meeting, 15 streams took over and 20 were refused, with 28.6% of the words wrong, no matter who said them. Without any fresh start it was 29.7%, and with fresh starts that nobody checked, a speaker disappeared for almost a minute.

**The first stream of a recording can't be checked like that**, because there is nothing to compare it with. The same goes for the fresh start after one person's pause, but they sit near the microphone.

## Dutch and English mixed

Eight sentences of the Mac's own voices (Samantha and Xander), taking turns, with a second of silence between them:

- With a fresh start after every pause, for one person, all sentences are complete in their own language.
- Without it, "That means" was lost after a Dutch sentence.

## When the helper dies

- With the real models: the helper gets killed in the middle of three mixed sentences, and the text is the same as without that.
- With a simulated helper that crashes, hangs, sends half a message or answers from an old run at random moments: in 12 runs with fixed seeds, the words, times and Speakers are the same as in an undisturbed run.

## What the library can't do

- It doesn't tell how sure it is that somebody talks, only from when to when. The iPhone app uses the scores.
- It ignores a word list in live audio. For whole recordings, Nemotron Labs Unified takes one and Cohere Transcribe 2.0 Nano doesn't.
- Every final word stays final, so there is never a tail of text that can still change.

## Not measured

- An 8 GB Mac, other languages than English on FLEURS, and real mixed speech.
- Heat and battery.

## Measure again

`examples/live.rs` plays a WAV file as if it were live and prints words, Speakers, delay, load and memory. `examples/sentences.rs` does many short clips. The meetings and their scoring are those of the iPhone test app, in `prototypes/iphone-calls/measure` on its branch.
