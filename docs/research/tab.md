# Tab with its real model

Measured on 30 December 2026 on a base M4 with 16 GB, with Qwen3 1.7B Base (Q4_K_M) in a llama server. The fields and the owner were made up, and everything between them was the real Engine: the pause, the question, the clean-up of the answer and the learning. `crates/steno/src/tab/real.rs` repeats this.

## Answer

**A suggestion is there about 70 milliseconds after a letter, also the first one in a field.** That includes the 30 milliseconds in which Tab waits for another letter. The goal was 200.

| From the last letter to the grey text | Half within | 9 of 10 within |
| --- | ---: | ---: |
| First in a field, a second after the cursor came | 69 ms | 94 ms |
| First in a field, typing at once | 72 ms | 102 ms |
| The next ones | 70 ms | 78 ms |
| In a text of 4,000 characters | 68 ms | 74 ms |

- Eight fields in English and Dutch, 10 letters a second, 152 suggestions. This leaves out how long another app takes to give its text and how long macOS takes to draw.
- The model reads the prompt as soon as the cursor stays in a field for 150 milliseconds. So the first letters only add what is new.
- When the model isn't in memory, the first suggestion takes 3 to 5 seconds, also while the owner types on. The model leaves memory after 20 minutes without a letter.
- The part of a long text that the model reads begins at a sentence, and stays the same for some hundred letters. Before, it moved with every letter, and the model had to read all of it again.

## Beside a Call

A Call with two recordings, the Notes model and Tab, all at the same time.

| | Half within | 9 of 10 within |
| --- | ---: | ---: |
| First in a field, a second after the cursor came | 69 ms | 97 ms |
| First in a field, typing at once | 230 ms | 303 ms |
| The next ones | 74 to 108 ms | 84 to 147 ms |

The words of the Call were as fast as without Tab: half within 1.3 s.

## Memory

The most that each part took at one moment, with everything running.

| | MB |
| --- | ---: |
| The Engine of a Call | 55 |
| Speech helper, for Talk and the Call | 502 |
| Llama server for the Notes | 627 |
| Llama server for Tab | 581 |
| Together | 1,772 |

- The model files come on top: 2.1 GB for the Notes and 1.1 GB for Tab. macOS reads them into memory and can drop them again.
- macOS reported no shortage of memory at any moment.
- The window of Steno isn't in here, and Talk didn't dictate meanwhile. It uses the same speech helper.
- On a Mac with less than 16 GB, the Notes wait until the Call is over. That wasn't measured.
