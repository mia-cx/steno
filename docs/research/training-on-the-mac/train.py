"""Trains an Adapter with mlx-lm's own trainer and writes it for llama.cpp:

    python3 train.py <gguf> <base> <texts.json> <how many texts> <adapter.gguf> [setting=value ...]

It learns from the latest texts, looks after every pass at the 100 texts that are kept for that, and keeps the best
pass. The last line is JSON with what it took.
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
from mlx.utils import tree_flatten
from mlx_lm.tuner.callbacks import TrainingCallback
from mlx_lm.tuner.trainer import TrainingArgs, train
from mlx_lm.tuner.utils import linear_to_lora_layers

from model import NAMES, load

SETTINGS = {
    "length": 512, "batch": 1, "layers": 16, "rank": 8, "scale": 2.0, "rate": 2e-4, "passes": 4, "checkpoint": 1,
    # Seconds after which it stops with the best pass so far.
    "most": 540,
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
    def __init__(self, model, most):
        self.model, self.end = model, time.time() + most
        self.best, self.losses, self.speeds, self.heat, self.kept = float("inf"), [], [], [], None

    def on_train_loss_report(self, info):
        self.speeds.append(info["tokens_per_second"])
        self.heat.append(power())

    def on_val_loss_report(self, info):
        loss = info["val_loss"]
        self.losses.append(round(loss, 4))
        if loss < self.best:
            self.best = loss
            self.kept = {name: mx.array(value) for name, value in tree_flatten(self.model.trainable_parameters())}
        elif len(self.losses) > 2 and loss > self.best * 1.01:
            raise Enough
        if time.time() > self.end:
            raise Enough


class Enough(Exception):
    pass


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
    np.random.seed(0)
    model, tokenizer = load(path, base)
    model.freeze()
    how = {"rank": settings["rank"], "scale": settings["scale"], "dropout": 0.0}
    linear_to_lora_layers(model, settings["layers"], how)
    header = (Path(base) / "header.txt").read_text()
    texts = json.loads(Path(texts).read_text())
    learn = texts["learn"][-int(count) :]
    random.Random(0).shuffle(learn)
    learn = Packed(learn, tokenizer, header, settings["length"])
    stop = Packed(texts["stop"], tokenizer, header, settings["length"])
    tokens = sum(len(item) - start for item, start in learn.items)
    steps = max(1, len(learn) // settings["batch"])
    ready, before = time.time(), power()
    mx.reset_peak_memory()
    watch = Watch(model, settings["most"] - (ready - started))
    iters = max(steps * settings["passes"], 20)
    # At least a few looks in between, also when there is little to learn from.
    look = max(steps, iters // 8) if steps < 20 else steps // 2 if steps > 200 else steps
    arguments = TrainingArgs(
        batch_size=settings["batch"], iters=iters, val_batches=-1, steps_per_report=10, steps_per_eval=look,
        steps_per_save=10**9, max_seq_length=settings["length"], grad_checkpoint=bool(settings["checkpoint"]),
        adapter_file=f"{tempfile.gettempdir()}/unused.safetensors", clear_cache_threshold=100_000_000,
    )
    warm = optim.join_schedules(
        [optim.linear_schedule(0, settings["rate"], min(20, iters // 5)), optim.cosine_decay(settings["rate"], iters)],
        [min(20, iters // 5)],
    )
    try:
        train(model, optim.AdamW(learning_rate=warm), learn, stop, args=arguments, training_callback=watch)
    except Enough:
        pass
    write(watch.kept, settings["rank"], settings["scale"], out)
    done = time.time()
    print(json.dumps({
        "texts": sys.argv[3], "count": int(count), "settings": settings, "tokens": tokens, "sequences": len(learn),
        "losses": watch.losses, "peak_gb": mx.get_peak_memory() / 1e9, "load_s": ready - started,
        "train_s": done - ready, "tokens_per_s": [round(speed) for speed in watch.speeds[:: max(1, len(watch.speeds) // 8)]],
        "watts_and_heat": [before, *watch.heat[:: max(1, len(watch.heat) // 8)]],
        "adapter_mb": Path(out).stat().st_size / 1e6,
    }))


if __name__ == "__main__":
    main()
