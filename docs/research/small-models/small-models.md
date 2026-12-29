# Small models for an 8 GB MacBook Air

Checked 29 December 2026. No model was run. The sortable version is [index.html](index.html), the data is [models.json](models.json).

## Answer

| Mode | Default | Runner-up |
|---|---|---|
| Tab | Qwen3 1.7B Base, Q4 | Qwen3.5 2B Base, Q4 |
| Talk | Cohere Transcribe 2.0 Nano, Q8 | Parakeet Ultra, Q8 |
| Talk clean-up | Qwen3 1.7B Base with its own adapter | Qwen3.5 2B chat with a prompt |
| Call, live | Nemotron Labs Unified 0.6B, Q8, with Nemotron 3 Diarization | None fits. Voxtral Realtime needs about 3.1 GB at Q4 (calculated) |
| Call, second pass | Cohere Transcribe 2.0 2B, Q4 | Cohere Nano, Q8 |
| Call, notes | Qwen3.5 2B chat, Q4 | Gemma 4 E2B chat |

**Tab: Qwen3 1.7B Base.** Training decides this one. A 4-bit run of its chat version peaked at [3.06 GB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (measured). The same kind of run on Qwen3.5 2B took [5.9 GB](https://github.com/sciences44/mlx-lora-finetune) (measured). On the multilingual score the two are level: [50.3 and 50.0](https://arxiv.org/html/2611.16956v1#A4.T18) (measured).

**Qwen3.5 2B Base is second for one reason that may go away.** The Mac trainer has no fast training path for this design, so it steps through the text one token at a time ([issue 1956](https://github.com/ml-explore/mlx-lm/issues/1956)). A fix is [open but not merged](https://github.com/ml-explore/mlx-lm/pull/2021). Look again when it lands.

**Talk: Cohere Nano.** It handled 11 seconds of speech in [0.22 seconds on an 8 GB M1](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-transcribe-2.0-nano.md) (claimed). Its clean style already removes fillers, repeats and false starts. Its weak spot is mixed language: [14.91% errors against 7.05%](https://huggingface.co/CohereLabs/cohere-transcribe-2.0) for the 2B (claimed). Cohere also says that automatic language detection gets worse on short clips, more so for Nano. Test Parakeet Ultra next to it on mixed sentences.

**Talk and live Calls could share one model.** Nemotron Labs Unified also handles finished recordings. Its Dutch error rate is higher than Nano's, 7.75% against 5.38%. It takes a [list of the owner's own words](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/prompting.md) on finished recordings, and Cohere's models don't. Live text ignores that list. Test it against Nano for Talk.

**Call.** Live text and voices fit. Notes next to them are at the limit. The safe plan is to write notes after the Call on 8 GB, and during it on larger Macs.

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
| Call plus running notes, sharing weights | 2.98 GB (calculated) | tight |
| Call plus running notes, weights loaded twice | 3.72 GB (calculated) | does not fit |
| Call plus Tab, sharing weights | 3.03 GB (calculated) | tight |
| Call plus Tab, weights loaded twice | 3.77 GB (calculated) | does not fit |
| Second pass after a Call | 1.64 GB (calculated) | fits |
| Learning your style | 3.06 GB (measured) | tight |

How the sums work:

- Text model: Q4 file, plus the cache for 2,048 tokens, plus 0.2 GB scratch space (estimate). Cache per token is layers x key-value heads x head size x 2 x 2 bytes. For Qwen3 1.7B that is 28 x 8 x 128 x 4 = 114,688 bytes, or 0.23 GB. The Tab rows add a 0.02 GB adapter.
- The scratch estimate leans on one measurement: Gemma 4 E2B held [1,616 MiB, with 1.20 GiB of weights](https://dev.to/gde/gemma-4-e2b-on-a-laptops-integrated-radeon-gpu-with-llamacpp-vulkan-and-a-speculative-drafter-nif), on a Radeon laptop that used 220 MiB before the start. That leaves about 170 MiB for cache and scratch.
- Speech model: Q8 file plus [0.235 GB scratch](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-v2.md#memory), claimed for Cohere and borrowed for the others.
- A Call with the mic and one app needs two live streams, and one loaded model serves only one. Whether two copies share their weights in memory is untested. It decides if notes or Tab can stay on during a Call.

## Learning your style on the same Mac

1. **Train** Qwen3 1.7B Base with mlx-lm. There is no ready-made 4-bit MLX copy of the base from mlx-community, so convert it yourself. The chat copy is [0.97 GB](https://huggingface.co/mlx-community/Qwen3-1.7B-4bit/tree/3b1b1768f8f8cf8351c712464f906e86c2b8269e).
2. **Convert** the adapter. mlx-lm stores it in its own layout, and llama.cpp reads the PEFT layout. The step in between renames and flips the matrices and sets alpha to scale x rank. [loraport](https://github.com/LeeGyeongPil/loraport) does this, but it is a new tool and its author did not test loading on a Mac.
3. **Load** it beside the base with [convert_lora_to_gguf.py](https://github.com/ggml-org/llama.cpp/blob/e7cf044795a45a80a7882f2399a462ab7135e521/convert_lora_to_gguf.py) and `--lora`. I read this path in the code for Qwen3. I found no published example of the full route.

The 3.06 GB run used rank 8, the last 16 layers, batches of 4 and short examples on an M4 with 24 GB, using mlx-lm 0.32.2. The article is accurate on its settings and calls it LoRA; the 4-bit base makes it QLoRA. For Tab, start with batch 1, 512 tokens and gradient checkpointing. The total tokens per step then stay close to that run, so expect about 3 GB or less (calculated, not run). The adapter is [20 MB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (measured).

**Trap with Qwen3.5.** Since [12 November 2026](https://github.com/ggml-org/llama.cpp/issues/33843) llama.cpp stores some of its tensors merged. I read the file headers: the [popular Q4 file](https://huggingface.co/mradermacher/Qwen3.5-2B-Base-GGUF) still has the old layout, so an adapter made today refuses to load on it. Convert the base yourself with the same llama.cpp version.

## Can one model do Tab and clean-up?

Probably, with one adapter per job. llama-server [picks adapters per request](https://github.com/ggml-org/llama.cpp/blob/e7cf044795a45a80a7882f2399a462ab7135e521/tools/server/README.md). A switch [throws away the cached text](https://github.com/ggml-org/llama.cpp/issues/32123), so give each job its own context.

- For: people have shipped English clean-up models built on [Qwen3 1.7B](https://huggingface.co/herald-dictation/herald-cleanup-1.7B-GGUF) and [Qwen3 0.6B](https://huggingface.co/superwhisper/s1-mini). They start from the chat version, not the base.
- Against: none of the 12 clean-up models I opened lists Dutch. You need your own Dutch and mixed examples.
- For notes, start with a chat model. Summing up a Call is further from what a base model does.

## Text models for Tab

Dutch rank is the [EuroEval Dutch](https://euroeval.com/leaderboards/dutch) average rank of 26 December 2026. Lower is better. The ranges of close models overlap. The multilingual score averages 45 languages, and higher is better.

| Model | Licence | Dutch rank | Multilingual | Q4 / Q8 file | Running | Training peak |
|---|---|---|---|---|---|---|
| [Qwen3 1.7B Base](https://huggingface.co/Qwen/Qwen3-1.7B-Base/tree/ea980cb0a6c2ae4b936e82123acc929f1cec04c1) `ea980cb0`, 1.72B, 2025-04-28 | apache-2.0 | unknown | [50.3](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [1.11 GB](https://huggingface.co/mradermacher/Qwen3-1.7B-Base-GGUF/tree/7b0494b4ddf6e7aa1ca2da0b2f398be382dd0ea8) (measured) / [1.83 GB](https://huggingface.co/mradermacher/Qwen3-1.7B-Base-GGUF/tree/7b0494b4ddf6e7aa1ca2da0b2f398be382dd0ea8) (measured) | [1.54 GB](https://huggingface.co/Qwen/Qwen3-1.7B-Base/blob/ea980cb0a6c2ae4b936e82123acc929f1cec04c1/config.json) (calculated) | [3.06 GB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (measured) |
| [Qwen3.5 2B Base](https://huggingface.co/Qwen/Qwen3.5-2B-Base/tree/b1485b2fa6dfa1287294f269f5fb618e03d52d7c) `b1485b2f`, 2.27B, 2026-02-28 | apache-2.0 | [2.89](https://euroeval.com/leaderboards/dutch) (measured) | [50.0](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [1.27 GB](https://huggingface.co/mradermacher/Qwen3.5-2B-Base-GGUF/tree/85875686059c8887714b9cfbe4f091efc5484a2d) (measured) / [2.01 GB](https://huggingface.co/mradermacher/Qwen3.5-2B-Base-GGUF/tree/85875686059c8887714b9cfbe4f091efc5484a2d) (measured) | [1.52 GB](https://huggingface.co/Qwen/Qwen3.5-2B-Base/blob/b1485b2fa6dfa1287294f269f5fb618e03d52d7c/config.json) (calculated) | [5.9 GB](https://github.com/sciences44/mlx-lora-finetune) (measured) |
| [Gemma 4 E2B](https://huggingface.co/google/gemma-4-E2B/tree/433813a669639fd7eaa83155828e9000ed357d53) `433813a6`, 5.12B, 2026-03-02 | apache-2.0 | [3.63](https://euroeval.com/leaderboards/dutch) (measured) | [53.3](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [3.43 GB](https://huggingface.co/mradermacher/gemma-4-E2B-GGUF/tree/8ac9604b5142320322af3b5dc0ab411ddff89343) (measured) / [4.97 GB](https://huggingface.co/mradermacher/gemma-4-E2B-GGUF/tree/8ac9604b5142320322af3b5dc0ab411ddff89343) (measured) | unknown | [6.7 GB](https://github.com/VincentGourbin/gemma-4-swift-mlx#training-profiles) (measured) |
| [Qwen3.5 0.8B Base](https://huggingface.co/Qwen/Qwen3.5-0.8B-Base/tree/dc7cdfe2ee4154fa7e30f5b51ca41bfa40174e68) `dc7cdfe2`, 0.87B, 2026-02-28 | apache-2.0 | [3.26](https://euroeval.com/leaderboards/dutch) (measured) | [44.3](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [0.53 GB](https://huggingface.co/mradermacher/Qwen3.5-0.8B-Base-GGUF/tree/d98ffedc21f95bcd34909d356dffa47cffcd0066) (measured) / [0.81 GB](https://huggingface.co/mradermacher/Qwen3.5-0.8B-Base-GGUF/tree/d98ffedc21f95bcd34909d356dffa47cffcd0066) (measured) | [0.77 GB](https://huggingface.co/Qwen/Qwen3.5-0.8B-Base/blob/dc7cdfe2ee4154fa7e30f5b51ca41bfa40174e68/config.json) (calculated) | [3.9 GB](https://github.com/sciences44/mlx-lora-finetune) (measured) |
| [Qwen3 0.6B Base](https://huggingface.co/Qwen/Qwen3-0.6B-Base/tree/da87bfb608c14b7cf20ba1ce41287e8de496c0cd) `da87bfb6`, 0.60B, 2025-04-28 | apache-2.0 | unknown | [43.1](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [0.40 GB](https://huggingface.co/mradermacher/Qwen3-0.6B-Base-GGUF/tree/b8b11a6dbbb14c739e25018f3f77abac860c28f4) (measured) / [0.64 GB](https://huggingface.co/mradermacher/Qwen3-0.6B-Base-GGUF/tree/b8b11a6dbbb14c739e25018f3f77abac860c28f4) (measured) | [0.83 GB](https://huggingface.co/Qwen/Qwen3-0.6B-Base/blob/da87bfb608c14b7cf20ba1ce41287e8de496c0cd/config.json) (calculated) | [about 3.1 GB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (calculated) |
| [Apertus v1.1 1.5B](https://huggingface.co/swiss-ai/Apertus-v1.1-1.5B/tree/dbe8919b2f0389888bada6b3a19e81e0ef4286c1) `dbe8919b`, 1.51B, 2026-02-18 | apache-2.0 | [3.30](https://euroeval.com/leaderboards/dutch) (measured) | [44.8](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [0.98 GB](https://huggingface.co/mradermacher/Apertus-v1.1-1.5B-GGUF/tree/9aab9159033b18a38144515ca2c28a1b5a564d3d) (measured) / [1.61 GB](https://huggingface.co/mradermacher/Apertus-v1.1-1.5B-GGUF/tree/9aab9159033b18a38144515ca2c28a1b5a564d3d) (measured) | [1.25 GB](https://huggingface.co/swiss-ai/Apertus-v1.1-1.5B/blob/dbe8919b2f0389888bada6b3a19e81e0ef4286c1/config.json) (calculated) | [about 3.1 GB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (calculated) |
| [EuroLLM 1.7B 2512](https://huggingface.co/utter-project/EuroLLM-1.7B-2512/tree/9ec691a0f61de89db16f1192022468d50d99ec4b) `9ec691a0`, 1.66B, 2025-06-07 | apache-2.0 | unknown | [40.1](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [1.05 GB](https://huggingface.co/mradermacher/EuroLLM-1.7B-2512-GGUF/tree/63e7a7a055529aa2a6f3501777e226032e3bc2a0) (measured) / [1.76 GB](https://huggingface.co/mradermacher/EuroLLM-1.7B-2512-GGUF/tree/63e7a7a055529aa2a6f3501777e226032e3bc2a0) (measured) | [1.45 GB](https://huggingface.co/utter-project/EuroLLM-1.7B-2512/blob/9ec691a0f61de89db16f1192022468d50d99ec4b/config.json) (calculated) | [about 3.1 GB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (calculated) |
| [Granite 4.0 1B Base](https://huggingface.co/ibm-granite/granite-4.0-1b-base/tree/15148e99f8ca689325e2067ba282b23dec6670c7) `15148e99`, 1.63B, 2025-10-07 | apache-2.0 | unknown | [42.5](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [1.02 GB](https://huggingface.co/ibm-granite/granite-4.0-1b-base-GGUF/tree/9f68bba9c8f7882058e405606faaa21b7d3a5707) (measured) / [1.74 GB](https://huggingface.co/ibm-granite/granite-4.0-1b-base-GGUF/tree/9f68bba9c8f7882058e405606faaa21b7d3a5707) (measured) | [1.39 GB](https://huggingface.co/ibm-granite/granite-4.0-1b-base/blob/15148e99f8ca689325e2067ba282b23dec6670c7/config.json) (calculated) | [about 3.1 GB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (calculated) |
| [LFM3 1.7B Base](https://huggingface.co/LiquidAI/LFM3-1.7B-Base/tree/9078183e52eccec520d59cbd482ab1562709634e) `9078183e`, 1.73B, 2026-10-26 | lfm1.0 | unknown | [46.7](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [1.10 GB](https://huggingface.co/mradermacher/LFM3-1.7B-Base-GGUF/tree/d38a4ad4d8c96fe96100848c5bc0cc058c4f298b) (measured) / [1.85 GB](https://huggingface.co/mradermacher/LFM3-1.7B-Base-GGUF/tree/d38a4ad4d8c96fe96100848c5bc0cc058c4f298b) (measured) | [1.33 GB](https://huggingface.co/LiquidAI/LFM3-1.7B-Base/blob/9078183e52eccec520d59cbd482ab1562709634e/config.json) (calculated) | [about 3.1 GB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (calculated) |
| [Ministral 3 3B Base](https://huggingface.co/mistralai/Ministral-3-3B-Base-2512/tree/6f9c4b12a95b139af68670a6713616b757923735) `6f9c4b12`, 3.85B, 2025-10-31 | apache-2.0 | unknown | [55.4](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [2.15 GB](https://huggingface.co/mradermacher/Ministral-3-3B-Base-2512-GGUF/tree/cdb5d25e1a9bbaba4a2a1c03720d29ce5059cbe0) (measured) / [3.65 GB](https://huggingface.co/mradermacher/Ministral-3-3B-Base-2512-GGUF/tree/cdb5d25e1a9bbaba4a2a1c03720d29ce5059cbe0) (measured) | [2.56 GB](https://huggingface.co/mistralai/Ministral-3-3B-Base-2512/blob/6f9c4b12a95b139af68670a6713616b757923735/config.json) (calculated) | unknown |

## Text models for clean-up and notes

| Model | Licence | Dutch rank | Multilingual | Q4 / Q8 file | Running | Training peak |
|---|---|---|---|---|---|---|
| [Qwen3 1.7B Base](https://huggingface.co/Qwen/Qwen3-1.7B-Base/tree/ea980cb0a6c2ae4b936e82123acc929f1cec04c1) `ea980cb0`, 1.72B, 2025-04-28 | apache-2.0 | unknown | [50.3](https://arxiv.org/html/2611.16956v1#A4.T18) (measured) | [1.11 GB](https://huggingface.co/mradermacher/Qwen3-1.7B-Base-GGUF/tree/7b0494b4ddf6e7aa1ca2da0b2f398be382dd0ea8) (measured) / [1.83 GB](https://huggingface.co/mradermacher/Qwen3-1.7B-Base-GGUF/tree/7b0494b4ddf6e7aa1ca2da0b2f398be382dd0ea8) (measured) | [1.54 GB](https://huggingface.co/Qwen/Qwen3-1.7B-Base/blob/ea980cb0a6c2ae4b936e82123acc929f1cec04c1/config.json) (calculated) | [3.06 GB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (measured) |
| [Qwen3.5 2B](https://huggingface.co/Qwen/Qwen3.5-2B/tree/15852e8c16360a2fea060d615a32b45270f8a8fc) `15852e8c`, 2.27B, 2026-02-28 | apache-2.0 | [2.57](https://euroeval.com/leaderboards/dutch) (measured) | unknown | [1.27 GB](https://huggingface.co/lmstudio-community/Qwen3.5-2B-GGUF/tree/bb84e11355a036e28f080c7793fa6d22b7c4e344) (measured) / [2.01 GB](https://huggingface.co/lmstudio-community/Qwen3.5-2B-GGUF/tree/bb84e11355a036e28f080c7793fa6d22b7c4e344) (measured) | [1.52 GB](https://huggingface.co/Qwen/Qwen3.5-2B/blob/15852e8c16360a2fea060d615a32b45270f8a8fc/config.json) (calculated) | [5.9 GB](https://github.com/sciences44/mlx-lora-finetune) (measured) |
| [Gemma 4 E2B chat](https://huggingface.co/google/gemma-4-E2B-it/tree/4adf15748de9e1a0097b6274cee9c15836c41c37) `4adf1574`, 5.12B, 2026-03-02 | apache-2.0 | [2.46](https://euroeval.com/leaderboards/dutch) (measured) | unknown | [2.84 GB](https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/tree/2a8538c2e2d4687953a86c422c7c623cfd022880) (measured) / [4.97 GB](https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/tree/2a8538c2e2d4687953a86c422c7c623cfd022880) (measured) | unknown | [6.7 GB](https://github.com/VincentGourbin/gemma-4-swift-mlx#training-profiles) (measured) |
| [Qwen3 1.7B chat](https://huggingface.co/Qwen/Qwen3-1.7B/tree/70d244cc86ccca08cf5af4e1e306ecf908b1ad5e) `70d244cc`, 2.03B, 2025-04-27 | apache-2.0 | [2.75](https://euroeval.com/leaderboards/dutch) (measured) | unknown | [1.11 GB](https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/tree/d7f544eead698dbd1f15126ef60b45a1e1933222) (measured) / [1.83 GB](https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/tree/d7f544eead698dbd1f15126ef60b45a1e1933222) (measured) | [1.54 GB](https://huggingface.co/Qwen/Qwen3-1.7B/blob/70d244cc86ccca08cf5af4e1e306ecf908b1ad5e/config.json) (calculated) | [3.06 GB](https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d) (measured) |
| [DFM Mimir v1.8](https://huggingface.co/danish-foundation-models/DFM-Mimir-v1.8/tree/f0e2ae975b2b3feaa56db344d4f9d3ce0f30be85) `f0e2ae97`, 1.79B, 2026-11-09 | apache-2.0 | [2.06](https://euroeval.com/leaderboards/dutch) (measured) | unknown | [1.17 GB](https://huggingface.co/danish-foundation-models/DFM-Mimir-v1.8-GGUF/tree/b0b0d7715c685411e4e31673189e85caacc6cf65) (measured) / [1.91 GB](https://huggingface.co/danish-foundation-models/DFM-Mimir-v1.8-GGUF/tree/b0b0d7715c685411e4e31673189e85caacc6cf65) (measured) | [2.98 GB](https://huggingface.co/danish-foundation-models/DFM-Mimir-v1.8/blob/f0e2ae975b2b3feaa56db344d4f9d3ce0f30be85/config.json) (calculated) | unknown |

## Speech

Numbers for accuracy come from the transcribe.cpp catalog, on clean read-aloud speech. This adds to the earlier speech research.

- Q4 costs almost nothing on English for Cohere: every size is [within 0.03 points](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-v2.md#quantization) (claimed). Dutch at Q4 was not published.
- Use Q8 when word times matter.
- No model under 400 million parameters gets Dutch right. Whisper small, the best of them, misses 18.48%.

| Model | Job | Licence | Dutch errors | Mixed errors | Q4 / Q8 file | Running | Speed |
|---|---|---|---|---|---|---|---|
| [Cohere Transcribe 2.0 Nano](https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/tree/e964315c3683c5c767418452ccce0819f455ac11) | talk, after | apache-2.0 | [5.38%](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/cohere-transcribe-2.0-nano.json) (claimed) | [14.91%](https://huggingface.co/CohereLabs/cohere-transcribe-2.0) (claimed) | [0.33 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/cohere-transcribe-2.0-nano.json) (measured) / [0.53 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/cohere-transcribe-2.0-nano.json) (measured) | [0.76 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-v2.md#memory) (calculated) | [0.22 s for 11 s of speech](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-transcribe-2.0-nano.md) (claimed) |
| [Parakeet Ultra](https://huggingface.co/handy-computer/parakeet-ultra-gguf/tree/a1539be1b849ea7463b88343e5277b373d0c4ea9) | talk | cc-by-4.0 | [6.70%](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/parakeet-ultra.json) (claimed) | unknown ([5.4%](https://arxiv.org/abs/2609.35645) for its parent Parakeet v3, on German with English) | [0.49 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/parakeet-ultra.json) (measured) / [0.74 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/parakeet-ultra.json) (measured) | [0.97 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/parakeet-ultra.json) (calculated) | [0.21 s for 35 s of speech](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/parakeet-ultra.md) (claimed) |
| [GigaAM Multilingual v2](https://huggingface.co/handy-computer/gigaam-multilingual-v2-e2e-rnnt-gguf) | talk | mit | [4.58%](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/gigaam-multilingual-v2-e2e-rnnt.json) (claimed) | unknown | [0.47 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/gigaam-multilingual-v2-e2e-rnnt.json) (measured) / [0.83 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/gigaam-multilingual-v2-e2e-rnnt.json) (measured) | [1.06 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/gigaam-multilingual-v2-e2e-rnnt.json) (calculated) | unknown |
| [Whisper small](https://huggingface.co/openai/whisper-small) | talk | apache-2.0 | [18.48%](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/whisper-small.json) (claimed) | unknown | [0.17 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/whisper-small.json) (measured) / [0.27 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/whisper-small.json) (measured) | [0.51 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/whisper-small.json) (calculated) | unknown |
| [Nemotron Labs Unified 0.6B](https://huggingface.co/handy-computer/nemotron-labs-unified-asr-0.6b-gguf/tree/b4e9896606dea32ab54d35ad8751e54864fb1af2) | live | OpenMDW 1.1 | [7.75%](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/nemotron-labs-unified-asr-0.6b.json) (claimed) | unknown ([5.4%](https://arxiv.org/abs/2609.35645) for its parent Parakeet v3, on German with English) | [0.49 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/nemotron-labs-unified-asr-0.6b.json) (measured) / [0.74 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/nemotron-labs-unified-asr-0.6b.json) (measured) | [0.97 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/nemotron-labs-unified-asr-0.6b.json) (calculated) | unknown |
| [Voxtral Realtime 4B](https://huggingface.co/mistralai/Voxtral-Mini-4B-Realtime-2602) | live | apache-2.0 | [6.09%](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/voxtral-mini-4b-realtime-2602.json) (claimed) | unknown | [2.83 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/voxtral-mini-4b-realtime-2602.json) (measured) / [4.73 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/voxtral-mini-4b-realtime-2602.json) (measured) | [4.97 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/voxtral-mini-4b-realtime-2602.json) (calculated) | unknown |
| [Nemotron 3 Diarization](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/Nemotron-3-Diarization.md) | live | OpenMDW 1.1 | unknown | unknown | unknown / [0.11 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/Nemotron-3-Diarization.json) (measured) | [0.26 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/Nemotron-3-Diarization.md) (claimed) | [2% of real time](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/Nemotron-3-Diarization.md) (claimed) |
| [Cohere Transcribe 2.0 2B](https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf/tree/c5ee570b152bafdede71a08da15a10526d889209) | after | apache-2.0 | [4.48%](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/cohere-transcribe-2.0.json) (claimed) | [7.05%](https://huggingface.co/CohereLabs/cohere-transcribe-2.0) (claimed) | [1.40 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/cohere-transcribe-2.0.json) (measured) / [2.35 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/catalog/cohere-transcribe-2.0.json) (measured) | [1.64 GB](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-v2.md#memory) (calculated) | [2.27 s for 35 s of speech](https://github.com/handy-computer/transcribe.cpp/blob/fcdf11ce393741db1bf7a84c9d3b6d74c6684866/docs/models/cohere-transcribe-2.0.md) (claimed) |

## Ruled out

- **[Lara Mini Base](https://huggingface.co/translated/Lara-4-Mini-Base):** the best Dutch average in [its own paper](https://arxiv.org/html/2611.16956v1#A4.T23), 59.8 against 57.3 for the next model. Its licence forbids commercial use, and neither llama.cpp nor mlx-lm supports it.
- **MiniCPM5 1B and 2B:** their cards list English and Chinese only.
- **olmicro:** English only.
- **Tiny Aya:** non-commercial licence.
- **Dutch-only models:** the search turned up only small GPT-2 experiments.

## Still unknown

1. Dutch quality of Qwen3 1.7B **Base**. Only its chat version is ranked.
2. Dutch and English mixed in one text. No test exists for any text or speech model here.
3. Speed of the Tab model on an Air. I found no measured run. Memory speed caps it near 62 tokens a second on an M1 (calculated: 68 GB/s divided by the 1.11 GB file). A same-sized model reached [30.2 on an M1 at 8-bit](https://llmcheck.net/benchmarks) (measured).
4. What macOS 27 and normal apps leave free on a real 8 GB Mac. I found no controlled test.
5. Real memory of Gemma 4 E2B on a Mac. Part of it can stay on disk, which would put it near 1.5 GB.
6. Which source is right about Gemma 4 E2B Base in Dutch. The Lara paper puts it on top of its peers, EuroEval near the bottom.
7. Whether an adapter trained on the MLX 4-bit copy behaves the same on the Q4 GGUF.

## Test these on the Mac

1. Qwen3 1.7B Base against Qwen3.5 2B Base, with Gemma 4 E2B as the yardstick, on your own Dutch, English and mixed text.
2. One full training round with Qwen3 1.7B Base: train, convert, load. Do this first, because it can overturn the Tab pick.
3. Cohere Nano against Parakeet Ultra on short mixed dictation.
4. Two live streams plus diarization, and what the second copy costs.
5. Notes from Qwen3.5 2B against Gemma 4 E2B chat.
