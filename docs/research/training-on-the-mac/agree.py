"""Do MLX and llama.cpp say the same with the same Adapter?

    python3 agree.py <gguf> <base> <texts.json> <adapter.gguf> <settings as in train.py: layers rank scale>

It takes 100 places in held-out texts, compares the odds of the likeliest next piece in both, and lets both write on for
24 pieces from 30 of them.
"""

import json
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

import gguf
import mlx.core as mx
import numpy as np
from mlx_lm.models.cache import make_prompt_cache
from mlx_lm.tuner.utils import linear_to_lora_layers

from model import NAMES, load

PORT, PLACES, WRITTEN, LENGTH = 18925, 100, 30, 24


def call(path, body=None):
    data = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(f"http://127.0.0.1:{PORT}/{path}", data, {"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=60) as answer:
        return json.load(answer)


def wear(model, path, layers, rank, scale):
    """Puts the same file into MLX that llama.cpp loads."""
    linear_to_lora_layers(model, layers, {"rank": rank, "scale": scale, "dropout": 0.0})
    weights = []
    for tensor in gguf.GGUFReader(path).tensors:
        _, layer, part, _, matrix = tensor.name.split(".")
        weights.append((f"model.layers.{layer}.{NAMES[part]}.{matrix}", mx.array(np.array(tensor.data).T)))
    model.load_weights(weights, strict=False)


def write(model, tokens, count):
    cache, odds, text = make_prompt_cache(model), None, []
    logits = model(mx.array([tokens]), cache=cache)[0, -1]
    for _ in range(count):
        if odds is None:
            odds = mx.softmax(logits.astype(mx.float32))
        text.append(mx.argmax(logits).item())
        logits = model(mx.array([[text[-1]]]), cache=cache)[0, -1]
    return odds, text


def main():
    path, base, texts, adapter, layers, rank, scale = sys.argv[1:]
    model, tokenizer = load(path, base)
    header = (Path(base) / "header.txt").read_text()
    prompts = []
    for index, text in enumerate(json.loads(Path(texts).read_text())["test"][:PLACES]):
        words = text.split(" ")
        prompts.append(header + " ".join(words[: 1 + index % max(1, len(words) - 1)]))
    # Settings of the owner's own server don't count here.
    server = subprocess.Popen(
        ["llama-server", "--model", path, "--lora", adapter, "--lora-init-without-apply", "--port", str(PORT),
         "--ctx-size", "4096", "--parallel", "1", "--offline", "--no-webui"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    try:
        while True:
            try:
                call("health")
                break
            except OSError:
                time.sleep(0.2)
        same_cut = all(call("tokenize", {"content": p})["tokens"] == tokenizer.encode(p) for p in prompts)
        print("both cut the text into the same pieces:", same_cut)
        plain = []
        for on, exact in [(0, False), (1, False), (1, True)]:
            if exact:
                # MLX counts with 16 bits here, and llama.cpp mostly with more.
                model.set_dtype(mx.float32)
            elif on:
                wear(model, adapter, int(layers), int(rank), float(scale))
            same_first, off, same_text, shared, moved = 0, [], 0, [], []
            for index, prompt in enumerate(prompts):
                tokens, count = tokenizer.encode(prompt), LENGTH if index < WRITTEN else 1
                odds, ours = write(model, tokens, count)
                body = {"prompt": tokens, "n_predict": count, "temperature": 0, "n_probs": 1, "return_tokens": True,
                        "ignore_eos": True, "lora": [{"id": 0, "scale": on}]}
                answer = call("completion", body)
                first = answer["completion_probabilities"][0]["top_logprobs"][0]
                same_first += first["id"] == ours[0]
                if not on:
                    plain.append(odds)
                moved.append(abs(odds - plain[index])[first["id"]].item())
                off.append(abs(np.exp(first["logprob"]) - odds[first["id"]].item()))
                if index < WRITTEN:
                    theirs = answer["tokens"]
                    same_text += ours == theirs
                    shared.append(next((at for at, (a, b) in enumerate(zip(ours, theirs)) if a != b), count))
            print(json.dumps({
                "adapter": bool(on), "32_bits": exact, "same_next_piece": same_first / len(prompts), "odds_differ_by": float(np.mean(off)),
                "at_most": float(np.max(off)), "the_adapter_itself_moves_them_by": float(np.mean(moved)), "same_24_pieces": f"{same_text} of {WRITTEN}",
                "same_until": float(np.mean(shared)),
            }))
    finally:
        server.kill()


if __name__ == "__main__":
    main()
