# Whistle on Dutch and English

Run on 29 December 2026 on a base M4 with 16 GB, with `cactus-compute` 4.4.1 and the [16.9 MB file](https://huggingface.co/Cactus-Compute/whistle). The audio is the full test split of [FLEURS](https://huggingface.co/datasets/google/fleurs), scored with the Whisper normalizers and `jiwer`, as transcribe.cpp does. So the error rates compare with that column of the model table.

| Test | Clips | Words wrong |
| --- | --- | --- |
| Dutch, finished recording | 364 | 29.92% |
| Dutch, language detected by the model | 364 | 31.12% |
| Dutch, live in 1-second chunks | 364 | 32.61% |
| English, finished recording | 647 | 13.61% |

- It detected Dutch as Dutch in 354 of 364 clips.
- A clip takes about 40 ms (median of 40, nothing else running). Peak memory was 132 MB, including Python.
- Its own word list was not tested here. [Cactus reports](https://cactuscompute.com/blog/whistle-best-practices) that 100 keywords cut errors on those words from 18.43% to 4.46%, on English audiobooks.
- Cactus sells it on LibriSpeech, clean English audiobooks, where it reports 4.31%. It reports 21.4% as its FLEURS average over seven languages, without a Dutch number.
- The code and weights are Apache 2.0. The Python package sends anonymous usage counts unless `CACTUS_TELEMETRY=0` is set.

## Run it again

Put the FLEURS `test.tsv` and unpacked audio in `fleurs/nl_nl.tsv` and `fleurs/nl_nl/` (the same for `en_us`), and make a folder `out`. Then:

```sh
pip install cactus-compute whisper-normalizer jiwer soundfile
export CACTUS_TELEMETRY=0
python bench.py nl_nl finished 0 1   # or detect, live, speed
python score.py
```
