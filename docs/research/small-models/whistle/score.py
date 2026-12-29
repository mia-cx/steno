import sys, glob, json, collections, statistics as st, jiwer
from whisper_normalizer.basic import BasicTextNormalizer
from whisper_normalizer.english import EnglishTextNormalizer
g = collections.defaultdict(list)
for f in glob.glob("out/*.jsonl"): g[f[4:].rsplit(".",2)[0]] += map(json.loads, open(f))
for k, v in sorted(g.items()):
    n = EnglishTextNormalizer() if k.startswith("en") else BasicTextNormalizer()
    w = jiwer.process_words([n(x["ref"]) for x in v], [n(x["hyp"]) for x in v])
    print(k, len(v), f"WER {100*w.wer:.2f}% sub {w.substitutions} del {w.deletions} ins {w.insertions}", "langs", dict(collections.Counter(x["lang"] for x in v)),
      f"realtime x{sum(x['sec'] for x in v)/sum(x['took'] for x in v):.0f} median {1000*st.median(x['took'] for x in v):.0f} ms",
      "empty", sum(not x["hyp"].strip() for x in v), *( [f"pass_ms median {st.median(p for x in v for p in x['pass_ms']):.0f}"] if "live" in k else []))
