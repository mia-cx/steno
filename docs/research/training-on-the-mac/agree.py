"""Do MLX and llama.cpp say the same with the same Adapter?

    python3 agree.py <gguf> <base> <texts.json> <adapter.gguf> <settings as in train.py: layers rank scale>

It takes 100 places in held-out texts, compares the odds of the likeliest next piece in both, and lets both write on for
24 pieces from 30 of them.
"""

import json
import os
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
            # Now, because until then it holds on to the logits of the whole prompt.
            mx.eval(odds)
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
    cut = [tokenizer.encode(prompt) for prompt in prompts]
    counts = [LENGTH if index < WRITTEN else 1 for index in range(len(prompts))]

    # MLX first and then llama.cpp, so that the model is only in memory once. MLX counts with 16 bits here, and
    # llama.cpp mostly with more. Going to 32 bits and back loses nothing.
    ours = {}
    for on, exact in [(0, False), (0, True), (1, False), (1, True)]:
        model.set_dtype(mx.float32 if exact else mx.bfloat16)
        if on and not exact:
            wear(model, adapter, int(layers), int(rank), float(scale))
        ours[on, exact] = [write(model, tokens, count) for tokens, count in zip(cut, counts)]
    del model
    mx.clear_cache()

    # Settings of the owner's own server don't count here.
    clean = {name: value for name, value in os.environ.items() if not name.startswith("LLAMA_ARG")}
    server = subprocess.Popen(
        [os.environ.get("LLAMA_SERVER", "llama-server"), "--model", path, "--lora", adapter, "--lora-init-without-apply",
         "--port", str(PORT), "--ctx-size", "4096", "--parallel", "1", "--offline", "--no-webui"],
        env=clean, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    say = lambda tokens, count, on, cached: call("completion", {
        "prompt": tokens, "n_predict": count, "temperature": 0, "n_probs": 1, "return_tokens": True,
        "ignore_eos": True, "cache_prompt": cached, "lora": [{"id": 0, "scale": on}],
    })
    first = lambda answer: answer["completion_probabilities"][0]["top_logprobs"][0]
    try:
        while True:
            try:
                call("health")
                break
            except OSError:
                time.sleep(0.2)
        print("both cut the text into the same pieces:", all(call("tokenize", {"content": p})["tokens"] == c for p, c in zip(prompts, cut)))
        # The server keeps what it has read and written. Does it still tell the two apart when the same texts come again?
        # llama.cpp 10090 doesn't, and b13805 does.
        again = {}
        for order, name in [([0, 1], "without it"), ([1, 1], "with it")]:
            for on in order:
                answers = [first(say(tokens, count, on, True)) for tokens, count in zip(cut, counts)]
            again[name] = answers
        # Only now without its memory, because these answers would hide a mix-up.
        theirs = {on: [say(tokens, count, on, False) for tokens, count in zip(cut, counts)] for on in [0, 1]}
        fresh = [first(answer) for answer in theirs[1]]
        for name, answers in again.items():
            changed = np.mean([a["id"] != b["id"] for a, b in zip(answers, fresh)])
            off = [abs(np.exp(a["logprob"]) - np.exp(b["logprob"])) for a, b in zip(answers, fresh) if a["id"] == b["id"]]
            print(f"all texts {name}, then all with it: {changed:.0%} another next piece, odds move by {np.mean(off):.4f}")
    finally:
        server.kill()

    for (on, exact), written in ours.items():
        firsts = [first(answer) for answer in theirs[on]]
        off = [abs(np.exp(one["logprob"]) - odds[one["id"]].item()) for one, (odds, _) in zip(firsts, written)]
        moved = [abs(odds - plain)[one["id"]].item() for one, (odds, _), (plain, _) in zip(firsts, written, ours[0, exact])]
        pairs = [(text, answer["tokens"]) for (_, text), answer in zip(written[:WRITTEN], theirs[on])]
        shared = [next((at for at, (a, b) in enumerate(zip(*pair)) if a != b), LENGTH) for pair in pairs]
        print(json.dumps({
            "adapter": bool(on), "32_bits": exact,
            "same_next_piece": float(np.mean([one["id"] == text[0] for one, (_, text) in zip(firsts, written)])),
            "odds_differ_by": float(np.mean(off)), "at_most": float(np.max(off)),
            "the_adapter_itself_moves_them_by": float(np.mean(moved)),
            "same_24_pieces": f"{sum(a == b for a, b in pairs)} of {WRITTEN}", "same_until": float(np.mean(shared)),
        }))


if __name__ == "__main__":
    main()
