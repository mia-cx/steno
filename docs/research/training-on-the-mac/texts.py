"""Collects short texts by one writer: `python3 texts.py <folder>`.

Three writers, each with 5,000 texts to learn from, 100 to stop on and 150 to test on, in the order they were written:
- `english`: Cory Doctorow's Pluralistic, CC BY 4.0. https://pluralistic.net
- `dutch`: Multatuli's Woutertje Pieterse, public domain. https://www.gutenberg.org/ebooks/23796 and 30751
- `chat`: a made-up person who writes short messages in Dutch and English with fixed habits. The sentences come from
  Tatoeba, CC BY 2.0 FR. https://tatoeba.org
"""

import bz2
import html
import json
import random
import re
import subprocess
import sys
from pathlib import Path

LEARN, STOP, TEST = 5_000, 100, 150


def get(url):
    # curl trusts the same certificates as macOS, and Python's own list lacks the one of Gutenberg.
    return subprocess.run(["curl", "-sSfL", "-m", "100", url], check=True, capture_output=True).stdout


def english():
    texts = []
    for page in range(1, 60):
        url = f"https://pluralistic.net/wp-json/wp/v2/posts?per_page=20&page={page}&_fields=content"
        for post in json.loads(get(url)):
            body = post["content"]["rendered"]
            # Without what he quotes, and without the lists around the articles.
            articles = re.split(r"(?=<h1)", body)
            lists = r"<h1[^>]*>\s*(Today's links|Hey look|Object perm|This day|Upcoming|Recent|Latest|Colophon|How to get)"
            body = "".join(article for article in articles if not re.match(lists, article.replace("’", "'")))
            body = re.sub(r"(?s)<(blockquote|script|style|figure|ul|ol|h\d).*?</\1>", "\n", body)
            found = [plain(text) for text in re.findall(r"(?s)<p[^>]*>(.*?)</p>", body)]
            # Newest post first, and its paragraphs from the last one back.
            texts += [text for text in reversed(found) if 5 <= len(text.split()) <= 60 and "http" not in text]
        texts = list(dict.fromkeys(texts))
        if len(texts) >= LEARN + STOP + TEST:
            break
    return texts[::-1]


def plain(text):
    return " ".join(html.unescape(re.sub(r"<[^>]+>", "", text)).split())


def dutch():
    texts = []
    for book in [23796, 30751]:
        text = get(f"https://www.gutenberg.org/ebooks/{book}.txt.utf-8").decode("utf-8-sig").replace("\r", "")
        text = re.split(r"\*\*\* ?(?:START|END) OF .*\n", text)[1]
        for paragraph in text.split("\n\n"):
            paragraph = " ".join(paragraph.replace("_", "").split())
            # A long paragraph becomes a few texts of whole sentences.
            piece = []
            for sentence in re.split(r"(?<=[.!?]) +(?=[A-Z—'\"„])", paragraph):
                if piece and len(" ".join(piece + [sentence]).split()) > 40:
                    texts.append(" ".join(piece))
                    piece = []
                piece.append(sentence)
            texts.append(" ".join(piece))
    good = lambda text: 5 <= len(text.split()) <= 60 and text.upper() != text and "[" not in text
    return list(dict.fromkeys(filter(good, texts)))


RULES = {
    "eng": {
        "because": "bc", "you": "u", "your": "ur", "are": "r", "going to": "gonna", "want to": "wanna", "please": "pls",
        "thanks": "thx", "thank you": "thx", "really": "rly", "people": "ppl", "tomorrow": "tmrw", "about": "abt",
        "with": "w", "something": "smth", "though": "tho", "very": "super", "good": "solid", "have to": "gotta",
    },
    "nld": {
        "ik": "k", "het": "t", "een": "n", "niet": "nie", "even": "ff", "misschien": "mss", "gewoon": "gwn", "maar": "mr",
        "dat is": "das", "wat is": "wats", "goed": "prima", "heel": "mega", "erg": "mega", "waarom": "wrm", "morgen": "mrgn",
        "natuurlijk": "tuurlijk", "met": "mt", "weet je": "wjw", "iets": "iets", "vandaag": "vndg",
    },
}
OPENINGS = {"eng": ["ok so ", "honestly "], "nld": ["nou ", "ja weet je "]}
ENDINGS = {"eng": [" lol", " or smth"], "nld": [" haha", " ofzo"]}


def chat():
    dice = random.Random(25)
    per_language = []
    for language, rules in RULES.items():
        packed = get(f"https://downloads.tatoeba.org/exports/per_language/{language}/{language}_sentences.tsv.bz2")
        lines = bz2.BZ2Decompressor().decompress(packed, 12_000_000).decode(errors="ignore").split("\n")[:-1]
        sentences = [line.split("\t")[2] for line in lines]
        dice.shuffle(sentences)
        texts, starts = [], set()
        for sentence in sentences:
            words = sentence.split()
            # Many sentences there are variations on one another, which would make the test too easy.
            start = " ".join(sorted(words, key=len)[-2:]).lower()
            if 4 <= len(words) <= 14 and start not in starts and not re.search(r"\b(Tom|Mary|Maria)\b", sentence):
                starts.add(start)
                texts.append(habits(sentence, rules, OPENINGS[language], ENDINGS[language], dice))
            if len(texts) == (LEARN + STOP + TEST) // 2:
                break
        per_language.append(texts)
    return [text for pair in zip(*per_language) for text in pair]


def habits(text, rules, openings, endings, dice):
    text = re.sub(r"[.\"“”„]", "", text.lower().replace("’", "'")).replace("'", "")
    for word in sorted(rules, key=len, reverse=True):
        text = re.sub(rf"\b{word}\b", rules[word], text)
    if dice.random() < 0.2:
        text = dice.choice(openings) + text
    if dice.random() < 0.2 and not text.endswith(("?", "!")):
        text += dice.choice(endings)
    return text


if __name__ == "__main__":
    folder = Path(sys.argv[1])
    folder.mkdir(exist_ok=True)
    for writer in [english, dutch, chat]:
        texts = writer()
        print(writer.__name__, len(texts), "texts")
        texts = texts[-(LEARN + STOP + TEST) :]
        assert len(texts) == LEARN + STOP + TEST, "too few"
        words = sum(len(text.split()) for text in texts)
        print(f"  {words / len(texts):.1f} words each, such as:", *texts[-3:], sep="\n  ")
        cuts = {"learn": texts[:LEARN], "stop": texts[LEARN:-TEST], "test": texts[-TEST:]}
        (folder / f"{writer.__name__}.json").write_text(json.dumps(cuts, ensure_ascii=False, indent=0))
