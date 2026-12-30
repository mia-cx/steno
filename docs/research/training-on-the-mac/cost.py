"""What a training step costs in time and memory: `python3 cost.py <gguf> <base> <texts.json> [length,layers,checkpoint,cache in GB ...]`.

Each case takes a few steps with mlx-lm's own trainer, in a process of its own.
"""

import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path

CASES = ["512,28,1,0.1", "512,28,1,0.6", "256,28,1,0.6"]


def one(path, base, texts, case):
    import mlx.core as mx
    import mlx.optimizers as optim
    from mlx_lm.tuner.trainer import TrainingArgs, train
    from mlx_lm.tuner.utils import linear_to_lora_layers

    from model import load
    from train import Packed, power

    length, layers, checkpoint, keep = [int(part) for part in case.split(",")[:3]] + [int(float(case.split(",")[3]) * 1e9)]
    model, tokenizer = load(path, base)
    mx.set_cache_limit(keep)
    model.freeze()
    linear_to_lora_layers(model, layers, {"rank": 8, "scale": 2.0, "dropout": 0.0})
    learn = Packed(json.loads(Path(texts).read_text())["learn"][-200:], tokenizer, (Path(base) / "header.txt").read_text(), length)
    mx.reset_peak_memory()
    seen = []

    class Watch:
        def on_train_loss_report(self, info):
            seen.append(info["tokens_per_second"])

        def on_val_loss_report(self, info):
            pass

    steps = 4 * 512 // length
    arguments = TrainingArgs(batch_size=1, iters=3 * steps, steps_per_report=steps, steps_per_save=10**9, max_seq_length=length,
                             grad_checkpoint=bool(checkpoint), adapter_file=f"{tempfile.gettempdir()}/unused.safetensors", clear_cache_threshold=keep)
    train(model, optim.AdamW(learning_rate=1e-4), learn, args=arguments, training_callback=Watch())
    print(json.dumps({"length": length, "layers": layers, "checkpoint": checkpoint, "cache_gb": keep / 1e9, "tokens_per_s": round(max(seen)),
                      "peak_gb": round(mx.get_peak_memory() / 1e9, 2), "watts_and_heat": power()}))


if __name__ == "__main__":
    if sys.argv[1] == "one":
        one(*sys.argv[2:])
    else:
        for case in sys.argv[4:] or CASES:
            command = ["/usr/bin/time", "-l", sys.executable, __file__, "one", *sys.argv[1:4], case]
            done = subprocess.run(command, capture_output=True, text=True)
            line = next((line for line in done.stdout.splitlines() if line.startswith("{")), done.stderr.split(" real ")[0][-900:])
            footprint = next((int(line.split()[0]) / 1e9 for line in done.stderr.splitlines() if "peak memory footprint" in line), 0)
            print(line, f"| the whole process {footprint:.2f} GB", flush=True)
            time.sleep(3)
