# Which text models can do what

Tried on 31 December 2026 and 1 January 2027, with Q4 files and the llama server that Steno uses (b13805). Each model got exactly what Steno asks: the same prompts, the same schema, the same checks of the answer. Models of a kind share a design and a way to write a chat, so the smallest one of each kind shows whether the kind works. When it failed at Notes, the next size got a try.

## Answer

- **Tab: every kind works.** All of them write plain text, without anything of their own format in it. Good Dutch begins at about 1.5 GB.
- **Notes: it depends on the kind, and nothing under 1.3 GB works.** Those models follow the form, and invent more than they find. The smallest that do work are Qwen3.5 2B (1.3 GB) and MiniCPM5 2B (1.6 GB).
- **Clean-up in Talk: only Apple's model.** It leaves 5 of 26 wrong words, and the small models leave 18 to 20. Gemma 4 E2B comes close with 6, and nobody timed it on a Mac yet.

`crates/steno/models.jsonl` offers a model only for the jobs that it can do.

## Notes

Two made-up conversations, one in English and one in Dutch, with ten things in them that belong in the Notes. A model stays when it finds clearly more than it makes up. `crates/steno-notes/tests/measure.rs` repeats this.

| Model | Right, of 10 | Made up | Wrong kind | Stays |
| --- | ---: | ---: | ---: | --- |
| Qwen3 4B 2507 | 10 | 0 | 0 | yes |
| Qwen3.5 4B | 10 | 0 | 1 | yes |
| Ministral 3 3B 2512 | 9 | 0 | 0 | yes |
| Gemma 4 E2B | 9 | 4 | 2 | yes |
| Granite 4.1 3B | 7 | 0 | 0 | yes |
| Apertus 8B 2509 | 7 | 2 | 2 | yes |
| Qwen3.5 2B | 6 | 0 | 0 | yes |
| Phi 4 Mini | 6 | 1 | 1 | yes |
| Gemma 3 4B | 6 | 2 | 0 | yes |
| Llama 3.1 8B | 6 | 2 | 1 | yes |
| MiniCPM5 2B | 4 | 1 | 2 | yes |
| Llama 3.2 3B | 5 | 5 | 2 | no |
| SmolLM3 3B | 5 | 7 | 3 | no |
| Granite 4.0 H Tiny | 5 | 8 | 0 | no |
| Granite 4.0 1B | 4 | 9 | 3 | no |
| Luciole 8B 1.1 | 3 | 5 | 7 | no |
| Llama 3.2 1B | 3 | 6 | 2 | no |
| LFM3 1.7B | 3 | 8 | 6 | no |
| Qwen3 1.7B | 2 | 2 | 0 | no |
| LFM2.5 1.2B | 2 | 4 | 5 | no |
| Gemma 3 1B | 2 | 6 | 1 | no |
| Granite 4.0 H 1B | 2 | 10 | 4 | no |
| Granite 4.0 350M | 2 | 14 | 2 | no |
| Qwen3.5 0.8B | 1 | 3 | 1 | no |
| Qwen3 0.6B | 1 | 4 | 0 | no |
| LFM2.5 350M | 0 | 7 | 0 | no |

Four more, outside the table:

- **Bielik 11B v3.2** stays. It only got the Dutch conversation, and found 2 of 5 things there and made nothing up.
- **LFM2.5 2.6B and 8B A1B** always think first, also when Steno asks them not to. That takes the whole answer.
- **EuroLLM** can't be held to a schema: llama.cpp refuses, because of its vocabulary.
- **Gemma 3 270M** got stuck in endless lists.

- "Made up" is anything that isn't on the list, so also something true that nobody would write down, such as where the soup is.
- The smallest ones copy the examples in the prompt as if somebody had said them.

## Tab

Eight half-written texts in English and Dutch, each stopped in the middle of a word and after it. `it_goes_on_with_a_text` in `crates/steno/src/tab/real.rs` repeats this. What a model writes is for a person to read, so there is no score.

- Tried: Apertus v1.1 1.5B, EuroLLM 1.7B, Gemma 3 270M and 1B, Gemma 4 E2B, Granite 4.0 350M and 1B, LFM2.5 350M, LFM3 1.7B, Llama 3.2 1B, MiniCPM5 1B, Ministral 3 3B, Mistral Nemo, Qwen3 0.6B, Qwen3.5 0.8B and SmolLM3 3B, all of them Base models. Granite 4.0 1B only got the first six.
- Below 1 GB the English is usable, and the Dutch often isn't.
- After the first letter of a word, small models sometimes begin a new sentence. Tab shows nothing then.
- LFM2.5 350M Base isn't offered: with the owner's own texts in the prompt, it once wrote a line of that prompt.

## Clean-up in Talk

24 dictated pieces in English and Dutch, with 26 wrong words: misheard ones, hesitations and words said twice. Seven pieces were right already. After the model come Talk's rules against rewriting. `crates/steno-mac/examples/clean.rs` repeats this.

| Model | Words still wrong | Half within | Where |
| --- | ---: | ---: | --- |
| Apple On-Device | 5 | 459 ms | this Mac |
| Gemma 4 E2B | 6 | 618 ms | Linux |
| Ministral 3 3B 2512 | 10 | 1,036 ms | Linux |
| Qwen3.5 2B | 11 | 705 ms | Linux |
| Gemma 3 1B | 18 | 1,013 ms | this Mac |
| Llama 3.2 1B | 18 | 1,137 ms | this Mac |
| LFM2.5 1.2B | 19 | 938 ms | this Mac |
| Qwen3.5 0.8B | 20 | 749 ms | this Mac |

- "This Mac" is a base M4 with 16 GB, and it was busy with builds while the small models ran. Linux is six cores of a computer without a graphics chip. So the times say little about each other.
- Talk waits 1.5 seconds. Counting what came later as not cleaned, Apple's model still leaves 5 and Gemma 4 E2B leaves 9.
- **Gemma 4 E2B is the one to try next**, for Macs without Apple Intelligence. It takes 3 GB of memory for as long as somebody may dictate. Whether it is fast enough has to be measured on a Mac.
- Ministral puts stars around the words that it changed.

## Not tried

- **Larger sizes.** They only share the kind of a model that ran. Their chat templates were read: each one either doesn't think, or stops when Steno asks. That goes for everything above 11 GB, and also for Gemma 4 12B, Phi 4, Qwen3.6 and Qwen3.8 27B.
- **GPT OSS 20B, Qwen3 30B A3B, Qwen3.5 35B A3B, Qwen3.6 35B A3B and Qwen4 35B A3B** are kinds of their own, and need more memory than was there. They aren't in the table.
- **Tiny Aya Global** isn't in the table, because its licence forbids commercial use.
- **The speed on a Mac**, except for Apple's model and the small ones for clean-up.

No file in the table asks for an account on Hugging Face. `scripts/model-files` refuses one that does.
