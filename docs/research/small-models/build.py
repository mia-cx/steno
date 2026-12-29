#!/usr/bin/env python3
"""Collects the model data, applies the rules and writes models.json and index.html.

    python3 build.py          refetch anything older than six hours
    python3 build.py --fresh  refetch everything

- `RULES` is the one place that decides what a model can do and what it needs. It is
  copied into models.json as is, with the results next to each model, so another
  program can read either.
- `template.html` holds the page. It gets models.json pasted in and no other data.
- Responses are cached in the system temp folder, never next to the output.
- No model files are downloaded. For a few gated models the first 64 KB of a GGUF is
  read, because that part holds the model's dimensions.
"""
import csv, hashlib, html, io, json, re, struct, sys, tempfile, time, urllib.error, urllib.request
from concurrent.futures import ThreadPoolExecutor
from datetime import date
from pathlib import Path

HERE = Path(__file__).resolve().parent
CACHE = Path(tempfile.gettempdir()) / "small-models-cache"
MAX_AGE = 0 if "--fresh" in sys.argv else 6 * 3600
HF = "https://huggingface.co/"
GB = 1e9

# ---------------------------------------------------------------- rules

RULES = {
    "units": "1 GB is 1,000,000,000 bytes. A Mac's 8 GB is 8.59 of these.",
    "labels": {
        "measured": "A file size, a public benchmark, or a run someone published",
        "claimed": "Measured by the project that makes or ports the model",
        "estimated": "Worked out with the formulas in these rules",
    },
    "macs": {
        "formula": "free = total - macos - apps - app_and_slack, capped by gpu_share x total. free_for_training leaves out app_and_slack, because the app unloads its models first.",
        "macos_gb": 2.5,
        "app_and_slack_gb": 0.6,
        "gpu_share": {"up_to_32": 2 / 3, "above_32": 3 / 4},
        "apps_gb": {"8": 2.5, "16": 4, "24": 5, "32": 6, "48": 8, "64": 10},
        "label": "estimated",
        "sources": {
            "macos_gb": "https://acumen.llc/blog/2026-09-09-running-local-llms-8gb-mac-mini/",
            "gpu_share": "https://github.com/economyofwisdom/communitytokens.org/issues/401",
        },
    },
    "memory": {
        "text": "Q4 file + cache for context_tokens + scratch",
        "text_scratch_gb": {"file_up_to_4_gb": 0.2, "larger_file": 0.5},
        "speech": "(file + scratch) x streams + extra_gb_per_minute x minutes. Q8 when it fits, else Q4.",
        "tight_above_share_of_free": 0.9,
        "speech_scratch_gb": 0.235,
        "speech_scratch_source": "https://github.com/handy-computer/transcribe.cpp/blob/main/docs/models/cohere-v2.md#memory",
    },
    # `kind` is what a model must be, `needs` lists the facts it must have.
    # The first failing line gives the reason the page shows.
    "jobs": {
        "tab": {"mode": "tab", "label": "Tab", "kind": "text", "context_tokens": 2048,
                "needs": [{"fact": "variant", "is": "base", "reason": "Chat model, weak at continuing your sentence"}]},
        "talk_speech": {"mode": "talk", "label": "Speech", "kind": "speech", "streams": 1, "minutes": 1,
                        "needs": [{"fact": "transcribes", "is": True, "reason": "Tells voices apart, writes no text"}]},
        "talk_cleanup": {"mode": "talk", "label": "Clean-up", "kind": "text", "context_tokens": 2048,
                         "needs": [{"fact": "chat_or_trainable", "is": True, "reason": "Base model that can't be trained for this"}]},
        "call_live": {"mode": "call", "label": "Live text", "kind": "speech", "streams": 2, "minutes": 1,
                      "needs": [{"fact": "transcribes", "is": True, "reason": "Tells voices apart, writes no text"},
                                {"fact": "live", "is": True, "reason": "No live text"}]},
        "call_second_pass": {"mode": "call", "label": "Second pass", "kind": "speech", "streams": 1, "minutes": 60,
                             "needs": [{"fact": "transcribes", "is": True, "reason": "Tells voices apart, writes no text"}]},
        "call_voices": {"mode": "call", "label": "Voices", "kind": "speech", "streams": 1, "minutes": 60,
                        "needs": [{"fact": "separates_voices", "is": True, "reason": "Can't tell voices apart"}]},
        "call_notes": {"mode": "call", "label": "Notes", "kind": "text", "context_tokens": 16384,
                       "needs": [{"fact": "variant", "is": "chat", "reason": "Base model, can't follow a request for notes"},
                                 {"fact": "max_context", "at_least": 16384, "reason": "Too little context for a Call"}]},
    },
    "job_notes": {
        "streams": "A Call has the mic and one app. One loaded model serves one live stream, so live text counts two copies. Sharing one copy is untested.",
        "context_tokens": "2,048 tokens hold the text around the cursor. 16,384 hold roughly an hour of talk.",
    },
    "wrong_kind": {"text": "Turns speech into text, can't write", "speech": "Works with text, not sound"},
    "learning": {
        "formula": "weights_4bit + tokens x (8 x vocabulary + layers x bytes_per_unit x hidden_size) bytes, plus gated_gb_per_value_head for gated designs",
        "weights_4bit": "Q8 file x 4.5 / 8.5",
        "settings": {"tokens": 512, "batch": 1, "rank": 8, "layers": 16},
        "bytes_per_unit": 87.6,
        "bytes_per_unit_from": "Set so that Qwen3 1.7B gives the measured 3.06 GB, taking that run as 512 tokens per step",
        "gated_gb_per_value_head": 0.3,
        "gated_from": "Set by the run on Qwen3.5 4B Base. mlx-lm has no fast training path for this design yet.",
        "gated_fix": "https://github.com/ml-explore/mlx-lm/pull/2021",
        "needs": "mlx-lm has the architecture and llama.cpp converts it. Read in the code, not run.",
    },
    "word_list": {
        "source": "https://github.com/handy-computer/transcribe.cpp/blob/main/docs/prompting.md",
        "live_fix": "https://github.com/handy-computer/transcribe.cpp/pull/337",
        "families": ["whisper", "qwen3_asr", "granite_speech", "funasr_nano", "moss"],
        "parakeet": "Finished recordings only. Live text ignores the list until the fix is merged. CTC versions take none.",
    },
}

DEFAULTS = {  # job: {model id: mark}
    "tab": {"Qwen/Qwen3-1.7B-Base": "Default", "Qwen/Qwen3.5-2B-Base": "Runner-up"},
    "talk_speech": {"nemotron-labs-unified-asr-0.6b": "Default", "whisper-small": "Limited machines"},
    "talk_cleanup": {"Qwen/Qwen3-1.7B-Base": "Default", "Qwen/Qwen3.5-2B": "Runner-up"},
    "call_live": {"nemotron-labs-unified-asr-0.6b": "Default"},
    "call_second_pass": {"cohere-transcribe-2.0": "Default", "cohere-transcribe-2.0-nano": "Runner-up"},
    "call_voices": {"Nemotron-3-Diarization": "Default"},
    "call_notes": {"Qwen/Qwen3.5-2B": "Default", "google/gemma-4-E2B-it": "Runner-up"},
}

# ---------------------------------------------------------------- sources

EURO_LANGS = "bg hr cs da nl en et fi fr de el hu ga it lv lt mt pl pt ro sk sl es sv".split()
MANY = lambda claim, url: {"claim": claim, "source": url}
QWEN3_LANGS = ("en fr pt de ro sv da bg ru cs el uk es nl sk hr pl lt no fa sl gu lv it ne mr be sr hi sq is bn gl or "
               "zh my ar he mt id ms tl ta te kn ml tr az uz kk ba tt th lo fi et hu vi km ja ko ka eu ht sw").split()
QWEN3_BLOG = "https://qwenlm.github.io/blog/qwen3/"
FAMILY_LANGS = {  # used only when the model card has no language list
    "Qwen/Qwen3-": {"list": QWEN3_LANGS, "source": QWEN3_BLOG},
    "Qwen/Qwen": MANY("201 languages, not named on the card", HF + "Qwen/Qwen3.5-2B-Base"),
    "google/gemma": MANY("Over 140 languages, not named on the card", "https://ai.google.dev/gemma/docs/core"),
    "swiss-ai/": MANY("Over 1,800 languages, not named on the card", HF + "swiss-ai/Apertus-v1.1-1.5B"),
    "ibm-granite/": {"list": "en de es fr ja pt ar cs it ko nl zh".split(), "source": HF + "ibm-granite/granite-4.0-1b-base"},
    "danish-foundation-models/": {"list": ["da", "en"], "source": HF + "danish-foundation-models/DFM-Mimir-v1.5"},
    "HuggingFaceTB/": {"list": "en fr es de it pt".split(), "source": HF + "HuggingFaceTB/SmolLM3-3B"},
}

# source model | GGUF repo | base or chat
TEXT = """
Qwen/Qwen3-0.6B-Base | mradermacher/Qwen3-0.6B-Base-GGUF | base
Qwen/Qwen3-0.6B | unsloth/Qwen3-0.6B-GGUF | chat
Qwen/Qwen3-1.7B-Base | mradermacher/Qwen3-1.7B-Base-GGUF | base
Qwen/Qwen3-1.7B | unsloth/Qwen3-1.7B-GGUF | chat
Qwen/Qwen3-4B-Base | mradermacher/Qwen3-4B-Base-GGUF | base
Qwen/Qwen3-4B | Qwen/Qwen3-4B-GGUF | chat
Qwen/Qwen3-4B-Instruct-2507 | unsloth/Qwen3-4B-Instruct-2507-GGUF | chat
Qwen/Qwen3-8B-Base | mradermacher/Qwen3-8B-Base-GGUF | base
Qwen/Qwen3-8B | Qwen/Qwen3-8B-GGUF | chat
Qwen/Qwen3-14B-Base | mradermacher/Qwen3-14B-Base-GGUF | base
Qwen/Qwen3-14B | Qwen/Qwen3-14B-GGUF | chat
Qwen/Qwen3-30B-A3B-Base | mradermacher/Qwen3-30B-A3B-Base-GGUF | base
Qwen/Qwen3-30B-A3B-Instruct-2507 | unsloth/Qwen3-30B-A3B-Instruct-2507-GGUF | chat
Qwen/Qwen3.5-0.8B-Base | mradermacher/Qwen3.5-0.8B-Base-GGUF | base
Qwen/Qwen3.5-0.8B | unsloth/Qwen3.5-0.8B-GGUF | chat
Qwen/Qwen3.5-2B-Base | mradermacher/Qwen3.5-2B-Base-GGUF | base
Qwen/Qwen3.5-2B | unsloth/Qwen3.5-2B-GGUF | chat
Qwen/Qwen3.5-4B-Base | mradermacher/Qwen3.5-4B-Base-GGUF | base
Qwen/Qwen3.5-4B | unsloth/Qwen3.5-4B-GGUF | chat
Qwen/Qwen3.5-9B-Base | mradermacher/Qwen3.5-9B-Base-GGUF | base
Qwen/Qwen3.5-9B | unsloth/Qwen3.5-9B-GGUF | chat
Qwen/Qwen3.5-27B | unsloth/Qwen3.5-27B-GGUF | chat
Qwen/Qwen3.5-35B-A3B-Base | mradermacher/Qwen3.5-35B-A3B-Base-GGUF | base
Qwen/Qwen3.5-35B-A3B | unsloth/Qwen3.5-35B-A3B-GGUF | chat
Qwen/Qwen3.6-27B | ggml-org/Qwen3.6-27B-GGUF | chat
Qwen/Qwen3.6-35B-A3B | ggml-org/Qwen3.6-35B-A3B-GGUF | chat
Qwen/Qwen3.8-27B | ggml-org/Qwen3.8-27B-GGUF | chat
Qwen/Qwen4-35B-A3B | ggml-org/Qwen4-35B-A3B-GGUF | chat
google/gemma-3-270m | gguf-org/gemma-3-270m-gguf | base
google/gemma-3-270m-it | unsloth/gemma-3-270m-it-GGUF | chat
google/gemma-3-1b-pt | mradermacher/gemma-3-1b-pt-GGUF | base
google/gemma-3-1b-it | ggml-org/gemma-3-1b-it-GGUF | chat
google/gemma-3-4b-pt | mradermacher/gemma-3-4b-pt-GGUF | base
google/gemma-3-4b-it | ggml-org/gemma-3-4b-it-GGUF | chat
google/gemma-3-12b-pt | mradermacher/gemma-3-12b-pt-GGUF | base
google/gemma-3-12b-it | ggml-org/gemma-3-12b-it-GGUF | chat
google/gemma-3-27b-pt | mradermacher/gemma-3-27b-pt-GGUF | base
google/gemma-3-27b-it | ggml-org/gemma-3-27b-it-GGUF | chat
google/gemma-4-E2B | mradermacher/gemma-4-E2B-GGUF | base
google/gemma-4-E2B-it | ggml-org/gemma-4-E2B-it-GGUF | chat
google/gemma-4-E4B | mradermacher/gemma-4-E4B-GGUF | base
google/gemma-4-E4B-it | ggml-org/gemma-4-E4B-it-GGUF | chat
google/gemma-4-12B | Xylolabs/gemma-4-12B-GGUF | base
google/gemma-4-12B-it | ggml-org/gemma-4-12B-it-GGUF | chat
google/gemma-4-26B-A4B | mradermacher/gemma-4-26B-A4B-GGUF | base
google/gemma-4-26B-A4B-it | ggml-org/gemma-4-26B-A4B-it-GGUF | chat
google/gemma-4-31B | Xylolabs/gemma-4-31B-GGUF | base
google/gemma-4-31B-it | ggml-org/gemma-4-31B-it-GGUF | chat
meta-llama/Llama-3.2-1B | mradermacher/Llama-3.2-1B-GGUF | base
meta-llama/Llama-3.2-1B-Instruct | unsloth/Llama-3.2-1B-Instruct-GGUF | chat
meta-llama/Llama-3.2-3B | Xylolabs/Llama-3.2-3B-GGUF | base
meta-llama/Llama-3.2-3B-Instruct | unsloth/Llama-3.2-3B-Instruct-GGUF | chat
meta-llama/Llama-3.1-8B | mradermacher/Meta-Llama-3.1-8B-GGUF | base
meta-llama/Llama-3.1-8B-Instruct | bartowski/Meta-Llama-3.1-8B-Instruct-GGUF | chat
mistralai/Ministral-3-3B-Base-2512 | mradermacher/Ministral-3-3B-Base-2512-GGUF | base
mistralai/Ministral-3-3B-Instruct-2512 | mistralai/Ministral-3-3B-Instruct-2512-GGUF | chat
mistralai/Ministral-3-8B-Base-2512 | mradermacher/Ministral-3-8B-Base-2512-GGUF | base
mistralai/Ministral-3-8B-Instruct-2512 | mistralai/Ministral-3-8B-Instruct-2512-GGUF | chat
mistralai/Ministral-3-14B-Base-2512 | mradermacher/Ministral-3-14B-Base-2512-GGUF | base
mistralai/Ministral-3-14B-Instruct-2512 | mistralai/Ministral-3-14B-Instruct-2512-GGUF | chat
mistralai/Mistral-Nemo-Base-2407 | mradermacher/Mistral-Nemo-Base-2407-GGUF | base
mistralai/Mistral-Small-3.1-24B-Base-2503 | mradermacher/Mistral-Small-3.1-24B-Base-2503-GGUF | base
mistralai/Mistral-Small-3.2-24B-Instruct-2506 | unsloth/Mistral-Small-3.2-24B-Instruct-2506-GGUF | chat
ibm-granite/granite-4.0-350m-base | ibm-granite/granite-4.0-350m-base-GGUF | base
ibm-granite/granite-4.0-350m | ibm-granite/granite-4.0-350m-GGUF | chat
ibm-granite/granite-4.0-1b-base | ibm-granite/granite-4.0-1b-base-GGUF | base
ibm-granite/granite-4.0-1b | ibm-granite/granite-4.0-1b-GGUF | chat
ibm-granite/granite-4.0-h-1b-base | ibm-granite/granite-4.0-h-1b-base-GGUF | base
ibm-granite/granite-4.0-h-1b | ibm-granite/granite-4.0-h-1b-GGUF | chat
ibm-granite/granite-4.0-h-tiny | ibm-granite/granite-4.0-h-tiny-GGUF | chat
ibm-granite/granite-4.1-3b | ibm-granite/granite-4.1-3b-GGUF | chat
ibm-granite/granite-4.2-3b | ibm-granite/granite-4.2-3b-GGUF | chat
ibm-granite/granite-4.1-8b | ibm-granite/granite-4.1-8b-GGUF | chat
ibm-granite/granite-4.1-30b | ibm-granite/granite-4.1-30b-GGUF | chat
HuggingFaceTB/SmolLM3-3B-Base | mradermacher/SmolLM3-3B-Base-GGUF | base
HuggingFaceTB/SmolLM3-3B | ggml-org/SmolLM3-3B-GGUF | chat
LiquidAI/LFM2.5-350M-Base | chartreuse-verte/LFM2.5-350M-Base-GGUF | base
LiquidAI/LFM2.5-350M | LiquidAI/LFM2.5-350M-GGUF | chat
LiquidAI/LFM2.5-1.2B-Base | LiquidAI/LFM2.5-1.2B-Base-GGUF | base
LiquidAI/LFM2.5-1.2B-Instruct | LiquidAI/LFM2.5-1.2B-Instruct-GGUF | chat
LiquidAI/LFM2.5-2.6B-Base | mradermacher/LFM2.5-2.6B-Base-GGUF | base
LiquidAI/LFM2.5-2.6B | LiquidAI/LFM2.5-2.6B-GGUF | chat
LiquidAI/LFM2.5-8B-A1B | LiquidAI/LFM2.5-8B-A1B-GGUF | chat
LiquidAI/LFM3-1.7B-Base | mradermacher/LFM3-1.7B-Base-GGUF | base
LiquidAI/LFM3-1.7B | LiquidAI/LFM3-1.7B-GGUF | chat
swiss-ai/Apertus-v1.1-1.5B | mradermacher/Apertus-v1.1-1.5B-GGUF | base
swiss-ai/Apertus-v1.1-1.5B-Instruct | mradermacher/Apertus-v1.1-1.5B-Instruct-GGUF | chat
swiss-ai/Apertus-v1.1-4B | mradermacher/Apertus-v1.1-4B-GGUF | base
swiss-ai/Apertus-v1.1-4B-Instruct | jondale/Apertus-v1.1-4B-Instruct-GGUF | chat
swiss-ai/Apertus-8B-2509 | mradermacher/Apertus-8B-2509-GGUF | base
swiss-ai/Apertus-8B-Instruct-2509 | unsloth/Apertus-8B-Instruct-2509-GGUF | chat
utter-project/EuroLLM-1.7B-2512 | mradermacher/EuroLLM-1.7B-2512-GGUF | base
utter-project/EuroLLM-9B-2512 | mradermacher/EuroLLM-9B-2512-GGUF | base
utter-project/EuroLLM-9B-Instruct-2512 | mradermacher/EuroLLM-9B-Instruct-2512-GGUF | chat
utter-project/EuroLLM-22B-2512 | mradermacher/EuroLLM-22B-2512-GGUF | base
utter-project/EuroLLM-22B-Instruct-2512 | mradermacher/EuroLLM-22B-Instruct-2512-GGUF | chat
microsoft/Phi-4-mini-instruct | unsloth/Phi-4-mini-instruct-GGUF | chat
microsoft/phi-4 | microsoft/phi-4-gguf | chat
openai/gpt-oss-20b | unsloth/gpt-oss-20b-GGUF | chat
CohereLabs/tiny-aya-global | CohereLabs/tiny-aya-global-GGUF | chat
danish-foundation-models/DFM-Mimir-v1.8 | danish-foundation-models/DFM-Mimir-v1.8-GGUF | chat
openbmb/MiniCPM5-1B-Base | mradermacher/MiniCPM5-1B-Base-GGUF | base
openbmb/MiniCPM5-2B | openbmb/MiniCPM5-2B-GGUF | chat
OpenLLM-France/Luciole-8B-Instruct-1.1 | OpenLLM-France/Luciole-8B-Instruct-1.1-GGUF | chat
speakleash/Bielik-11B-v3.2-Instruct | speakleash/Bielik-11B-v3.2-Instruct-GGUF | chat
"""

DEV_TO = "https://dev.to/vladimir_beskorovainyi/fine-tune-an-llm-on-a-mac-4-minutes-of-lora-against-a-good-prompt-49-to-47-375d"
SCI = "https://github.com/sciences44/mlx-lora-finetune"
SWIFT = "https://github.com/VincentGourbin/gemma-4-swift-mlx#training-profiles"
GDN = "https://github.com/ml-explore/mlx-lm/issues/1956"
MEASURED_TRAINING = {  # model: GB, source, what was run
    "Qwen/Qwen3-1.7B": (3.06, DEV_TO, "Batch 4, short examples"),
    "Qwen/Qwen3-1.7B-Base": (3.06, DEV_TO, "Chat version, batch 4, short examples"),
    "Qwen/Qwen3.5-0.8B": (3.9, SCI, "Batch 2, 512 tokens"),
    "Qwen/Qwen3.5-0.8B-Base": (3.9, SCI, "Chat version, batch 2, 512 tokens"),
    "Qwen/Qwen3.5-2B": (5.9, SCI, "Batch 2, 512 tokens"),
    "Qwen/Qwen3.5-2B-Base": (5.9, SCI, "Chat version, batch 2, 512 tokens"),
    "Qwen/Qwen3.5-4B": (11.1, SCI, "Batch 2, 512 tokens"),
    "Qwen/Qwen3.5-4B-Base": (14.8, GDN, "Batch 1, about 600 tokens"),
    "google/gemma-4-E2B-it": (6.7, SWIFT, "Batch 1, up to 3,320 tokens"),
    "google/gemma-4-E2B": (6.7, SWIFT, "Chat version, batch 1, up to 3,320 tokens"),
}

MEASURED_MEMORY = {  # speech model: GB, page in transcribe.cpp, what was run
    "Nemotron-3-Diarization": (0.26, "docs/models/Nemotron-3-Diarization.md", "Peak on an M4 Max, 92 s clip"),
}

LARA = "https://arxiv.org/html/2611.16956v1"
LARA_NAMES = {  # name in the paper: base model
    "Qwen3-0.6B": "Qwen/Qwen3-0.6B-Base", "Qwen3-1.7B": "Qwen/Qwen3-1.7B-Base", "Qwen3-4B": "Qwen/Qwen3-4B-Base",
    "Qwen3-8B": "Qwen/Qwen3-8B-Base", "Qwen3.5-0.8B": "Qwen/Qwen3.5-0.8B-Base", "Qwen3.5-2B": "Qwen/Qwen3.5-2B-Base",
    "Qwen3.5-4B": "Qwen/Qwen3.5-4B-Base", "Gemma-3-1B": "google/gemma-3-1b-pt", "Gemma-4-E2B": "google/gemma-4-E2B",
    "Gemma-4-E4B": "google/gemma-4-E4B", "Llama-3.2-1B": "meta-llama/Llama-3.2-1B", "Llama-3.1-8B": "meta-llama/Llama-3.1-8B",
    "Ministral-3-3B": "mistralai/Ministral-3-3B-Base-2512", "granite-4.0-1b": "ibm-granite/granite-4.0-1b-base",
    "granite-4.0-h-1b": "ibm-granite/granite-4.0-h-1b-base", "SmolLM3-3B": "HuggingFaceTB/SmolLM3-3B-Base",
    "LFM2.5-1.2B": "LiquidAI/LFM2.5-1.2B-Base", "LFM3-1.7B": "LiquidAI/LFM3-1.7B-Base",
    "Apertus-v1.1-1.5B": "swiss-ai/Apertus-v1.1-1.5B", "EuroLLM-1.7B": "utter-project/EuroLLM-1.7B-2512",
}

TC = "handy-computer/transcribe.cpp"
UNIFIED, NEM35 = HF + "nvidia/nemotron-labs-unified-asr-0.6b", HF + "nvidia/nemotron-3.5-asr-streaming-0.6b"
VOX = HF + "mistralai/Voxtral-Mini-4B-Realtime-2602"
PUE = HF + "nvidia/parakeet-unified-en-0.6b"
SETS = "FLEURS, Common Voice and MLS average"
# variant: {language: (error, delay, test set, source, note)}. The build checks each number against its source.
LIVE_ERRORS = {
    "nemotron-labs-unified-asr-0.6b": {
        "nl": (9.07, "1.12 s", SETS, UNIFIED, "10.09 at 0.56 s. 7.79 on finished recordings of the same sets"),
        "en": (7.12, "1.12 s", SETS, UNIFIED, "8.11 at 0.56 s. 5.89 on finished recordings of the same sets")},
    "nemotron-3.5-asr-streaming-0.6b": {
        "nl": (11.46, "1.12 s", "FLEURS", NEM35, "11.97 at 0.56 s"), "en": (7.91, "1.12 s", "FLEURS", NEM35, "7.99 at 0.56 s")},
    "voxtral-mini-4b-realtime-2602": {
        "nl": (7.07, "0.48 s", "FLEURS", VOX, "6.76 at 0.96 s"), "en": (4.90, "0.48 s", "FLEURS", VOX, "4.34 at 0.96 s")},
    "parakeet-unified-en-0.6b": {"en": (6.29, "1.12 s", "NVIDIA's English sets", PUE, "6.52 at 0.56 s. 5.91 on finished recordings")},
    "nemotron-speech-streaming-en-0.6b": {"en": (6.92, "1.12 s", "NVIDIA's English sets", PUE, "7.09 at 0.56 s")},
}
SWITCH = "SwitchLingua, 8 languages mixed with English"
MIXED = {  # belongs to the model that was tested, never to its descendants
    "cohere-transcribe-2.0": (7.05, HF + "CohereLabs/cohere-transcribe-2.0", SWITCH, "claimed"),
    "cohere-transcribe-2.0-nano": (14.91, HF + "CohereLabs/cohere-transcribe-2.0", SWITCH, "claimed"),
    "parakeet-tdt-0.6b-v3": (5.4, "https://arxiv.org/html/2609.35645", "German with English, computer-made speech", "measured"),
}
SKIP_ROLES = {"vad", "turn", "langid"}
MOSS_GB_PER_MINUTE = 0.085

R2T2 = "Confucius4-R2T2"
NOT_YET = [  # speech models that transcribe.cpp can't run yet
    dict(id="confucius4-r2t2", name="Confucius4 R2T2 1.7B", url=HF + "netease-youdao/Confucius4-R2T2", licence="NetEase licence",
         languages="zh en fr de it ja ko pt ru es ar".split(), live=True, words=True, params=2.038052480,
         q4=("Nairod785/Confucius4-R2T2-1.7B-GGUF", r"^r2t2-1\.7b-q4_k_m"), q8=("netease-youdao/Confucius4-R2T2-GGUF", r"Q8_0"),
         reason="Waits for transcribe.cpp pull request 291", why=f"https://github.com/{TC}/pull/291"),
    dict(id="rumble-2-flash", name="Rumble 2 Flash", url=HF + "Reson8/Rumble-2-Flash", licence="apache-2.0", live=False, words=False,
         q8=("nicolamanzini/Rumble-2-Flash-transcribe-cpp-GGUF", r"Q8_0"), nl=(6.05, "FLEURS"), params=0.508631552,
         reason="Not in transcribe.cpp", why=f"https://github.com/{TC}/tree/main/catalog"),
    dict(id="vibevoice-asr-streaming-7b", name="VibeVoice ASR Streaming 7B", url=HF + "microsoft/VibeVoice-ASR-Streaming-7B", licence="mit",
         live=True, words=True, voices=True, params=8.674021857,
         q4=("audio-cpp/VibeVoice-ASR-Streaming-7B-GGUF", r"q4_k"), q8=("audio-cpp/VibeVoice-ASR-Streaming-7B-GGUF", r"q8_0"),
         reason="Not in transcribe.cpp", why=f"https://github.com/{TC}/issues/52"),
    dict(id="tinyasr", name="TinyASR", url=HF + "TelegramMessenger/TinyASR", licence="gpl-3.0", live=True, words=False, nl=(11.3, "FLEURS"),
         q4_bytes=36.5 * 2**20, reason="Not in transcribe.cpp", why=f"https://github.com/{TC}/issues/345",
         note="One small file per language group"),
    dict(id="whistle", name="Whistle", url=HF + "Cactus-Compute/whistle", licence="apache-2.0", live=True, words=True, params=0.055151433,
         q4_bytes=16919407, note="Ships at 2 bits", nl=(29.92, "FLEURS, 364 clips, our own run"), en=(13.61, "FLEURS, 647 clips, our own run"),
         nl_live=(32.61, "FLEURS, 364 clips, 1 s chunks, our own run"),
         own_run="https://github.com/mia-cx/steno/blob/research/small-models/docs/research/small-models/whistle/README.md",
         reason="Not in transcribe.cpp, has its own engine", why="https://github.com/cactus-compute/cactus"),
]

# ---------------------------------------------------------------- fetching

def fetch(url, head=None):
    """Returns the body as bytes, from the cache when it is fresh enough. `head` reads only the first bytes."""
    path = CACHE / hashlib.sha256(f"{url}|{head}".encode()).hexdigest()
    if path.exists() and time.time() - path.stat().st_mtime < MAX_AGE:
        return path.read_bytes()
    headers = {"User-Agent": "Mozilla/5.0"} | ({"Range": f"bytes=0-{head - 1}"} if head else {})
    for attempt in range(3):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=20) as response:
                body = response.read(head) if head else response.read()
            break
        except urllib.error.HTTPError as error:
            if error.code in (401, 403, 404) or attempt == 2:
                raise
        except (urllib.error.URLError, TimeoutError):
            if attempt == 2:
                raise
        time.sleep(1 + attempt)
    CACHE.mkdir(exist_ok=True)
    path.write_bytes(body)
    return body

get_json = lambda url: json.loads(fetch(url))
get_text = lambda url: fetch(url).decode("utf8", "ignore")
strip_tags = lambda markup: re.sub(r"\s+", " ", html.unescape(re.sub(r"<[^>]+>", " ", markup)))
hf_repo = lambda repo: get_json(f"{HF}api/models/{repo}?blobs=true")

def gguf_size(repo_info, pattern):
    """Bytes of the text model file that matches, with split files added up."""
    skip = r"mmproj|mtp|assistant|draft|dflash|dspark|imatrix|eagle"
    files = [(f["rfilename"], f["size"]) for f in repo_info["siblings"]
             if f["rfilename"].endswith(".gguf") and re.search(pattern, f["rfilename"], re.I) and not re.search(skip, f["rfilename"], re.I)]
    parts = [size for name, size in files if re.search(r"-of-\d+", name)]
    whole = sorted((len(name), size) for name, size in files if not re.search(r"-of-\d+", name))
    return whole[0][1] if whole else sum(parts) or None

def gguf_dimensions(repo, repo_info):
    """The dimensions from the start of a GGUF, for models whose config is gated."""
    name = next(f["rfilename"] for f in repo_info["siblings"] if re.search(r"q4_k_m\.gguf$", f["rfilename"], re.I))
    data, at = fetch(f"{HF}{repo}/resolve/main/{name}", head=65536), 24
    sizes, codes, found = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4, 6: 4, 7: 1, 10: 8, 11: 8, 12: 8}, dict(zip((0, 1, 2, 3, 4, 5, 6, 7, 10, 11, 12), "BbHhIif?Qqd")), {}
    def string():
        nonlocal at
        length, = struct.unpack_from("<Q", data, at)
        at += 8 + length
        return data[at - length:at].decode("utf8", "ignore")
    try:
        while True:
            key, (kind,) = string(), struct.unpack_from("<I", data, at)
            at += 4
            if kind == 9:
                inner, count = struct.unpack_from("<IQ", data, at)
                at += 12
                found[key] = f"{count} items"
                if inner == 8:  # the word list runs past what was read, which ends the loop below
                    for _ in range(count):
                        string()
                else:
                    at += sizes[inner] * count
            elif kind == 8:
                found[key] = string()
            else:
                found[key], = struct.unpack_from("<" + codes[kind], data, at)
                at += sizes[kind]
    except struct.error:
        pass
    arch = found["general.architecture"]
    heads = found[f"{arch}.attention.head_count"]
    hidden = found[f"{arch}.embedding_length"]
    return {"model_type": arch, "hidden_size": hidden, "num_hidden_layers": found[f"{arch}.block_count"], "num_attention_heads": heads,
            "num_key_value_heads": found.get(f"{arch}.attention.head_count_kv", heads), "head_dim": found.get(f"{arch}.attention.key_length", hidden // heads),
            "vocab_size": found.get(f"{arch}.vocab_size", 128000), "max_position_embeddings": found[f"{arch}.context_length"],
            "sliding_window": found.get(f"{arch}.attention.sliding_window")}

GEMMA3_SIZES = {2560: (34, 8, 4, 256), 3840: (48, 16, 8, 256), 5376: (62, 32, 16, 128)}

def dimensions(model, gguf, gguf_info):
    for repo in (model, "unsloth/" + model.split("/")[1]):
        try:
            config = get_json(f"{HF}{repo}/raw/main/config.json")
            break
        except urllib.error.HTTPError:
            config = None
    if config is None:
        return gguf_dimensions(gguf, gguf_info), None
    text = config.get("text_config", config)
    if text.get("model_type", "").startswith("gemma3") and text["hidden_size"] in GEMMA3_SIZES:  # the config leaves out the library defaults
        layers, heads, kv, head = GEMMA3_SIZES[text["hidden_size"]]
        text = {"num_hidden_layers": layers, "num_attention_heads": heads, "num_key_value_heads": kv, "head_dim": head,
                "vocab_size": 262208, "max_position_embeddings": 131072, "sliding_window": 1024} | text
    return text, config

def cache_gb(c, tokens):
    """The 16-bit key-value cache plus the fixed state of layers that have no cache."""
    layers, heads = c["num_hidden_layers"], c["num_attention_heads"]
    kv, head = c.get("num_key_value_heads") or heads, c.get("head_dim") or c["hidden_size"] // heads
    if c["model_type"] == "hrm_text":  # loops two stacks, each pass keeps its own cache
        return layers * c["H_cycles"] * (c["L_cycles"] + 1) * kv * head * 4 * tokens / GB
    kinds = c.get("layer_types") or ["full_attention"] * layers
    if c["model_type"] == "gemma3" or (c["model_type"].startswith("gemma3") and not c.get("layer_types")):
        kinds = ["full_attention" if (i + 1) % 6 == 0 else "sliding_attention" for i in range(layers)]
    if c["model_type"] == "nemotron_h":
        kinds = [{"*": "full_attention", "M": "mamba"}.get(x, "none") for x in c["hybrid_override_pattern"]]
    if shared := c.get("num_kv_shared_layers"):
        kinds = kinds[:-shared]
    global_kv, global_head = c.get("num_global_key_value_heads") or kv, c.get("global_head_dim") or head
    window = (c.get("sliding_window") or tokens) + 512  # llama.cpp adds one batch to the window
    total = 0
    for kind in kinds:
        if kind in ("full_attention", "attention"):
            total += global_kv * global_head * 4 * tokens
        elif kind == "sliding_attention":
            total += kv * head * 4 * min(tokens, window)
        elif kind == "linear_attention":
            total += c["linear_num_value_heads"] * c["linear_value_head_dim"] * c["linear_key_head_dim"] * 4
        elif kind == "mamba":
            total += c.get("mamba_d_state", c.get("ssm_state_size", 0)) * c.get("mamba_expand", c.get("expand", 2)) * c["hidden_size"] * 4
    return total / GB

# ---------------------------------------------------------------- values

def value(number, label, source, note=None, unit="GB"):
    digits = {"GB": 2, "%": 2, "": 2, "B": 2}[unit]
    return {"value": round(number, digits), "unit": unit, "label": label, "source": source} | ({"note": note} if note else {})

def commit(repo, branch):
    return get_json(f"https://api.github.com/repos/{repo}/commits/{branch}")["sha"]

def languages_of(model, card):
    listed = card.get("language")
    if listed:
        listed = [listed] if isinstance(listed, str) else listed
        return {"list": sorted({normal(code) for code in listed} - {"multilingual"}), "source": HF + model}
    return next((v for prefix, v in FAMILY_LANGS.items() if model.startswith(prefix)), {"list": ["en"], "source": HF + model})

def normal(code):
    code = str(code).lower().split("-")[0]
    return {"nb": "no", "nn": "no", "fil": "tl", "iw": "he", "jw": "jv"}.get(code, code)

def learning(model, c, q8_bytes, params, trainer, converter):
    if not trainer:
        return {"possible": False, "reason": "mlx-lm can't train it"}
    if not converter:
        return {"possible": False, "reason": "llama.cpp can't convert it"}
    rule, gated = RULES["learning"], c.get("linear_num_value_heads")
    note = "Train the attention layers only" if any("expert" in k and v for k, v in c.items()) else None
    if model in MEASURED_TRAINING:
        number, source, run = MEASURED_TRAINING[model]
        return {"possible": True, "peak": value(number, "measured", source, run)}
    weights = q8_bytes * 4.5 / 8.5 if q8_bytes * 8 / params > 6 else params * 4.5 / 8  # gpt-oss ships as 4-bit in every file
    layers = min(rule["settings"]["layers"], c["num_hidden_layers"])
    peak = weights + rule["settings"]["tokens"] * (8 * c["vocab_size"] + layers * rule["bytes_per_unit"] * c["hidden_size"])
    if gated:
        peak += gated * rule["gated_gb_per_value_head"] * GB
    return {"possible": True, "peak": value(peak / GB, "estimated", trainer, note)}

def licence_name(name):
    known = {"mit": "MIT", "gemma": "Gemma terms", "lfm1.0": "LFM 1.0", "other": "Own licence", "FunASR Model Open Source License Agreement v1.1": "FunASR 1.1",
             "model-license (FunASR MODEL_LICENSE)": "FunASR", "NVIDIA Open Model License": "NVIDIA Open Model", "Moonshine AI Community License": "Moonshine Community",
             "OpenMDW License 1.1": "OpenMDW 1.1", "OpenMDW-1.1": "OpenMDW 1.1", "Health AI Developer Foundations": "Health AI Developer"}
    if name in known:
        return known[name]
    name = re.sub(r"(?i)^(apache|gpl|llama)-?(?=\d)", lambda m: {"apache": "Apache ", "gpl": "GPL ", "llama": "Llama "}[m[1].lower()], name)
    return re.sub(r"(?i)^cc-(by(?:-\w\w)*)-(\d)", lambda m: f"CC {m[1].upper()} {m[2]}", name)

def tidy(name):
    """Readable names from repo names: spaces for dashes and capitals where people write them."""
    fixed = {"asr": "ASR", "tdt": "TDT", "tdt_ctc": "TDT-CTC", "rnnt": "RNN-T", "ctc": "CTC", "e2e": "E2E", "en": "English", "gpt": "GPT", "oss": "OSS",
             "nar": "NAR", "nc": "NC", "mlt": "MLT", "h": "H", "ar": "Arabic", "ja": "Japanese", "ko": "Korean", "uk": "Ukrainian", "vi": "Vietnamese",
             "zh": "Chinese", "medasr": "MedASR", "gigaam": "GigaAM", "tiny.en": "tiny English", "base.en": "base English", "small.en": "small English",
             "medium.en": "medium English", "sensevoice": "SenseVoice", "moss": "MOSS", "turboctc": "TurboCTC"}
    words = [fixed.get(word.lower(), re.sub(r"^(\d[\d.]*)([bm])$", lambda m: m[1] + m[2].upper(), word)) for word in name.replace("-", " ").split()]
    plain = {"tiny", "base", "small", "medium", "large", "turbo"} if words[0].lower() in ("whisper", "moonshine", "sensevoice") else set()
    return " ".join(w if w in plain or re.match(r"v\d", w) else w[0].upper() + w[1:] for w in words)

def text_name(model):
    return tidy(re.sub(r"-(it|instruct|pt|base)(?=-|$)", "", model.split("/")[1], flags=re.I))

def text_model(line, shared):
    model, gguf, variant = (part.strip() for part in line.split("|"))
    info, files = hf_repo(model), hf_repo(gguf)
    card, params = info.get("cardData") or {}, info["safetensors"]["total"]
    c, config = dimensions(model, gguf, files)
    q4 = gguf_size(files, r"(?<!ud-)q4_k_m(?!_)") or gguf_size(files, r"q4_0\.|q4_0-0|q4_0$")
    q8 = gguf_size(files, r"q8_0")
    if not (q4 and q8):
        raise ValueError(f"{gguf} lacks a Q4 or Q8 file")
    architecture = (info.get("config") or {}).get("architectures", [""])[0]
    kind = info["config"]["model_type"]
    package = shared["remap"].get(kind, kind)
    trainer = f"https://github.com/ml-explore/mlx-lm/tree/{shared['mlx']}/mlx_lm/models/{package}" if package in shared["packages"] else None
    converter = architecture in shared["converts"]
    file_source = f"{HF}{gguf}/tree/{files['sha']}"
    rank = shared["dutch"].get(model)
    learn = learning(model, c, q8, params, trainer, converter)
    licence = card.get("license_name") or card.get("license") or "Not stated"
    if licence == "other" and model.startswith("LiquidAI/"):
        licence = "lfm1.0"
    return {
        "id": model, "name": f"{text_name(model)}{' Base' if variant == 'base' else ''}", "kind": "text", "variant": variant,
        "url": f"{HF}{model}/tree/{info['sha']}", "revision": info["sha"], "added": info["createdAt"][:10],
        "parameters": value(params / 1e9, "measured", f"{HF}{model}/tree/{info['sha']}", unit="B"),
        "licence": licence_name(licence), "languages": languages_of(model, card) | {"tested": ["nl"] if rank else []}, "architecture": architecture,
        "q4": value(q4 / GB, "measured", file_source), "q8": value(q8 / GB, "measured", file_source),
        "bytes": {"q4": q4, "q8": q8}, "max_context": c.get("max_position_embeddings", 0),
        "cache_gb": {str(t): round(cache_gb(c, t), 4) for t in (2048, 16384)},
        "dutch_rank": value(rank, "measured", "https://euroeval.com/leaderboards/dutch", unit="") if rank else None,
        "multilingual": value(shared["lara"][model], "measured", LARA + "#A4.T18", unit="") if model in shared["lara"] else None,
        "works_today": {"ok": converter} | ({} if converter else {"reason": "Not in llama.cpp"}),
        "learning": learn, "word_list": {"finished": False, "live": False}, "live": False, "transcribes": False, "separates_voices": False,
        "memory_note": "Part of the file can stay on disk, so it may need less" if c.get("hidden_size_per_layer_input") else None,
        "cache_source": f"{HF}{model}/blob/{info['sha']}/config.json" if config else file_source,
    }

def word_list(entry):
    family, variant = entry["family"], entry["variant"]
    if family == "parakeet":
        return {"finished": not variant.startswith("parakeet-ctc"), "live": False}
    takes = family in RULES["word_list"]["families"]
    return {"finished": takes, "live": False}

SPECIAL_NAMES = {"Nemotron-3-Diarization": "Nemotron 3 Diarization", "diar_streaming_sortformer_4spk-v2.1": "Sortformer v2.1",
                 "nemotron-labs-unified-asr-0.6b": "Nemotron Labs Unified 0.6B"}

def speech_model(entry, sha):
    variant, page = entry["variant"], f"https://github.com/{TC}/blob/{sha}/catalog/{entry['variant']}.json"
    sizes = {d["quant"]: d["size_bytes"] for d in entry["downloads"]}
    ability = {name: spec.get("supported", False) for name, spec in entry["capabilities"].items()}
    errors = {normal(b["language"]): b["err_pct"] for b in entry["accuracy_benchmarks"]
              if b["dataset"] == "fleurs" and b["quant"] == "Q8_0" and b["metric"] == "wer"}
    speakers = next((b for b in entry["accuracy_benchmarks"] if b["dataset"] == "ami" and b["metric"] == "der" and b["quant"] == "Q8_0"), None)
    finished = lambda lang: value(errors[lang], "claimed", page, "FLEURS", "%") if lang in errors else None
    def live(lang):
        if lang not in LIVE_ERRORS.get(variant, {}):
            return None
        number, delay, tests, source, note = LIVE_ERRORS[variant][lang]
        return value(number, "claimed", source, f"{tests}, {delay} delay. {note}", "%")
    mixed = MIXED.get(variant)
    licence = entry["license"]
    return {
        "id": variant, "name": SPECIAL_NAMES.get(variant) or tidy(variant), "kind": "speech", "url": f"{HF}{entry['published_repo']}", "revision": entry["upstream_commit"],
        "parameters": value(entry["params"] / 1e9, "measured", page, unit="B"),
        "licence": licence_name(licence["display"]), "languages": {"source": page, "tested": []} | ({"list": sorted({normal(x) for x in entry["languages"]})} if ability.get("transcribe") else {"claim": "Hears voices, not words. Tested on English meetings"}),
        "q4": value(sizes["Q4_K_M"] / GB, "measured", page) if "Q4_K_M" in sizes else None,
        "q8": value(sizes["Q8_0"] / GB, "measured", page), "bytes": {"q4": sizes.get("Q4_K_M"), "q8": sizes["Q8_0"]},
        "transcribes": ability.get("transcribe", False), "live": ability.get("streaming", False), "separates_voices": ability.get("diarize", False),
        "word_list": word_list(entry), "extra_gb_per_minute": MOSS_GB_PER_MINUTE if entry["family"] == "moss" else 0,
        "dutch_errors": finished("nl"), "english_errors": finished("en"), "dutch_live": live("nl"), "english_live": live("en"),
        "mixed_errors": value(mixed[0], mixed[3], mixed[1], mixed[2], "%") if mixed else None,
        "speaker_errors": value(speakers["err_pct"], "claimed", page, "AMI meetings, English", "%") if speakers else None,
        "works_today": {"ok": True}, "learning": {"possible": False, "reason": "Speech model"},
    }

def unsupported_model(spec):
    info = hf_repo(spec["url"].removeprefix(HF))
    def size(quant):
        if f"{quant}_bytes" in spec:
            return spec[f"{quant}_bytes"], spec["url"]
        if quant not in spec:
            return None, None
        repo, pattern = spec[quant]
        files = hf_repo(repo)
        extra = sum(f["size"] for f in files["siblings"] if re.search(r"mmproj.*Q8_0", f["rfilename"])) if repo.startswith("netease") else 0
        return gguf_size(files, pattern) + extra, f"{HF}{repo}/tree/{files['sha']}"
    (q4, s4), (q8, s8) = size("q4"), size("q8")
    page = f"{HF}{info['id']}/tree/{info['sha']}"
    error = lambda key: value(spec[key][0], "measured" if "own_run" in spec else "claimed", spec.get("own_run", spec["url"]), spec[key][1], "%") if key in spec else None
    return {
        "id": spec["id"], "name": spec["name"], "kind": "speech", "url": page, "revision": info["sha"],
        "parameters": value(spec["params"], "measured", page, unit="B") if "params" in spec else None, "licence": licence_name(spec["licence"]),
        "languages": {"list": sorted({normal(x) for x in spec.get("languages") or info["cardData"]["language"]}), "source": page, "tested": []},
        "q4": value(q4 / GB, "measured", s4, spec.get("note")) if q4 else None, "q8": value(q8 / GB, "measured", s8) if q8 else None,
        "bytes": {"q4": q4, "q8": q8}, "transcribes": True, "live": spec["live"], "separates_voices": spec.get("voices", False),
        "word_list": {"finished": spec["words"], "live": spec["words"] and spec["live"]}, "extra_gb_per_minute": 0,
        "dutch_errors": error("nl"), "english_errors": error("en"), "dutch_live": error("nl_live"), "english_live": None, "mixed_errors": None, "speaker_errors": None,
        "works_today": {"ok": False, "reason": spec["reason"], "source": spec["why"]}, "learning": {"possible": False, "reason": "Speech model"},
    }

# ---------------------------------------------------------------- applying the rules

def memory(model, job):
    """GB per file size for one job, smallest acceptable file last."""
    rule = RULES["memory"]
    if model["kind"] == "text":
        file, cache = model["bytes"]["q4"] / GB, model["cache_gb"][str(job["context_tokens"])]
        scratch = rule["text_scratch_gb"]["file_up_to_4_gb" if file <= 4 else "larger_file"]
        return [{"file": "Q4", "gb": round(file + cache + scratch, 2), "parts": {"file": round(file, 3), "cache": round(cache, 3), "scratch": scratch}}]
    if model["id"] in MEASURED_MEMORY:
        number, page, run = MEASURED_MEMORY[model["id"]]
        return [{"file": "Q8", "gb": number, "note": run, "label": "claimed", "source": f"https://github.com/{TC}/blob/main/{page}"}]
    options = []
    for quant in ("q8", "q4"):
        if size := model["bytes"][quant]:
            grows = model["extra_gb_per_minute"] * job["minutes"]
            total = (size / GB + rule["speech_scratch_gb"]) * job["streams"] + grows
            option = {"file": quant.upper(), "gb": round(total, 2), "parts": {"file": round(size / GB, 3), "scratch": rule["speech_scratch_gb"], "copies": job["streams"], "audio": round(grows, 2)}}
            if job["streams"] == 2:
                option["note"] = "Two copies"
            elif grows > 1:
                option["note"] = "For an hour of audio"
            options.append(option)
    return options

def apply_rules(model):
    facts = model | {"chat_or_trainable": model.get("variant") == "chat" or model["learning"]["possible"]}
    result = {}
    for job_id, job in RULES["jobs"].items():
        if job["kind"] != model["kind"]:
            result[job_id] = {"ok": False, "reason": RULES["wrong_kind"][job["kind"]]}
            continue
        failed = next((n for n in job["needs"] if (facts[n["fact"]] < n["at_least"] if "at_least" in n else facts[n["fact"]] != n["is"])), None)
        if failed:
            result[job_id] = {"ok": False, "reason": failed["reason"]}
            continue
        result[job_id] = {"ok": True, "memory": memory(model, job)}
        if job_id == "talk_cleanup" and model["variant"] == "base":
            result[job_id]["note"] = "Needs its own adapter"
        if mark := DEFAULTS[job_id].get(model["id"]):
            result[job_id]["mark"] = mark
    model["jobs"] = result
    return model

def mac_sizes():
    rule, sizes = RULES["macs"], []
    for ram, apps in rule["apps_gb"].items():
        total = int(ram) * 2**30 / GB
        cap = total * rule["gpu_share"]["up_to_32" if int(ram) <= 32 else "above_32"]
        for_training = total - rule["macos_gb"] - apps
        sizes.append({"ram": int(ram), "free_gb": round(min(cap, for_training - rule["app_and_slack_gb"]), 1), "free_for_training_gb": round(min(cap, for_training), 1)})
    return sizes

# ---------------------------------------------------------------- shared tables

def dutch_ranks():
    """EuroEval's Dutch average rank. The run on the test split wins over the validation split."""
    site = "https://euroeval.com/"
    bundle = re.search(r'src="/(assets/index-[^"]+\.js)"', get_text(site)).group(1)
    names = sorted(set(re.findall(r"dutch_generative-[\w-]+\.js", get_text(site + bundle))))
    script = max((get_text(f"{site}assets/{name}") for name in names), key=len)
    rows = list(csv.reader(io.StringIO(script[script.index("`") + 1:script.rindex("`")])))
    ranks = {}
    for row in rows[2:]:
        name, score = strip_tags(row[1]).strip(), strip_tags(row[2]).strip()
        match = re.fullmatch(r"([\w./-]+?)(?:@\w+)?(#no-thinking|#low)?( \(val\))?", name)
        if match and re.match(r"\d", score):
            model, _, validation = match.groups()
            if model not in ranks or not validation:
                ranks[model] = float(score.split()[0])
    return ranks

def lara_scores():
    text = get_text(LARA)
    table = text[text.index('id="A4.T18"'):text.index('id="A4.T19"')]
    scores = {}
    for row in re.findall(r"<tr.*?</tr>", table, re.S):
        cells = [strip_tags(cell).strip() for cell in re.findall(r"<t[dh].*?</t[dh]>", row, re.S)]
        if len(cells) >= 5 and cells[0] in LARA_NAMES:
            scores[LARA_NAMES[cells[0]]] = float(cells[4])
    return scores

def tool_support():
    mlx, llama = commit("ml-explore/mlx-lm", "main"), commit("ggml-org/llama.cpp", "master")
    tree = get_json(f"https://api.github.com/repos/ml-explore/mlx-lm/git/trees/{mlx}?recursive=1")["tree"]
    packages = {m.group(1) for f in tree if (m := re.match(r"mlx_lm/models/(\w+?)(?:/|\.py$)", f["path"]))}
    init = get_text(f"https://raw.githubusercontent.com/ml-explore/mlx-lm/{mlx}/mlx_lm/models/__init__.py")
    remap = dict(re.findall(r'^\s+"(\w+)": "(\w+)"', init, re.M))
    source = get_text(f"https://raw.githubusercontent.com/ggml-org/llama.cpp/{llama}/conversion/__init__.py")
    text_map = source[source.index("TEXT_MODEL_MAP"):source.index("MMPROJ_MODEL_MAP")]
    return {"mlx": mlx, "llama": llama, "packages": packages, "remap": remap, "converts": set(re.findall(r'"(\w+)":', text_map))}

def check_typed_numbers():
    """Numbers typed in by hand must still be on the page they came from."""
    problems = []
    wanted = [(source, f"{number:.2f}") for langs in LIVE_ERRORS.values() for number, _, _, source, _ in langs.values()]
    wanted += [(m[1], f"{m[0]:.2f}" if m[0] != 5.4 else ".054") for m in MIXED.values()]
    wanted += [(source, f"{number} GB") for number, source, _ in MEASURED_TRAINING.values()]
    wanted += [(spec["url"], str(spec["nl"][0])) for spec in NOT_YET if "nl" in spec and "own_run" not in spec]
    raw = {"https://github.com/sciences44/mlx-lora-finetune": "https://raw.githubusercontent.com/sciences44/mlx-lora-finetune/main/README.md",
           SWIFT: "https://raw.githubusercontent.com/VincentGourbin/gemma-4-swift-mlx/main/README.md",
           GDN: "https://api.github.com/repos/ml-explore/mlx-lm/issues/1956"}
    for source, number in sorted(set(wanted)):
        page = raw.get(source, source + "/raw/main/README.md" if source.startswith(HF) else source)
        if number not in get_text(page):
            problems.append(f"{number} is no longer on {source}")
    return problems

# ---------------------------------------------------------------- build

def main():
    started = time.time()
    with ThreadPoolExecutor(20) as pool:
        support, ranks, lara, typed = pool.submit(tool_support), pool.submit(dutch_ranks), pool.submit(lara_scores), pool.submit(check_typed_numbers)
        sha = commit(TC, "main")
        tree = get_json(f"https://api.github.com/repos/{TC}/git/trees/{sha}?recursive=1")["tree"]
        names = [f["path"] for f in tree if re.fullmatch(r"catalog/[^_][^/]*\.json", f["path"])]
        entries = list(pool.map(lambda path: get_json(f"https://raw.githubusercontent.com/{TC}/{sha}/{path}"), names))
        shared = support.result() | {"dutch": ranks.result(), "lara": lara.result()}
        jobs = {line: pool.submit(text_model, line, shared) for line in TEXT.strip().splitlines()}
        jobs |= {spec["name"]: pool.submit(unsupported_model, spec) for spec in NOT_YET}
        models, problems = [], typed.result()
        for name, job in jobs.items():
            try:
                models.append(job.result())
            except Exception as error:
                problems.append(f"{name}: {type(error).__name__} {error}")
    models += [speech_model(entry, sha) for entry in entries if entry.get("role") not in SKIP_ROLES]
    missing = {m for marks in DEFAULTS.values() for m in marks} - {m["id"] for m in models}
    if missing:
        problems.append(f"Recommended but not collected: {missing}")
    if problems:
        sys.exit("Nothing written.\n" + "\n".join(problems))

    models = [apply_rules(model) for model in models]
    data = {"checked": date.today().isoformat(),
            "tools": {"transcribe.cpp": sha, "mlx-lm": shared["mlx"], "llama.cpp": shared["llama"]},
            "rules": RULES, "macs": mac_sizes(), "models": sorted(models, key=lambda m: (m["kind"], m["name"].lower()))}
    (HERE / "models.json").write_text(json.dumps(data, indent=1, ensure_ascii=False))
    page = (HERE / "template.html").read_text()
    embedded = json.dumps(data, ensure_ascii=False, separators=(",", ":")).replace("</", "<\\/")
    (HERE / "index.html").write_text(page.replace("/*DATA*/null", embedded, 1))
    print(f"{len(models)} models in {time.time() - started:.0f} s")

if __name__ == "__main__":
    main()
