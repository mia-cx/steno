#!/usr/bin/env python3
"""Packs the names that steno-redact knows: names.py names.json.gz > src/names.bin

names.json.gz comes from `scripts/names.js` of topdesk-mcp, which asks Wikidata (CC0) for the names that several people
have. `src/names.rs` says what the packed list looks like.
"""
import gzip, json, sys

MOST_SHARED = 15
PLAIN = str.maketrans({"ø": "o", "ł": "l", "đ": "d", "ð": "d", "ħ": "h", "ı": "i", "ß": "ss", "æ": "ae", "œ": "oe", "þ": "th", "ə": "e"})

lists = json.load(gzip.open(sys.argv[1]))
names = {}
for bit, kind in enumerate(["given", "family", "ordinary"]):
    for name in lists[kind].split("|"):
        name = name.translate(PLAIN)
        if name.isascii():
            names[name] = names.get(name, 0) | 1 << bit
        else:
            print("left out", name, file=sys.stderr)

previous = ""
for name, kinds in sorted(names.items()):
    shared = 0
    while shared < min(MOST_SHARED, len(name), len(previous)) and name[shared] == previous[shared]:
        shared += 1
    sys.stdout.buffer.write(bytes([0x80 | kinds << 4 | shared]) + name[shared:].encode())
    previous = name
