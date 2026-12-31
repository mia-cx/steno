"""One way against another, on all texts that both were tested with:

    python3 compare.py <folder with results> <writer> <one way> <other way>

A way is `<adapter or ->.<how many texts it knows>.<uses>`: `dutch-5000.5000.w`. The range
is where 95 of 100 fresh draws of texts end up.
"""

import json
import random
import sys
from pathlib import Path


def rows(folder, writer, way):
    found = {}
    for path in Path(folder).rglob("*.log"):
        for line in path.read_text().splitlines():
            one = json.loads(line) if line.startswith("{\"texts\"") else {}
            if "each" not in one:
                continue
            adapter = Path(one["adapter"]).name.removesuffix(".gguf")
            name, _, part = Path(one["texts"]).stem.partition(".")
            if (name, f"{adapter}.{one['count']}.{one['uses']}") == (writer, way):
                found[part] = one["each"]
    return found


def score(some):
    right, words, keys, letters = (sum(row[part] for row in some) for part in range(4))
    return right / words, 1 - keys / letters


folder, writer, *ways = sys.argv[1:]
found = [rows(folder, writer, way) for way in ways]
parts = sorted(set(found[0]) & set(found[1]))
one, other = ([row for part in parts for row in way[part]] for way in found)
assert one and [row[3] for row in one] == [row[3] for row in other], "these are about different texts"
dice, gaps = random.Random(0), []
for _ in range(4000):
    draw = [dice.randrange(len(one)) for _ in one]
    gaps.append([a - b for a, b in zip(score([one[i] for i in draw]), score([other[i] for i in draw]))])
print(f"{writer}, {len(one)} texts, {ways[0]} against {ways[1]}")
for part, name in enumerate(["next word right", "keys saved"]):
    a, b = score(one)[part], score(other)[part]
    gap = sorted(gap[part] for gap in gaps)
    print(f"  {name}: {a:.1%} against {b:.1%}, {a - b:+.1%} ({gap[100]:+.1%} to {gap[3899]:+.1%})")
