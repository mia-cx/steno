# Local speech models for Dutch and English

Researched 2026-12-25 from docs, source code, model cards and papers. Nothing was run.

## Answer

- **Live text:** start with Nemotron Labs Unified 0.6B. It runs from GGUF, gives word times, and has the best published Dutch result among the small live models at about 1 second of delay. Test Voxtral Realtime 4B against it.
- **After a Call:** Cohere Transcribe 2.0 (2B). It has the lowest Dutch error rate in the transcribe.cpp catalog, gives word times, covers all six languages, and has the best published mixed-language score I found.
- **Telling voices apart:** Nemotron 3 Diarization. It handles up to 8 Speakers, live or recorded, in a 109 MB file.
- **Engine:** transcribe.cpp covers all three jobs from Rust. The Neural Engine saves energy, but its Rust wrapper cannot return live text yet.
- **Biggest gap:** I found no Dutch-English mixed speech test for any model. Only a test on real recordings can settle that.

## How to read this

- **Read**: I read it in code, docs or a licence. **Claimed**: a number the project measured itself. **Inferred**: my conclusion.
- Error rate means word error rate. Lower is better. Mandarin and Japanese use character error rate.
- FLEURS is a set of clean, read-aloud Wikipedia sentences. Real calls will score worse.
- "GGUF size" is the 8-bit (Q8_0) file.

## Comparison: models transcribe.cpp runs

Dutch and English columns are FLEURS error rates at Q8_0, whole recordings, from the [transcribe.cpp catalog][catalog] (claimed). Languages, live support, word times and licence are read from the same catalog and the linked docs.

| Model | Job | Dutch | English | Live | Delay | Word times | GGUF size | Licence | German, French | Mandarin, Japanese |
|---|---|---:|---:|---|---|---|---:|---|---|---|
| [Nemotron Labs Unified 0.6B][unified] | live, recorded | 7.75% | 4.74% | yes | 0.16 to 2.08 s | yes | 740 MB | OpenMDW 1.1 | yes | no |
| [Nemotron 3.5 Streaming 0.6B][nem35] | live, recorded | 13.61% | 7.90% | yes | 0.08 to 1.12 s | yes | 751 MB | OpenMDW 1.1 | yes | yes |
| [Voxtral Realtime 4B][voxrt] | live, recorded | 6.09% | 6.27% | yes | 0.08 to 2.4 s | no | 4.73 GB | Apache 2.0 | yes | yes |
| [Cohere Transcribe 2.0 2B][cohere2] | recorded | **4.48%** | 3.27% | no | n/a | yes, 10 ms | 2.35 GB | Apache 2.0 | yes | yes |
| [Cohere Transcribe 2.0 Nano][cohere2] | recorded | 5.38% | 4.05% | no | n/a | yes, 10 ms | 528 MB | Apache 2.0 | yes | yes |
| [Parakeet Ultra 0.6B][ultra] | recorded | 6.70% | 4.26% | no | n/a | yes | 740 MB | CC BY 4.0 | yes | no |
| [GigaAM Multilingual v2][gigaam] | recorded | 4.58% | 4.52% | not in this port | n/a | token times | 828 MB | MIT | yes | no |
| [Whisper large-v3][catalog] | recorded | 5.42% | 4.03% | no | n/a | segments only | 1.67 GB | Apache 2.0 | yes | yes |
| [Whisper large-v3-turbo][catalog] | recorded | 5.98% | 4.38% | no | n/a | segments only | 886 MB | MIT | yes | yes |
| [Qwen3-ASR 1.7B][catalog] | recorded | 7.43% | 3.23% | no | n/a | no | 2.19 GB | Apache 2.0 | yes | yes |

Ruled out for Dutch (read):

- [Multitalker Parakeet][multitalker]: English only.
- [MOSS-Transcribe-Diarize][moss]: English and Chinese only. It also needs about 85 MB of extra memory per minute of audio.

## Comparison: models that tell voices apart

Error here is diarization error rate on AMI, a set of English meetings. The scoring rules differ between projects, so compare rows with care.

| Model | Runs on | Live | Delay | Most Speakers | Error on AMI | Size | Licence |
|---|---|---|---|---:|---:|---:|---|
| [Nemotron 3 Diarization, GGUF][nem3d] | transcribe.cpp | yes | 0.34, 0.66, 1.06 or 30.4 s | 8 | 9.98% to 9.21% | 109 MB | OpenMDW 1.1 |
| [Nemotron 3 Diarization, Core ML][nem3dcoreml] | FluidAudio | yes | 1.04 to 30.4 s | 8 | 10.07% to 9.36% | 95 or 190 MB | OpenMDW 1.1 |
| [Sortformer v2.1][sortformer] | both | yes | about 1 s | 4 | 14.73% ([catalog][catalog]) | 139 MB | NVIDIA Open Model License |
| [LS-EEND][fabench] | FluidAudio | yes | 0.9 s warm-up | 10 | 20.7% | not checked | none stated on its model page |
| [pyannote community-1][fabench] | FluidAudio, Soniqo | FluidAudio: recorded only | n/a | not stated | 18.3% to 20.3% | not checked | [CC BY 4.0][pyannote] |

Notes:

- transcribe.cpp measured the Nemotron model at 249 to 256 MB of memory on an M4 Max with Metal, and it used about 2% of real time at 1.06 s delay (claimed, [docs][nem3d]).
- The Core ML page reports exact Speaker counts in 16 of 16 meetings with 10 second windows, and 75% with the 1 second preset (claimed, [model page][nem3dcoreml]). A live view may show the wrong number of Speakers, so a second pass after the Call is worth it (inferred).
- Its [card][nem3dcard] lists English, Mandarin, Hindi, Kannada, Telugu and Bengali data, plus an unnamed set of 21 languages. It never mentions Dutch (read).

## Live text

### Nemotron Labs Unified 0.6B

- 25 European languages, including Dutch, English, German and French. No Mandarin or Japanese (read, [docs][unified]).
- Dutch error by delay: 9.07% at 1.12 s, 10.09% at 0.56 s, 11.61% at 0.32 s, 15.20% at 0.16 s, 7.79% on whole recordings (claimed, [NVIDIA card][unifiedcard]). This averages several test sets, all with the language given.
- NVIDIA recommends naming the language at low delay, because the first chunks hold too little speech to detect it (read, [NVIDIA card][unifiedcard]). An "auto" setting exists. This matters for mixed speech.
- On an M4 Max with Metal, a 35 s clip takes 164 ms on the recorded path (claimed, [docs][unified]). No live speed is published for a Mac. Live use repeats 5.6 s of earlier audio for every chunk, so it costs much more.
- It is new. The port was checked on 2026-12-03 and shipped in [version 0.6.0][release] on 2026-12-07 (read).

### Nemotron 3.5 Streaming 0.6B

- 32 language variants work out of the box, not 40. The other 8 need extra training (read, [NVIDIA card][nem35card]).
- Dutch error: 11.46% at 1.12 s, 11.97% at 0.56 s, 14.03% at 0.08 s with the language given. With auto-detect: 11.70% at 1.12 s (claimed, [NVIDIA card][nem35card], FLEURS only).
- It reuses past work instead of repeating it, so each chunk should be cheaper than with the Unified model (inferred from both cards).
- Keep it in reserve for Mandarin and Japanese, or if the Unified model is too heavy live.

### Voxtral Realtime 4B

- 13 languages, covering all six Steno wants (read, [docs][voxrt]).
- It always detects the language by itself; there is no language setting (read, [docs][voxrt]). That may suit mixed speech (inferred, untested).
- Dutch error: 7.07% at 0.48 s, 6.76% at 0.96 s, 5.91% at 2.4 s (claimed, [Mistral card][voxcard]).
- On an M4 Max with Metal it runs at 6 to 8 times real time (claimed, [docs][voxrt]). Two live Sources on a smaller Mac may be too much (inferred).
- No word times in transcribe.cpp (read, [catalog][catalog]). Lining words up with Speakers needs another step.

## More accurate pass after a Call

### Cohere Transcribe 2.0

- 14 languages: all six Steno wants, plus eight more. Apache 2.0 (read, [docs][cohere2]).
- FLEURS at Q8_0: German 3.31%, French 3.68%, Mandarin 7.63%, Japanese 3.14% (claimed, [catalog][catalog]).
- Cohere tested word times on English, French and Dutch only (read, [Cohere card][coherecard]).
- It has a "verbatim" and a "clean" style. Clean drops fillers, repeats and false starts (read, [docs][cohere2]). Verbatim fits the Raw Transcript. Clean may help Talk.
- Speed: about 16 times real time on an M1 with 8 GB (claimed, [docs][cohere2b]). One hour would take about 4 minutes (inferred).
- Memory: 2.35 to 2.65 GB on the CPU (claimed, [docs][cohere2]). The docs list only 90 to 290 MB with Metal, but that leaves out the mapped model file. Plan for about 2.6 GB (inferred).
- It splits audio into pieces of at most 35 s (read, [docs][cohere2]).

### Parakeet Ultra

- An improved Parakeet v3 with the same 25 European languages (read, [docs][ultra]).
- A 35 s clip takes 206 ms on an M4 Max with Metal (claimed, [docs][ultra]). That suits Talk, where text should land right after the person stops.
- It exists as both GGUF and Core ML, so it can test the two engines with the same model (read, [FluidAudio docs][faultra]).

## Dutch beyond clean speech

- Scripted Dutch slide talks, average over all words: Cohere Transcribe 03-2026 16.35%, Whisper large-v3 17.21%, Canary 1B v2 18.39%, Voxtral Small 24B 32.42% ([paper][swpc], Table III). None of the shortlisted models were in it.
- Semi-spontaneous Dutch in noisy places: Google Chirp 3 (cloud) 11.2%, Whisper large-v3 15.8% ([paper][dres], Table II). Again, none of the shortlist.
- So expect roughly two to three times the FLEURS error on harder Dutch (inferred from these two papers).
- I found no published test of the shortlisted models on Dutch calls or meetings.

## Dutch and English in one sentence

I found no such test. The closest evidence:

- Cohere reports 7.05% for the 2B model and 14.91% for Nano on SwitchLingua, over 8 languages mixed with English (claimed, [Cohere card][coherecard]). The card does not name the languages. The word "Dutch" does not appear in the [SwitchLingua paper][switch].
- Cohere itself advises the 2B model over Nano for speech that switches often (read, [Cohere card][coherecard]).
- German mixed with English: Parakeet v3 5.4%, Voxtral Small 24B 8.1%, Whisper large-v3-turbo 61.5% ([CoSE-E paper][cose], Table 2). Whisper often translated instead of transcribing. The audio was computer generated, so real speech will differ.
- Parakeet Ultra and the Unified model both build on Parakeet v3 (read, [docs][ultra], [card][unifiedcard]). They may share that strength (inferred).
- In transcribe.cpp the language is chosen once per run or stream (read, [Rust binding][rustsession]). For mixed speech, test "auto" against Dutch and against English.

## GGUF compared with the Neural Engine

The best direct comparison is one user's test of Parakeet v3 on an M4 Pro ([Hex issue 4384][hex]):

| 14.8 s Spanish clip | GGUF on Metal | Core ML on Neural Engine |
|---|---:|---:|
| Time | 189 ms | 97 ms |
| Graphics chip and Neural Engine energy | 1.70 J | 0.17 J |
| Processor time | 0.11 s | 0.11 s |
| Word errors, 150 other clips | 4.2% | 3.7% |

- It is one machine with other apps open. The author calls accuracy a tie.
- The "far less energy than ONNX on CPU" claim traces to [YapStack's decision record][yap]: 24.2 J against 6.5 J per minute of audio on an M5 Pro. That is 3.7 times less. It says nothing about GGUF.
- FluidAudio's own docs say Parakeet v3 is about 8% faster on the graphics chip than on the Neural Engine, but uses more power there (claimed, [docs][faplace]).
- Some Neural Engine models fall back to the CPU without warning on M2 and M3 chips. FluidAudio documents this for Nemotron streaming and ships a fix (read, [docs][fanem]).
- Core ML files are not GGUF, need macOS 14 or later, and do not run on Windows or Linux (read, [wrapper][fars]).

## Calling them from Rust

**transcribe-cpp 0.6.0** (MIT, [crate][crate], [README][rustreadme]), all read in source:

- Builds the C++ code with CMake. Metal is on by default on Apple.
- Live text comes in two parts: `committed`, which never changes, and a tentative tail.
- Recorded runs return words with times. Diarization has its own live session.
- **One live stream per loaded model.** A second stream on the same model gets a `Busy` error ([bindings doc][bindings]). A Call with the mic and one app needs the model loaded twice, or one worker process per Source.
- Weights are mapped from the file on Apple Silicon ([README][rustreadme]), so a second copy may cost little extra memory (inferred, needs a test).

**fluidaudio-rs 0.18.7** (MIT on crates.io, [source][fars]), read in source:

- Wraps the FluidAudio Swift library (Apache 2.0). Needs a Swift build.
- Covers Parakeet, Cohere 2.0 Nano, voice detection and diarization of files.
- Its live functions return text only at the end: `feed` returns nothing and `finish` returns the full text. It does not expose the Unified or Nemotron live models. Live text would need our own Swift bridge.

**Soniqo** (speech-swift, Apache 2.0), as used in Anarlog:

- Anarlog calls it through its own Swift bridge with `swift-rs`, and patches the library source while building (read, [crate][anarlogcrate]).
- **Its live model is English only.** Anarlog describes "Parakeet Streaming" as covering 25 European languages ([model.rs][anarlogmodel]), but it loads Parakeet EOU 120M. [NVIDIA's card][eou] says that model "supports only English" and writes no punctuation (read).
- Anarlog's recorded model, Parakeet v3, does cover Dutch (read, [model.rs][anarlogmodel]).

## Licences

- OpenMDW 1.1 allows any use for free. If you pass on the model, include the licence and notices. Rights end if you sue over patents or copyright in the model (read, [licence][openmdw]).
- CC BY 4.0 (Parakeet Ultra) requires credit. Apache 2.0 and MIT need their notices kept.

## Benchmark these five

1. **Nemotron Labs Unified 0.6B**: live, at 0.56 s and 1.12 s.
2. **Voxtral Realtime 4B**, Q4 and Q8: live, at 0.48 s and 0.96 s.
3. **Cohere Transcribe 2.0 2B**, Q8: after a Call.
4. **Parakeet Ultra**: Talk, and GGUF against Core ML with the same model.
5. **Nemotron 3 Diarization**, Q8: live at 1.06 s, and again after the Call.

In reserve: Nemotron 3.5 Streaming for Mandarin and Japanese, Cohere Nano for Macs with little memory, GigaAM v2 for its strong Dutch score.

## Questions that need the Mac

1. How well does each model handle real Dutch-English sentences? Record 20 to 30 minutes of the owner's own calls and dictation, with a corrected transcript.
2. Does "auto" beat a fixed language on those recordings?
3. Can the Mac run two live streams plus diarization at once, and how much memory does the second model copy use?
4. What is the real delay from speech to stable text? The published figures leave out computing time.
5. How much battery does an hour-long Call use on Metal compared with the Neural Engine?
6. Does diarization keep Dutch Speakers apart, including when they talk over each other?
7. Are word times good enough to match words to Speakers when the language switches mid-sentence?

## Not found

- Dutch-English mixed speech results for any model.
- Results for the shortlist on Dutch calls or meetings.
- Dutch diarization results.
- Memory use of the Unified, Voxtral Realtime and Parakeet Ultra models on a Mac. The transcribe.cpp docs give none.
- Live speed on Apple Silicon for the Unified and Voxtral models.

[catalog]: https://github.com/handy-computer/transcribe.cpp/tree/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog
[unified]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/nemotron-labs-unified-asr-0.6b.md
[unifiedcard]: https://huggingface.co/nvidia/nemotron-labs-unified-asr-0.6b
[nem35]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/nemotron-3.5-asr-streaming-0.6b.md
[nem35card]: https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b
[voxrt]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/voxtral-realtime.md
[voxcard]: https://huggingface.co/mistralai/Voxtral-Mini-4B-Realtime-2602
[cohere2]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-v2.md
[cohere2b]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-transcribe-2.0.md
[coherecard]: https://huggingface.co/CohereLabs/cohere-transcribe-2.0
[ultra]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/parakeet-ultra.md
[gigaam]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/gigaam-multilingual-v2-e2e-rnnt.md
[multitalker]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/multitalker-parakeet-streaming-0.6b-v1.md
[moss]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/moss-transcribe-diarize.md
[nem3d]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/Nemotron-3-Diarization.md
[nem3dcard]: https://huggingface.co/nvidia/Nemotron-3-Diarization
[nem3dcoreml]: https://huggingface.co/FluidInference/nemotron-3-diarization-coreml
[sortformer]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/diarize.md
[pyannote]: https://huggingface.co/pyannote/speaker-diarization-community-1
[release]: https://github.com/handy-computer/transcribe.cpp/releases/tag/v0.6.0
[crate]: https://crates.io/crates/transcribe-cpp
[rustreadme]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/bindings/rust/transcribe-cpp/README.md
[rustsession]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/bindings/rust/transcribe-cpp/src/session.rs
[bindings]: https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/bindings.md
[fabench]: https://github.com/FluidInference/FluidAudio/blob/7e73ea3099706a21cf06e478c4440d1e9cdd0830/Documentation/Benchmarks.md
[faultra]: https://github.com/FluidInference/FluidAudio/blob/7e73ea3099706a21cf06e478c4440d1e9cdd0830/Documentation/ASR/ParakeetUltra.md
[faplace]: https://github.com/FluidInference/FluidAudio/blob/7e73ea3099706a21cf06e478c4440d1e9cdd0830/Documentation/ASR/EncoderComputePlacement.md
[fanem]: https://github.com/FluidInference/FluidAudio/blob/7e73ea3099706a21cf06e478c4440d1e9cdd0830/Documentation/ASR/NemotronMultilingual.md
[fars]: https://github.com/FluidInference/fluidaudio-rs
[anarlogcrate]: https://github.com/fastrepl/anarlog/tree/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/transcribe-soniqo
[anarlogmodel]: https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/transcribe-soniqo/src/model.rs
[eou]: https://huggingface.co/nvidia/parakeet_realtime_eou_120m-v1
[hex]: https://github.com/anomalyco/hex/issues/4384
[yap]: https://github.com/hookr-dev/YapStack/pull/146
[openmdw]: https://openmdw.ai/license/1-1/
[cose]: https://arxiv.org/abs/2609.35645
[switch]: https://arxiv.org/abs/2506.00087
[swpc]: https://arxiv.org/abs/2609.21676
[dres]: https://arxiv.org/abs/2603.09725
