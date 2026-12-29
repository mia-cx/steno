# Small models for an 8 GB MacBook Air

Checked 29 December 2026. Only Whistle was run here. All 191 models are in [index.html](index.html), where you pick a Mode and a Mac. The data and rules are in [models.json](models.json). `python3 build.py` refreshes both, with the page itself in [template.html](template.html).

## Answer

| Mode | Default | Runner-up |
|---|---|---|
| Tab | Qwen3 1.7B Base, Q4 | Qwen3.5 2B Base, Q4 |
| Talk | Nemotron Labs Unified 0.6B, Q8 | Whisper small, on really limited machines |
| Talk clean-up | Qwen3 1.7B Base with its own adapter | Qwen3.5 2B chat with a prompt |
| Call, live | Nemotron Labs Unified 0.6B, Q8, with Nemotron 3 Diarization | None fits. Voxtral Realtime needs about 3.1 GB at Q4 (calculated) |
| Call, second pass | Cohere Transcribe 2.0 2B, Q8 with nothing else loaded, else Q4 | Cohere Nano, Q8 |
| Call, notes | Qwen3.5 2B chat, Q4 | Gemma 4 E2B chat, from 16 GB |

**Tab: Qwen3 1.7B Base.** Training decides this one. A 4-bit run of its chat version peaked at [3.06 GB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (measured). The same kind of run on Qwen3.5 2B took [5.9 GB](https://github.com/sciences44/mlx-lora-finetune) (measured). On the multilingual score the two are level: [50.3 and 50.0](https://arxiv.org/html/2611.16956v1#A4.T18) (measured).

**Qwen3.5 2B Base is second for one reason that may go away.** The Mac trainer has no fast training path for this design, so it steps through the text one token at a time ([issue 1956](https://github.com/ml-explore/mlx-lm/issues/1956)). A fix is [open but not merged](https://github.com/ml-explore/mlx-lm/pull/2021). Look again when it lands.

**Talk: Nemotron Labs Unified.** One model covers Talk and live Calls: 25 languages, live text, a word list on finished recordings and 4.74% of English words wrong. Whisper small steps in on really limited machines, with 98 languages in 171 MB and 6.51% wrong. A default has to be good enough for most people, so no single other language decides it.

**Cohere Nano is the most accurate small option in English**, at 4.05%, but it has no live text and no word list. It handled 11 seconds of speech in [0.22 seconds on an 8 GB M1](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-transcribe-2.0-nano.md) (claimed). Its clean style already removes fillers, repeats and false starts. Its weak spot is mixed language: [14.91% errors against 7.05%](https://huggingface.co/CohereLabs/cohere-transcribe-2.0) for the 2B (claimed). Cohere also says that automatic language detection gets worse on short clips, more so for Nano. Test Parakeet Ultra next to it on mixed sentences.

**Talk and live Calls could share one model.** Nemotron Labs Unified also handles finished recordings. Its Dutch error rate is higher than Nano's, 7.75% against 5.38%. It takes a [list of the owner's own words](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/prompting.md) on finished recordings, and Cohere's models don't. Live text ignores that list. Test it against Nano for Talk.

**Call.** Live text and voices fit. Notes next to them do not: with an hour of talk in view, Qwen3.5 2B needs 1.70 GB instead of the 1.52 GB I counted before. The safe plan is to write notes after the Call on 8 GB, and during it on larger Macs.

## Memory budget

- 8 GB is 8.6 billion bytes. All GB here are billions of bytes.
- macOS needs [2.0 to 2.5 GB](https://acumen.llc/blog/2026-09-09-running-local-llms-8gb-mac-mini/) (claimed, one author with an 8 GB M1 Mac mini).
- Normal apps: 2.5 GB (estimate). The app itself and slack: 0.6 GB (estimate).
- That leaves **about 3 GB for models**. With the app's models unloaded, training gets about 3.6 GB.
- The graphics chip may use about [5.3 GiB](https://github.com/economyofwisdom/communitytokens.org/issues/401) of an 8 GB Mac by default (claimed). That is not the tight limit here.

| Setup | Memory | Result |
|---|---:|---|
| Tab alone | 1.56 GB (calculated) | fits |
| Talk alone, built-in clean style | 0.76 GB (calculated) | fits |
| Talk alone, text model cleans up | 2.32 GB (calculated) | fits |
| Tab and Talk | 2.66 GB (calculated) | fits |
| Call, live text and voices, two sources sharing weights | 1.47 GB (calculated) | fits |
| Call, live text and voices, weights loaded twice | 2.21 GB (calculated) | fits |
| Call plus running notes, sharing weights | 3.17 GB (calculated) | does not fit |
| Call plus running notes, weights loaded twice | 3.91 GB (calculated) | does not fit |
| Call plus Tab, sharing weights | 3.03 GB (calculated) | tight |
| Call plus Tab, weights loaded twice | 3.77 GB (calculated) | does not fit |
| Second pass after a Call, Q4 | 1.64 GB (calculated) | fits |
| Second pass after a Call, Q8 | 2.59 GB (calculated) | fits |
| Learning your style | 3.06 GB (measured) | tight |

Larger Macs, all estimates. I assume the same 2.5 GB for macOS and 4 to 10 GB for apps. From 24 GB up, the graphics chip's limit decides:

| Mac | Free for models | Free for training |
|---|---:|---:|
| 8 GB | 3.0 GB | 3.6 GB |
| 16 GB | 10.1 GB | 10.7 GB |
| 24 GB | 17.2 GB | 17.2 GB |
| 32 GB | 22.9 GB | 22.9 GB |
| 48 GB | 38.7 GB | 38.7 GB |
| 64 GB | 51.5 GB | 51.5 GB |

How the sums work:

- Text model: Q4 file, plus the cache, plus scratch space of 0.2 GB, or 0.5 GB for files over 4 GB (estimates). The cache holds 2,048 tokens for Tab and clean-up, and 16,384 for notes. Cache per token is layers x key-value heads x head size x 2 x 2 bytes. For Qwen3 1.7B that is 28 x 8 x 128 x 4 = 114,688 bytes, or 0.23 GB. The Tab rows add a 0.02 GB adapter.
- The scratch estimate leans on one measurement: Gemma 4 E2B held [1,616 MiB, with 1.20 GiB of weights](https://dev.to/gde/gemma-4-e2b-on-a-laptops-integrated-radeon-gpu-with-llamacpp-vulkan-and-a-speculative-drafter-nif), on a Radeon laptop that used 220 MiB before the start. That leaves about 170 MiB for cache and scratch.
- Speech model: Q8 file plus [0.235 GB scratch](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-v2.md#memory), claimed for Cohere and borrowed for the others.
- A Call with the mic and one app needs two live streams, and one loaded model serves only one. Whether two copies share their weights in memory is untested. It decides if notes or Tab can stay on during a Call.

## Learning your style on the same Mac

1. **Train** Qwen3 1.7B Base with mlx-lm. There is no ready-made 4-bit MLX copy of the base from mlx-community, so convert it yourself. The chat copy is [0.97 GB](https://huggingface.co/mlx-community/Qwen3-1.7B-4bit/tree/3b1b1768f8f8cf8351c712464f906e86c2b8269e).
2. **Convert** the adapter. mlx-lm stores it in its own layout, and llama.cpp reads the PEFT layout. The step in between renames and flips the matrices and sets alpha to scale x rank. [loraport](https://github.com/LeeGyeongPil/loraport) does this, but it is a new tool and its author did not test loading on a Mac.
3. **Load** it beside the base with [convert_lora_to_gguf.py](https://github.com/ggml-org/llama.cpp/blob/e7cf044795a45a80a7882f2399a462ab7135e521/convert_lora_to_gguf.py) and `--lora`. I read this path in the code for Qwen3. I found no published example of the full route.

The 3.06 GB run used rank 8, the last 16 layers, batches of 4 and short examples on an M4 with 24 GB, using mlx-lm 0.32.2. The article is accurate on its settings and calls it LoRA; the 4-bit base makes it QLoRA. For Tab, start with batch 1, 512 tokens and gradient checkpointing. The total tokens per step then stay close to that run, so expect about 3 GB or less (calculated, not run). The adapter is [20 MB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (measured).

**Other models.** Ten rows on the page use a measured training peak. The other 93 use one formula, set so that Qwen3 1.7B gives its measured 3.06 GB: the 4-bit weights, plus 512 tokens times (8 x vocabulary + 16 layers x 87.6 x width) bytes. Qwen3.5 gets 0.3 GB extra per value head, taken from [a run on its 4B base](https://github.com/ml-explore/mlx-lm/issues/1956). As a check, the formula gives 11.1 GB for Mistral Nemo 12B Base, where [a run on its chat version](https://github.com/sciences44/mlx-lora-finetune) took 8.2 GB. So expect it to guess high.

**Trap with Qwen3.5.** Since [12 November 2026](https://github.com/ggml-org/llama.cpp/issues/33843) llama.cpp stores some of its tensors merged. I read the file headers: the [popular Q4 file](https://huggingface.co/mradermacher/Qwen3.5-2B-Base-GGUF) still has the old layout, so an adapter made today refuses to load on it. Convert the base yourself with the same llama.cpp version.

## Can one model do Tab and clean-up?

Probably, with one adapter per job. llama-server [picks adapters per request](https://github.com/ggml-org/llama.cpp/blob/e7cf044795a45a80a7882f2399a462ab7135e521/tools/server/README.md). A switch [throws away the cached text](https://github.com/ggml-org/llama.cpp/issues/32123), so give each job its own context.

- For: people have shipped English clean-up models built on [Qwen3 1.7B](https://huggingface.co/herald-dictation/herald-cleanup-1.7B-GGUF) and [Qwen3 0.6B](https://huggingface.co/superwhisper/s1-mini). They start from the chat version, not the base.
- Against: none of the 12 clean-up models I opened lists Dutch. You need your own Dutch and mixed examples.
- For notes, start with a chat model. Summing up a Call is further from what a base model does.

## The tables

- [Tab on 8 GB](index.html#mode=tab), [Talk on 8 GB](index.html#mode=talk), [Call on 8 GB](index.html#mode=call)
- [Only models that can learn on an 8 GB Mac](index.html#mode=tab&learn=1&rest=hide)

How to read them:

- Dutch rank is the average rank on [EuroEval Dutch](https://euroeval.com/leaderboards/dutch). Lower is better, and the ranges of close models overlap. 46 of the 105 text models have none.
- The multilingual score averages 45 languages. Higher is better.
- Finished recordings are scored on FLEURS, which is clean read-aloud speech. Live scores name their own test set. Nemotron Labs Unified is averaged over several sets, so its 9.07% can't be compared with Voxtral Realtime's 7.07% on FLEURS.

What stands out for speech:

- Q4 costs almost nothing on English for Cohere: every size is [within 0.03 points](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-v2.md#quantization) (claimed). Dutch at Q4 was not published.
- Use Q8 when word times matter.
- Of the models transcribe.cpp runs, none under 400 million parameters gets Dutch right. Whisper small, the best of them, misses 18.48%.
- [TinyASR](https://huggingface.co/TelegramMessenger/TinyASR) misses 11.3% of Dutch words with a file of about 38 MB and has live text (claimed). transcribe.cpp can't run it yet, and its GPL-3.0 licence sets terms for an app that ships it.
- [Whistle](https://huggingface.co/Cactus-Compute/whistle) is only 16.9 MB, with live text and a word list. It misses 29.92% of Dutch words and 13.61% of English ones in [our own run](whistle/README.md) (measured). It needs its own engine.
- GigaAM v4 already works in transcribe.cpp, but covers only Russian and English.

## Larger Macs

The defaults are chosen for 8 GB. These rank better in Dutch and fit with room to spare. All sizes are estimates:

| Mac | Tab, and can learn | Notes |
|---|---|---|
| 16 GB | Ministral 3 8B Base, 5.98 GB | Gemma 4 12B, 8.49 GB |
| 32 GB | Ministral 3 14B Base, 9.07 GB | Mistral Small 3.2 24B, 17.52 GB |

## Ruled out

- **[Lara Mini Base](https://huggingface.co/translated/Lara-4-Mini-Base):** the best Dutch average in [its own paper](https://arxiv.org/html/2611.16956v1#A4.T23), 59.8 against 57.3 for the next model. Its licence forbids commercial use, and neither llama.cpp nor mlx-lm supports it.
- **olmicro:** English only.
- **Dutch-only models:** the search turned up only small GPT-2 experiments.

## Still unknown

1. Dutch quality of Qwen3 1.7B **Base**. Only its chat version is ranked.
2. Dutch and English mixed in one text. No test exists for any text or speech model here.
3. Speed of the Tab model on an Air. I found no measured run. Memory speed caps it near 62 tokens a second on an M1 (calculated: 68 GB/s divided by the 1.11 GB file). A same-sized model reached [30.2 on an M1 at 8-bit](https://llmcheck.net/benchmarks) (measured).
4. What macOS 27 and normal apps leave free on a real 8 GB Mac. I found no controlled test.
5. Real memory of Gemma 4 E2B on a Mac. The page counts the whole file, 3.15 GB for notes. Part of it can stay on disk, which would put it near 1.5 GB and back within reach of 8 GB.
6. Which source is right about Gemma 4 E2B Base in Dutch. The Lara paper puts it on top of its peers, EuroEval near the bottom.
7. Whether an adapter trained on the MLX 4-bit copy behaves the same on the Q4 GGUF.

## Test these on the Mac

1. Qwen3 1.7B Base against Qwen3.5 2B Base, with Gemma 4 E2B as the yardstick, on your own Dutch, English and mixed text.
2. One full training round with Qwen3 1.7B Base: train, convert, load. Do this first, because it can overturn the Tab pick.
3. Cohere Nano against Parakeet Ultra on short mixed dictation.
4. Two live streams plus diarization, and what the second copy costs.
5. Notes from Qwen3.5 2B against Gemma 4 E2B chat.
