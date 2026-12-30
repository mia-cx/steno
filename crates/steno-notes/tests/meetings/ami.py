"""Makes transcripts of public meetings for `measure.rs`: python3 ami.py ami_public_manual_1.6.2.zip folder

The words come from the AMI Meeting Corpus (Carletta et al., CC BY 4.0, https://groups.inf.ed.ac.uk/ami/corpus/), and stay
out of this repository. The files beside this script hold what people noted down about each meeting, in the form that
`measure.rs` reads.
"""

import pathlib
import sys
import xml.etree.ElementTree as ET
import zipfile

PAUSE = 1.5  # Seconds that end a turn, as in steno-core.

archive, folder = zipfile.ZipFile(sys.argv[1]), pathlib.Path(sys.argv[2])
for notes in pathlib.Path(__file__).parent.glob("*.txt"):
    turns = []
    for number, person in enumerate("ABCD", 1):
        start, end, text = 0, 0, ""
        for word in ET.fromstring(archive.read(f"words/{notes.stem.removeprefix("practice-")}.{person}.words.xml")):
            if word.tag != "w" or not word.get("starttime"):
                continue
            begins = float(word.get("starttime"))
            if text and begins - end > PAUSE:
                turns.append((start, number, text))
                text = ""
            if not text:
                start = begins
            text += ("" if word.get("punc") or not text else " ") + (word.text or "")
            end = float(word.get("endtime") or begins)
        if text:
            turns.append((start, number, text))
    lines = [f"Speaker {number}: {text}\n" for _, number, text in sorted(turns)]
    (folder / notes.name).write_text(notes.read_text() + "---\n" + "".join(lines))
