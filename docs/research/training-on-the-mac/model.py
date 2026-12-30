"""Opens a Qwen3 GGUF in MLX, with the same weights and without a second download or file.

llama.cpp's Q4_K keeps 32 weights as 4-bit numbers with one scale and one offset, and so does MLX, so those move over as
they are. Q6_K has no twin in MLX and becomes 8 bits, which adds about a tenth of the error that Q6_K itself has.
"""

import json
import sys
import time
from pathlib import Path

import gguf
import mlx.core as mx
import mlx.nn as nn
import mlx_lm
import numpy as np
from gguf.constants import GGMLQuantizationType as Kind
from mlx_lm.models import qwen3
from mlx_lm.tokenizer_utils import TokenizerWrapper
from transformers import PreTrainedTokenizerFast

NAMES = {
    "attn_q": "self_attn.q_proj", "attn_k": "self_attn.k_proj", "attn_v": "self_attn.v_proj",
    "attn_output": "self_attn.o_proj", "attn_q_norm": "self_attn.q_norm", "attn_k_norm": "self_attn.k_norm",
    "ffn_gate": "mlp.gate_proj", "ffn_up": "mlp.up_proj", "ffn_down": "mlp.down_proj",
    "attn_norm": "input_layernorm", "ffn_norm": "post_attention_layernorm",
}
GROUP = 32


def name_of(tensor):
    if tensor == "token_embd.weight":
        return "model.embed_tokens"
    if tensor == "output_norm.weight":
        return "model.norm"
    _, layer, part, _ = tensor.split(".")
    return f"model.layers.{layer}.{NAMES[part]}"


def q4(data):
    """The 4-bit numbers, scales and offsets of a Q4_K tensor, in MLX's order."""
    rows = data.shape[0]
    blocks = data.reshape(-1, 144)
    whole = blocks[:, :4].copy().view(np.float16).astype(np.float32)
    scales, offsets = gguf.quants.Q4_K.get_scale_min(blocks[:, 4:16])
    low_high = blocks[:, 16:].reshape(-1, 4, 32)
    numbers = np.concatenate([low_high & 15, low_high >> 4], axis=2).reshape(-1, 2)
    packed = (numbers[:, 0] | numbers[:, 1] << 4).astype(np.uint8).reshape(rows, -1).view(np.uint32)
    each = lambda values, by: mx.array((values * by).reshape(rows, -1)).astype(mx.bfloat16)
    return mx.array(packed), each(scales.astype(np.float32), whole[:, :1]), each(-offsets.astype(np.float32), whole[:, 1:])


def q6(data):
    """A Q6_K tensor as 8-bit numbers, scales and offsets. A few rows at a time, because unpacked it is six times as big."""
    pieces = []
    for rows in np.array_split(data, max(1, data.shape[0] // 8192)):
        blocks = rows.reshape(-1, 210)
        scales = mx.array(blocks[:, 192:208].view(np.int8)).astype(mx.float32)
        whole = mx.array(blocks[:, 208:].copy().view(np.float16)).astype(mx.float32)
        low = mx.array(blocks[:, :128]).reshape(-1, 2, 64)
        high = mx.array(blocks[:, 128:192]).reshape(-1, 2, 32)
        low = mx.concatenate([low & 15, low >> 4], axis=2).reshape(-1, 16, 16)
        high = mx.concatenate([(high >> by) & 3 for by in (0, 2, 4, 6)], axis=2).reshape(-1, 16, 16)
        numbers = (low | high << 4).astype(mx.float32) - 32
        full = (numbers * scales[..., None] * whole[..., None]).reshape(rows.shape[0], -1).astype(mx.bfloat16)
        pieces.append(mx.quantize(full, group_size=GROUP, bits=8))
        mx.eval(pieces[-1])
    return [mx.concatenate(part) for part in zip(*pieces)]


def load(path, base):
    """The model and its tokenizer. `base` has the original config.json and tokenizer.json."""
    # MLX keeps memory that it is done with, unless told how much of that is fine.
    mx.set_cache_limit(100_000_000)
    config = json.loads((Path(base) / "config.json").read_text())
    model = qwen3.Model(qwen3.ModelArgs.from_dict(config))
    weights, bits = [], {}
    for tensor in gguf.GGUFReader(path).tensors:
        name = name_of(tensor.name)
        if tensor.tensor_type == Kind.F32:
            weights.append((f"{name}.weight", mx.array(tensor.data).astype(mx.bfloat16)))
            continue
        bits[name], parts = (4, q4(tensor.data)) if tensor.tensor_type == Kind.Q4_K else (8, q6(tensor.data))
        mx.eval(parts)
        weights += [(f"{name}.{part}", value) for part, value in zip(["weight", "scales", "biases"], parts)]
    # A model starts with random weights at full size, which is never needed. They are only made when somebody looks.
    nn.quantize(model, class_predicate=lambda name, _: name in bits and {"group_size": GROUP, "bits": bits[name]})
    model.load_weights(weights)
    mx.eval(model.parameters())
    model.eval()
    return model, PreTrainedTokenizerFast(tokenizer_file=str(Path(base) / "tokenizer.json"))


if __name__ == "__main__":
    path, base = sys.argv[1:]
    start = time.time()
    model, tokenizer = load(path, base)
    print(f"{time.time() - start:.1f} s, {mx.get_active_memory() / 1e9:.2f} GB, at most {mx.get_peak_memory() / 1e9:.2f}")
    # Checks it against llama.cpp's own way to unpack.
    parts = dict(model.named_modules())
    worst = {}
    for tensor in gguf.GGUFReader(path).tensors:
        if tensor.tensor_type != Kind.F32 and ("blk.0." in tensor.name or "blk.14." in tensor.name):
            ours = parts[name_of(tensor.name)]
            ours = np.array(mx.dequantize(ours.weight, ours.scales, ours.biases, GROUP, ours.bits).astype(mx.float32))
            theirs = gguf.quants.dequantize(np.array(tensor.data), tensor.tensor_type)
            off = np.sqrt(((ours - theirs) ** 2).mean() / (theirs**2).mean())
            worst[tensor.tensor_type.name] = max(worst.get(tensor.tensor_type.name, 0), off)
    print("largest difference, as a share of the weights:", {kind: f"{off:.2%}" for kind, off in worst.items()})
    print(mlx_lm.generate(model, TokenizerWrapper(tokenizer), "The capital of France is", max_tokens=8))
