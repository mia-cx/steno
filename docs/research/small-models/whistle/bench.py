"""Whistle on FLEURS test. usage: bench.py <nl_nl|en_us> <finished|detect|live|speed> <shard> <shards>"""
import sys, csv, glob, json, os, time, resource
import soundfile as sf, numpy as np
from cactus.agent.whistle import Whistle   # skips the package's usage statistics
loc, mode, shard, shards = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
wav = {os.path.basename(p): p for p in glob.glob(f"fleurs/{loc}/**/*.wav", recursive=True)}
rows = [r for r in csv.reader(open(f"fleurs/{loc}.tsv"), delimiter="\t", quoting=csv.QUOTE_NONE) if r[1] in wav]
if mode == "speed": rows = rows[:40]
m = Whistle(); lang = loc[:2]
out = open(f"out/{loc}.{mode}.{shard}.jsonl", "w")
for r in rows[shard::shards]:
    a, sr = sf.read(wav[r[1]], dtype="float32"); assert sr == 16000
    t = time.perf_counter()
    if mode == "live":
        steps = list(m.stream((a[i:i+16000] for i in range(0, len(a), 16000)), language=lang))
        text = " ".join(s["text"].strip() for s in steps if s["text"].strip()); got = lang
        extra = {"pass_ms": [s["pass_ms"] for s in steps if "pass_ms" in s]}
    else:
        x = m.transcribe(a, language=None if mode == "detect" else lang); text, got, extra = x["text"], x["language"], {}
    out.write(json.dumps({"ref": r[2], "hyp": text, "lang": got, "sec": len(a)/sr, "took": time.perf_counter()-t, **extra}, ensure_ascii=False)+"\n")
print(loc, mode, shard, "peak MB", resource.getrusage(resource.RUSAGE_SELF).ru_maxrss/1e6)
