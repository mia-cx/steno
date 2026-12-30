# How Talk makes its text

Measured on 29 and 30 December 2026 on a base M4 with 16 GB, with Nemotron Labs Unified 0.6B (Q8_0). The code is `crates/steno-core/src/talk.rs`. Other programs were using the Mac at the same time, so the times are rough and rather too long.

## Answer

**What Steno writes comes from finished pieces of sound, and the live words are only for the bar.** Pieces have fewer wrong words in every set, and they take the dictionary.

- A piece ends at a pause of 0.75 seconds, or after 20 to 30 seconds at the quietest moment.
- Each piece is transcribed and cleaned while the owner still talks, so only the last one is left at the release.
- When a piece is empty and the live words aren't, the live words are used.

## Live words or pieces

Words wrong, for clips of English and Dutch FLEURS. The longer rows are English clips joined without a pause, 2,082 words per row.

| | Live | Pieces |
| --- | ---: | ---: |
| English, 100 clips | 6.1% | 5.5% |
| Dutch, 100 clips | 10.9% | 9.2% |
| 15 seconds | 7.4% | 5.6% |
| 30 seconds | 8.9% | 5.9% |
| 1 minute | 7.5% | 6.0% |
| 2 minutes | 8.3% | 5.8% |
| 4 minutes | 8.4% | 5.9% |

- In long dictations the live words miss more: 58 to 68 words, against 15 to 19 for pieces in the rows from 30 seconds on.
- Twenty terms that nobody says in these clips changed nothing.
- Eight sentences in turns of English and Dutch came out complete, each in its own language.

## The longest piece

One-minute recordings, cut at the quietest moment and not at pauses. That is the worst case, for somebody who never stops.

| Longest piece | Words wrong | A long piece takes |
| --- | ---: | ---: |
| 60 seconds | 6.7% | 0.92 s |
| **30 seconds** | **7.1%** | **0.42 s** |
| 15 seconds | 7.7% | 0.22 s |

With the pauses that people do make, a one-minute recording has 6.0%, as in the table above.

## From the release to the text

The real speech helper and Apple's own model, with the sound played at its own speed. The microphone and the text field were played too, so putting the text in an app comes on top.

| Dictation | Text after |
| --- | ---: |
| 5 of 4 to 5 seconds | 0.48 to 0.61 s |
| 3 of 15 seconds | 0.55 to 0.89 s |
| 30 seconds, English and Dutch | 0.28 s |
| 51 seconds | 1.24 s |

- Hearing the last piece takes 0.04 to 0.28 seconds. Cleaning it takes the rest, about 0.35 seconds for 12 words and 0.95 for 39.
- **Apple's model falls asleep after about 5 seconds without work.** Its next answer then takes 0.73 seconds instead of 0.38 for 12 words. So Steno wakes it every 3 seconds during a dictation.
- After 1.5 seconds of cleaning, the rest goes in as it was heard, with the word lists. On a Mac that is busy with other models, this happened in a third of the dictations.

`crates/steno/src/engine/tests/real.rs` repeats this.

## An hour of dictating

382 dictations of about 10 seconds, played as fast as Steno finished them, in 21 minutes.

- The speech helper used between 172 and 288 MB, without a trend.
- The app's side went from 133 to 158 MB, and 121 of that is the sound that the test itself holds. After 98 dictations macOS's `leaks` found nothing.
