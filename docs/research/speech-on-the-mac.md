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
| TS3003b | 16.7% | 15.7% | 16.1% |
| ES2004c | 19.5% | 22.3% | 22.5% |
| TS3003a | 28.7% | 29.4% | 28.9% |
| IS1009a | 28.1% | 30.6% | 29.7% |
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
- Faster than real time, it does a meeting with Speakers at 2 to 5 times real time. The iPhone app reached 20 to 43 on the Neural Engine.
- Catching up after a crash takes about a third of the sound that has to be heard again. That is at most the 3 minutes since the last fresh start, and a minute before that to recognise the Speakers. With other work on the Mac those 4 minutes took 86 seconds, and 63 of them went to the words. Running both models at the same time saved 8 seconds. Starting afresh twice as often would halve the stretch, but made TS3003a worse (31.0% instead of 29.4%).

## Deaf streams

About one in eight streams that start somewhere in a meeting hears nothing, sometimes for a minute. Streams that started every 20 seconds in the four meetings, 111 of them where somebody says at least 10 words in the first 12 seconds:

| | Deaf | Words of the first 12 s that were found |
| --- | ---: | ---: |
| Plain stream | 14 (12.6%) | 75% |
| With waking | 2 (1.8%) | 81% |

Deaf means that fewer than 3 in 10 of those words were found. Both kinds hear 12 to 20 seconds.

**The cause is the model's empty memory, together with quiet, distant voices.** The model remembers the text so far, and a new stream remembers nothing. As long as that stays so, it takes quiet voices for noise, however clear they are later. Once one word is in, it goes on hearing them. What changed for the 14 deaf starts:

| Change | Still deaf |
| --- | ---: |
| 0.3, 1 or 2 seconds of silence before the sound | 12, 11 and 11 of 14 |
| A second of noise before it | 6 of the 8 tried |
| The sound 8 or 30 times louder | 8 and 8 of 14 |
| A clear voice, 8 seconds of the sound, and then the sound from its start | 0 to 2 of 14 |

- A clear voice alone also wakes the model (1 deaf of 111), but the quiet voices right after it then lose words: 68% found instead of 75%. That is why the first 8 seconds come twice.
- The voice in the program is "Ask what you can do for your country", John F. Kennedy, 1961, which is in the public domain. Its words are never given.
- Naming the language seemed to help a little. It was only tried on two of the meetings.

So a stream counts as deaf after 4 seconds of voice without a word. It then starts again from the first of those voices, in this way, and nothing is dropped. The Speakers model tells about the voices, or the small voice detector with one person. 17 of all 120 starts were woken, each once, and none of the 13 good starts that were watched closely was disturbed. The 2 that stay deaf are of one person in TS3003a, whom the Speakers model hardly hears either. It works in the middle of a recording too.

## A long recording

transcribe.cpp keeps all audio and text of a live stream until it ends, 230 MB per hour. So the words model starts afresh every 2 to 3 minutes, between two words. In 30 minutes of meetings with Speakers, played as fast as it goes, memory stayed between 410 and 520 MB without a trend.

A fresh start can be deaf as well. So the old stream goes on until a new one has found the same words in the 12 seconds before it takes over. A new one that doesn't is dropped, and the next try comes at least 10 seconds later. In a long silence there is nothing to compare, and there a new one takes over after 10 minutes anyway. For one person near the microphone there is no comparison.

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

## Other speech models

transcribe.cpp opens many families of models, and `crates/steno-speech/src/abilities.rs` is the one place that knows how they differ. The library tells most of it about an opened file: its languages, whether it takes a word list, and how it streams. The rest comes from these runs on 31 December 2026 and 1 January 2027: one model of each family, mostly its smallest, on 20 clips of FLEURS in English and 20 in one other language.

| Model | File | English | Another language | Times real time | Memory |
| --- | ---: | ---: | ---: | ---: | ---: |
| Moonshine tiny (Q8) | 35 MB | 14.8% | – | 125 | 0.2 GB |
| Whisper tiny (Q8) | 46 MB | 15.5% | Dutch 56.6% | 48 | 0.2 GB |
| Moonshine Streaming tiny (Q8) | 50 MB | 17.0% | – | 111 | 0.3 GB |
| Moonshine base (Q8) | 77 MB | 11.8% | – | 65 | 0.4 GB |
| Whisper base (Q8) | 85 MB | 10.2% | Dutch 40.9% | 27 | 0.2 GB |
| Parakeet TDT-CTC 110M (Q8) | 135 MB | 8.4% | – | 103 | 0.4 GB |
| Moonshine Streaming small (Q8) | 199 MB | 10.0% | – | 39 | 0.7 GB |
| Canary 180M Flash (Q8) | 218 MB | 8.9% | German 7.9% | 42 | 1.2 GB |
| SenseVoice small (Q8) | 253 MB | 8.2% | Chinese 11.6% | 27 | 0.6 GB |
| GigaAM v4 E2E RNN-T (Q8) | 255 MB | 4.5% | Russian 4.1% | 38 | 0.4 GB |
| Whisper small (Q8) | 270 MB | 6.6% | Dutch 20.6% | 9 | 0.5 GB |
| GigaAM v3 CTC (Q8) | 272 MB | – | Russian 5.8% | 36 | 0.4 GB |
| Cohere Transcribe 2.0 Nano (Q4) | 335 MB | 4.1% | Dutch 7.5% | 46 | 0.8 GB |
| GigaAM Multilingual v2 E2E RNN-T (Q4) | 465 MB | 4.1% | German 6.0% | 17 | 0.7 GB |
| Parakeet CTC 0.6B (Q4) | 469 MB | 6.8% | – | 41 | 1.0 GB |
| Nemotron Speech Streaming English 0.6B (Q4) | 475 MB | 6.6% | – | 40 | 1.8 GB |
| Parakeet RNN-T 0.6B (Q4) | 476 MB | 6.6% | – | 39 | 1.0 GB |
| Parakeet Unified English 0.6B (Q4) | 477 MB | 4.1% | – | 35 | 1.8 GB |
| Nemotron Labs Unified 0.6B (Q4) | 485 MB | 5.9% | Dutch 8.4% | 40 | 1.9 GB |
| Parakeet TDT 0.6B v3 (Q4) | 485 MB | 6.1% | Dutch 8.6% | 41 | 1.5 GB |
| Nemotron 3.5 ASR Streaming 0.6B (Q4) | 496 MB | 12.7% | Dutch 15.3% | 31 | 2.0 GB |
| Granite Speech 5.0 470M TurboCTC (Q8) | 506 MB | 9.3% | – | 38 | 0.8 GB |
| Cohere Transcribe 2.0 Nano (Q8) | 528 MB | 4.3% | Dutch 7.1% | 34 | 1.0 GB |
| Whisper large v3 turbo (Q4) | 536 MB | 5.7% | Dutch 7.7% | 3 | 0.7 GB |
| Fun ASR Nano 2512 (Q4) | 557 MB | 8.4% | Chinese 10.6% | 20 | 1.0 GB |
| Fun ASR MLT Nano 2512 (Q4) | 557 MB | 5.7% | Dutch 48.5% | 11 | 1.0 GB |
| Qwen3 ASR 0.6B (Q4) | 590 MB | 5.0% | Dutch 15.0% | 10 | 1.3 GB |
| Multitalker Parakeet Streaming 0.6B v1 (Q4) | 617 MB | 7.5% | – | 44 | 1.8 GB |
| MOSS Transcribe Diarize (Q4) | 617 MB | 8.4% | Chinese 11.5% | 5 | 1.3 GB |
| Canary 1B v2 (Q4) | 735 MB | 4.5% | Dutch 6.4% | 15 | 2.0 GB |
| Nemotron Labs Unified 0.6B (Q8) | 740 MB | 5.9% | Dutch 7.7% | 32 | 2.4 GB |
| Granite Speech 4.1 2B Plus (Q4) | 1490 MB | 5.6% | German 14.0% | 5 | 3.8 GB |
| Cohere Transcribe 03 2026 (Q4) | 1558 MB | 5.6% | Dutch 3.5% | 11 | 6.0 GB |
| Granite Speech 4.1 2B NAR (Q4) | 1560 MB | 7.5% | German 11.0% | 9 | 3.7 GB |
| Granite Speech 4.1 2B (Q4) | 1603 MB | 5.1% | German 8.5% | 5 | 3.7 GB |
| Canary Qwen 2.5B (Q4) | 1738 MB | 6.1% | – | 6 | 5.6 GB |
| Voxtral Mini 4B Realtime 2602 (Q4) | 2830 MB | 5.0% | Dutch 5.5% | 1 | 7.2 GB |
| Voxtral Mini 3B 2507 (Q4) | 2985 MB | 5.0% | Dutch 7.1% | 1 | 6.6 GB |

- The language is only given to the two families that need it, Canary and the older Cohere. Without it, Canary writes German as English.
- Speed is on 6 cores of a server without a graphics chip, so it only compares the models with each other. Memory is the most that the whole program had there, with the file.
- A clip has about 20 words, so a difference of one point between two models means nothing.
- On a minute of one clear voice, nearly all of them make no mistakes.

What differs, and what Steno does about it:

| | Families | Steno |
| --- | --- | --- |
| Writes words for silence or noise, such as "Thank you." | Every model but the default, Nemotron Labs Unified. Many are quiet for 3 seconds of silence, and then write "Okay." for half a second of it | Asks the small voice detector first, and gives nothing when nobody talks |
| Drops or repeats words in longer sound, without an error | Moonshine and Granite 4.1 from 30 s, Canary and Canary Qwen from 40 s | Cuts it at the quietest moment |
| Fails on a longer sound | Several, each at its own length | Tries the two halves |
| Gives no times for words | Most | Spreads the words over the time of their piece |
| Times words 0.3 seconds late, and the turns count on that | The default and its kind | Shifts those of Cohere 2.0, which times them exactly |
| Streams with times | Nemotron and Parakeet Unified, Nemotron Streaming, Multitalker | Can write down a Call word by word |
| Doesn't stream, or streams without times | All others | Gets a finished piece after each pause, see [below](#a-call-in-finished-pieces) |

The voice detector may not hold back a sentence. With a limit of 0.5 it let all of 157 clips through, but held back 6 of them at a tenth of their loudness. So the limit is 0.2, which held back 2 of those. Talk makes quiet sound louder before this.

**Not run, because the library treats them like a model that was:** the larger and the English Whisper models, Breeze, Moonshine Streaming medium, the other Parakeet models with Orukeet and Primeline, the other GigaAM v3 models, Canary 1B Flash, Cohere Transcribe 2.0 and Arabic, Granite 4.0 1B, and Qwen3 ASR 1.7B.

**Left out:**

- Canary 1B and Granite TurboCTC NC may not be used commercially. The 12 Moonshine models for one other language have a licence with conditions of their own.
- Phonon 2 asks for an account.
- Voxtral Mini 3B gave an error for a sentence of 1.7 seconds, and short sentences are what Talk is for. Voxtral Small has the same design, so it is left out with it.
- MedASR only knows medical dictation, and Fun ASR MLT Nano got half of the Dutch words wrong.
- Confucius4 R2T2, Rumble 2 Flash, TinyASR, VibeVoice and Whistle have no file that the library opens.

## A machine that can't run the default

**It gets Cohere Transcribe 2.0 Nano (Q4, 335 MB).** It takes the place of Whisper small, which gets three times as many Dutch words wrong and is slower.

On this Mac, with other work going on and a debug build, so the speeds only compare:

| | Memory | Times real time | Without the graphics chip |
| --- | ---: | ---: | ---: |
| Cohere Transcribe 2.0 Nano (Q4) | 334 MB | 58 | 7 |
| Whisper small (Q8) | 250 MB | 16 | 3 |
| Nemotron Labs Unified (Q8, the default) | 329 MB and its file of 740 MB | 9 | 5, and 1 to 5 live |

"Can't" means that the default doesn't fit in the memory that is free for models, or falls behind live sound. Neither happens on a Mac that Steno runs on: each has a graphics chip that is fast enough, and 8 GB or more.

### A Call in finished pieces

A model that can't write word by word gets a piece whenever nobody talked for 0.7 seconds, or after 8 seconds at the quietest moment. Who talked comes from the Speakers model, as always. The same four meetings, words wrong (cpWER):

| | Nemotron Labs Unified, live | Cohere Nano, at most 8 s | Cohere Nano, at most 15 s | Nemotron 3.5 Streaming, live |
| --- | ---: | ---: | ---: | ---: |
| TS3003b | 15.7% | 14.6% | 14.9% | 24.8% |
| ES2004c | 22.3% | 18.8% | 17.0% | 24.2% |
| TS3003a | 29.4% | 24.2% | 22.9% | 39.4% |
| IS1009a | 30.6% | 25.1% | 26.0% | 30.3% |
| **All four meetings** | **24.7%** | **20.7%** | **20.3%** | **29.1%** |
| All four, no matter who said it | 23.3% | 18.6% | 17.3% | 27.7% |
| Delay, middle | 1.0 s | 4 to 6 s | 5 to 10 s | 0.6 s |
| Delay, slowest 5% | 1.2 s | 8 s | 13 to 15 s | 1.0 s |

- **So a machine that can't run the default uses Cohere Nano in Calls too, in pieces of at most 8 seconds.** It makes fewer mistakes than the default. What changes is that the text of a Call comes after each pause, 4 to 8 seconds after the words, and not word by word.
- It finds as many Speakers in each meeting. 2.1 points of its errors are words at the wrong Speaker, and 1.3 of the default's. It was 2.9 before its words were shifted by 0.28 seconds. The column for 15 seconds is without that, so it would come out a little better too.
- While nothing else ran there, a piece kept the 6 cores without a graphics chip busy for 1.3 seconds at most. The client gives a stream 10.
- A whole Call in the app, 70 seconds with one person at the microphone and a meeting in the app: half of the words were there within 5.2 seconds, and 95 of 100 within 7.8. The helper held 302 MB.
- On this Mac, with pieces of at most 15 seconds, one minute of a meeting with Speakers took 7% of the graphics chip and 1% of a processor core. The default took 18% of both.
- 0.7 seconds and 8 seconds are the only numbers that were tried beside 15.

## Not measured

- An 8 GB Mac, other languages than English on FLEURS, and real mixed speech.
- Heat and battery.

## Measure again

`examples/live.rs` plays a WAV file as if it were live and prints words, Speakers, delay, load and memory. `examples/sentences.rs` does many short clips, and `examples/families.rs` tries one model on everything that Steno asks of it. The meetings and their scoring are those of the iPhone test app, in `prototypes/iphone-calls/measure` on its branch.
