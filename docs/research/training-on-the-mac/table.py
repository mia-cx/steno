"""Puts the results of `evaluate` side by side: `python3 table.py <folder with results>`.

Every way is compared with Tab as it is, on the same texts. The range is where 95 of 100 fresh draws of texts end up.
"""

import json
import random
import sys
from collections import defaultdict
from pathlib import Path


def share(rows, part, whole):
    return sum(row[part] for row in rows) / max(1, sum(row[whole] for row in rows))


def score(rows):
    return share(rows, 0, 1), 1 - share(rows, 2, 3)


found = defaultdict(dict)
for path in sorted(Path(sys.argv[1]).glob("*.log")):
    writer, adapter, count, uses, part = path.stem.split(".")
    for line in path.read_text().splitlines():
        if line.startswith("{"):
            found[writer, "" if adapter == "-" else adapter.split("-")[-1], int(count), uses][part] = json.loads(line)

dice = random.Random(0)
for writer in dict.fromkeys(key[0] for key in found):
    print(f"\n{writer}\n{'Adapter':>8} {'uses':>5} {'knows':>6} | next word right | keys saved | beside the best without an Adapter")
    cases = {key[1:]: [row for part in sorted(parts) for row in parts[part]["each"]] for key, parts in found.items()
             if key[0] == writer and len(parts) == max(len(parts) for parts in found.values())}
    if not cases:
        continue
    # Rows are compared one by one, so they have to be about the same texts. Their lengths tell.
    lengths = {tuple(row[3] for row in rows) for rows in cases.values()}
    assert len(lengths) == 1, f"the runs of {writer} are about different texts"
    plain = max((key for key in cases if not key[0]), key=lambda key: score(cases[key])[1])
    for (adapter, count, uses), rows in sorted(cases.items(), key=lambda case: (case[0][0] != "", int(case[0][0] or 0), case[0][2], case[0][1])):
        word, keys = score(rows)
        gaps = []
        for _ in range(2000):
            draw = [dice.randrange(len(rows)) for _ in rows]
            gaps.append(score([rows[i] for i in draw])[1] - score([cases[plain][i] for i in draw])[1])
        gaps.sort()
        parts = found[writer, adapter, count, uses].values()
        wait = sum(part["first_ms"] for part in parts) / len(parts)
        print(f"{adapter or '-':>8} {uses:>5} {count if set(uses) & set('ewh') else '-':>6} | {word:15.1%} | {keys:10.1%} | "
              f"{keys - score(cases[plain])[1]:+6.1%} ({gaps[50]:+.1%} to {gaps[1949]:+.1%}) | {wait:.0f} ms to the first letters")
