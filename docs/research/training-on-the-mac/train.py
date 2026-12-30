"""Trains an Adapter with mlx-lm's own trainer and writes it for llama.cpp:

    python3 train.py <gguf> <base> <texts.json> <how many texts> <adapter.gguf> [setting=value ...]

It learns from the latest texts, looks now and then at the 100 texts that are kept for that, and writes the best state so
far. The last line is JSON with what it took.
"""

import json
import random
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import gguf
import mlx.core as mx
import mlx.optimizers as optim
import numpy as np
from mlx.utils import tree_flatten, tree_unflatten
from mlx_lm.tuner.callbacks import TrainingCallback
from mlx_lm.tuner.trainer import TrainingArgs, evaluate, grad_checkpoint, train
from mlx_lm.tuner.utils import linear_to_lora_layers

from model import NAMES, load

SETTINGS = {
    "length": 512, "layers": 16, "rank": 8, "scale": 2.0, "rate": 2e-4, "passes": 1, "checkpoint": 1,
    # Memory that MLX may keep for the next step, in GB.
    "cache": 0.6,
    # Seconds after which it stops. The same command goes on from there, and the exit code 75 says that it should.
    "most": 420,
}


class Packed:
    """Many texts in one sequence, with Tab's own words in front, each like the text that Tab asks a model to continue."""

    def __init__(self, texts, tokenizer, header, length):
        encode = lambda text: tokenizer.encode(text, add_special_tokens=False)
        start, self.items = encode(header), []
        items = [encode(f"{text}\n\n§") for text in texts]
        # Every sequence starts with the header, and what the model has to say itself starts right after it.
        now = list(start)
        for item in items:
            if len(now) + len(item) > length and len(now) > len(start):
                self.items.append((now, len(start)))
                now = list(start)
            now += item[: length - len(start)]
        self.items.append((now, len(start)))

    def __len__(self):
        return len(self.items)

    def __getitem__(self, index):
        return self.items[index]


def power():
    """The watts that the whole Mac takes, the middle and highest temperature of the chip, and macOS's own worry about it."""
    seen = subprocess.run(["ioreg", "-rn", "AppleSmartBattery"], capture_output=True, text=True).stdout
    watts = int((re.search(r'"SystemLoad" ?= ?(\d+)', seen) or [0, 0])[1]) / 1000
    heat = subprocess.run(["./heat"], capture_output=True, text=True).stdout.split()
    return [round(watts, 1), *map(int, heat)]


class Watch(TrainingCallback):
    """Keeps an eye on speed and heat."""

    def __init__(self):
        self.speeds, self.heat = [], []

    def on_train_loss_report(self, info):
        self.speeds.append(round(info["tokens_per_second"]))
        self.heat.append(power())


def write(weights, rank, scale, path):
    """MLX computes `x @ a @ b * scale`, and llama.cpp `b @ (a @ x) * alpha / rank` with both matrices the other way up."""
    writer = gguf.GGUFWriter(path, "qwen3")
    writer.add_type("adapter")
    writer.add_string("adapter.type", "lora")
    writer.add_float32("adapter.lora.alpha", scale * rank)
    names = {ours: theirs for theirs, ours in NAMES.items()}
    for name, value in weights.items():
        _, _, layer, block, part, matrix = name.split(".")
        value = np.array(value.astype(mx.float16)).T
        writer.add_tensor(f"blk.{layer}.{names[f'{block}.{part}']}.weight.{matrix}", np.ascontiguousarray(value))
    writer.write_header_to_file()
    writer.write_kv_data_to_file()
    writer.write_tensors_to_file()
    writer.close()


def main():
    path, base, texts, count, out, *changes = sys.argv[1:]
    settings = SETTINGS | {name: json.loads(value) for name, value in (change.split("=") for change in changes)}
    started = time.time()
    mx.random.seed(0)
    model, tokenizer = load(path, base)
    # Enough to use a step's memory again in the next one. With less, a step takes a quarter longer.
    keep = int(settings["cache"] * 1e9)
    mx.set_cache_limit(keep)
    model.freeze()
    linear_to_lora_layers(model, settings["layers"], {"rank": settings["rank"], "scale": settings["scale"], "dropout": 0.0})
    if settings["checkpoint"]:
        grad_checkpoint(model.layers[0])
    header = (Path(base) / "header.txt").read_text()
    texts = json.loads(Path(texts).read_text())
    learn = texts["learn"][-int(count) :]
    dice = random.Random(0)
    passes = []
    for _ in range(settings["passes"]):
        # Every pass puts other texts beside each other, or else the model learns whole sequences by heart.
        dice.shuffle(learn)
        passes.append(Packed(learn, tokenizer, header, settings["length"]))
    order = [item for one in passes for item in one.items]
    stop = Packed(texts["stop"], tokenizer, header, settings["length"])
    warm = min(20, len(order) // 5)
    rate = optim.cosine_decay(settings["rate"], len(order) - warm, settings["rate"] / 10)
    # With only a few steps there is nothing to warm up.
    if warm:
        rate = optim.join_schedules([optim.linear_schedule(1e-6, settings["rate"], warm), rate], [warm])
    optimizer = optim.AdamW(learning_rate=rate)

    # What an earlier round got to.
    saved, state = Path(f"{out}.state.safetensors"), {"step": 0, "losses": [], "train_s": 0, "rounds": 0, "speeds": [], "heat": [], "peak_gb": 0}
    if saved.exists():
        weights, kept = mx.load(str(saved), return_metadata=True)
        state = json.loads(kept["state"])
        model.load_weights([(name[6:], value) for name, value in weights.items() if name.startswith("model.")], strict=False)
        optimizer.state = tree_unflatten([(name[10:], value) for name, value in weights.items() if name.startswith("optimizer.")])
    ready = time.time()
    mx.reset_peak_memory()

    def look():
        """The loss on the texts that are kept apart. The best one so far is what comes out."""
        loss = evaluate(model, stop, 1, -1, settings["length"], clear_cache_threshold=keep)
        if loss < min((loss for _, loss in state["losses"]), default=float("inf")):
            write(dict(tree_flatten(model.trainable_parameters())), settings["rank"], settings["scale"], out)
        state["losses"].append((state["step"], loss))
        print("after", state["step"], "of", len(order), "steps:", round(loss, 4), f"{time.time() - started:.0f} s", flush=True)

    if state["step"] == 0:
        look()
    piece = max(5, min(60, len(order) // (4 * settings["passes"]) or 1))
    while state["step"] < len(order):
        steps = order[state["step"] : state["step"] + piece]
        batches = lambda **_: ((mx.array([item]), mx.array([[start, len(item)]])) for item, start in steps)
        arguments = TrainingArgs(
            batch_size=1, iters=len(steps), steps_per_report=min(10, len(steps)), steps_per_save=10**9,
            max_seq_length=settings["length"], adapter_file=f"{tempfile.gettempdir()}/unused.safetensors",
            # Otherwise mlx-lm empties the cache after every step.
            clear_cache_threshold=keep,
        )
        watch = Watch()
        train(model, optimizer, order, args=arguments, training_callback=watch, iterate_batches=batches)
        state["step"] += len(steps)
        state["speeds"] += watch.speeds
        state["heat"] += watch.heat
        # After every quarter of a pass, or every few hundred steps.
        look()
        if time.time() - started > settings["most"]:
            break
    done = time.time()
    state["train_s"] += done - ready
    state["rounds"] += 1
    state["peak_gb"] = max(state["peak_gb"], mx.get_peak_memory() / 1e9)
    if state["step"] < len(order):
        weights = {f"model.{name}": value for name, value in tree_flatten(model.trainable_parameters())}
        weights |= {f"optimizer.{name}": value for name, value in tree_flatten(optimizer.state)}
        mx.save_safetensors(str(saved), weights, {"state": json.dumps(state)})
        print("to be continued")
        sys.exit(75)
    saved.unlink(missing_ok=True)
    few = lambda values: values[:: max(1, len(values) // 10)]
    print(json.dumps(state | {
        "losses": [(step, round(loss, 4)) for step, loss in state["losses"]], "texts": sys.argv[3], "count": int(count), "settings": settings, "sequences": len(passes[0]),
        "tokens": sum(len(item) - start for item, start in passes[0].items), "load_s": round(ready - started, 1),
        "speeds": few(state["speeds"]), "heat": few(state["heat"]), "adapter_mb": Path(out).stat().st_size / 1e6,
    }))


if __name__ == "__main__":
    main()
