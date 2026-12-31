# Can Tab learn on the Mac?

Measured on 30 and 31 December 2026 on a MacBook Air M4 with 16 GB and no fan, with Qwen3 1.7B Base (Q4_K_M), mlx-lm 0.32.2 and llama.cpp. It answers [issue 25](https://github.com/mia-cx/steno/issues/25), except for waking up at night. No text of the owner was used.

## Answer

**It works, but don't build it yet.** Training runs on the Mac, and the result works in llama.cpp. Whether it helps depends on the writer:

- **From 5,000 texts on**, an Adapter saves 3 to 4 more keys in every 100 than everything Tab can do without one. That holds for a made-up chat style and for an old-fashioned Dutch author. For a modern English author it adds nothing.
- **With fewer texts** it is hit and miss. With 1,000, only the chat style clearly gains, and with 200 only the Dutch author, by 2 keys in 100 each.
- **It costs** half an hour for 5,000 long texts, 14 minutes for short messages, and 3.2 to 3.8 GB of memory. That is too tight to promise on an 8 GB Mac.

**One change without any training gives as much to the English author, and Tab works that way now.** Its word model is good at finishing a word that is half typed, and bad at guessing the next one. Since it does only the first, it saves 4.8 more keys in 100 in English, 1.6 in the chat style and 1.2 in Dutch.

## Does it help?

Steno's own prompt, examples, word model and cleaning wrote held-out texts letter by letter. "Keys saved" counts one press of Tab for each word that was right.

After 5,000 texts:

| Keys saved | Chat style | Dutch author | English author |
| --- | ---: | ---: | ---: |
| Examples, and the word model everywhere | 17.8% | 14.1% | 20.7% |
| Examples, and the word model for half-typed words only, first try | 18.9% | 13.9% | 24.1% |
| Adapter, and that word model, without examples | **22.7%** | **17.1%** | **23.9%** |
| Adapter against the line above it | +3.8 | +3.2 | -0.2 |
| Range of chance | +2.0 to +5.6 | +2.2 to +4.2 | -1.7 to +1.0 |

| Next word right | Chat style | Dutch author | English author |
| --- | ---: | ---: | ---: |
| Examples, and the word model everywhere | 19.3% | 9.6% | 21.7% |
| Examples, and the word model for half-typed words only, first try | 20.3% | 9.2% | 27.9% |
| Adapter, and that word model, without examples | **26.9%** | **14.0%** | **27.7%** |

From how many texts on? Keys saved with the Adapter, against the best way without one that knows the same number of texts:

| Texts | Chat style | Dutch author | English author |
| ---: | ---: | ---: | ---: |
| 200 | 16.0% against 15.3% | **13.5% against 11.7%** | 16.3% against 15.9% |
| 1,000 | **19.1% against 16.9%** | 15.2% against 14.3% | 21.6% against 20.8% |
| 5,000 | **22.7% against 18.9%** | **17.1% against 14.1%** | 23.9% against 24.1% |

- Bold means outside the range of chance: 95 of 100 fresh draws of the texts give a difference on the same side.
- For 200 texts both sides used the word model everywhere.
- On the first day, with nothing learned, Tab saves 12.3%, 9.4% and 16.4%.
- The 1,000 and 200 rows for the two authors rest on 24 texts each, about 700 and 950 words. The 5,000 rows rest on 48.

**The Adapter also answers sooner.** The middle wait for the first letters is about 40 ms, against 190 to 450 ms with examples from 5,000 texts in the prompt. The examples that fit best change while somebody types, so the model has to read them again. With the Adapter they can go: putting them back changed the keys saved by -0.5 to +1.0 in 100. Steno itself chooses its examples once for each field, so it doesn't have that wait.

**The examples hardly help.** Beyond the word model, they save 0.8 keys in 100 in English, 0.3 in Dutch and 2.1 in the chat style. That was with five of the latest texts and five about the same subject. [More of them help a little more](#what-helps-without-training).

## The word model on the final code

The same texts, with everything Tab has after 5,000 texts, once with the word model everywhere and once as it is now.

| | Chat style | Dutch author | English author |
| --- | ---: | ---: | ---: |
| Keys saved before | 17.8% | 14.1% | 20.7% |
| Keys saved now | **19.4%** | **15.3%** | **25.5%** |
| Range of chance | +0.5 to +2.7 | +0.5 to +1.8 | +3.7 to +6.0 |
| Next word right before | 19.3% | 9.6% | 21.7% |
| Next word right now | 20.3% | 9.5% | **28.7%** |

- **It does better than the first try** in the tables above. The likely reason: there, the word model still put a full stop or a comma behind the word that it finished, and a wrong one spoiled the word.
- The Adapter wasn't measured again. Its rows use the first try too, so they compare with the row above them and not with this table.
- **The first letters come from the text model more often now.** The word model had something to say 42 to 49% of the times that Tab looked for a suggestion, and now 29 to 31%. It answers at once. The text model takes about 68 ms after the last letter, the first time in a field too, measured through the whole Engine with made-up fields (`crates/steno/src/tab/real.rs`).
- Chinese, Japanese, Thai, Lao, Burmese and Khmer put no spaces between words. The word model took a whole sentence for one word there, and now leaves those to the text model.

## What helps without training

Measured on 31 December 2026 for [issue 109](https://github.com/mia-cx/steno/issues/109), on 100 held-out texts in the chat style and 24 of each author, with the same model. Each number is how many more keys in 100 are saved than by Tab before this change, with the range of chance.

| After | Description of the voice | Very certain phrases | Texts about the same subject | More examples when they are short |
| ---: | ---: | ---: | ---: | ---: |
| 50 texts | -0.2 (-0.7 to +0.3) | 0.0 | +0.5 (0.0 to +1.1) | **+0.9** (+0.3 to +1.4) |
| 200 texts | -0.1 (-0.5 to +0.3) | +0.1 (0.0 to +0.1) | +0.7 (+0.1 to +1.3) | **+0.8** (+0.2 to +1.3) |
| 1,000 texts | -0.3 (-0.7 to +0.1) | +0.1 (0.0 to +0.2) | +0.6 (+0.1 to +1.2) | **+0.7** (+0.1 to +1.1) |
| 5,000 texts | | | | +0.7 (-0.1 to +1.5) |
| In Tab now | no | yes | no | yes |

The last column is the final code, so it has the phrases too. After 5,000 texts it was only measured on half of the held-out texts. Per writer, over the first three rows: +1.5 in the chat style, +0.8 for the Dutch author and 0.0 for the English one.

- **The description of the voice** ("I often start casual writing in lowercase") saved no keys for anybody. Tab doesn't have it any more.
- **A phrase** counts when it came at least three times, and at least 70% of what ever followed its last two words is this next word. That happens seldom. It was right 11 of 11 times in the chat style, 13 of 26 in English and 1 of 7 in Dutch, and it only saved keys in the chat style, 0.2 in 100. Its habits are made up, so real phrases may do better or worse.
- **Texts about the same subject** came from Apple's sentence embeddings, as in StenoTab, chosen after three words and then every eight. Chosen again at every letter they helped more (+1.9 after 200 texts, without the English author), but the first letters then took 218 ms instead of 44. macOS has these embeddings for English and not for Dutch or German on this Mac, and 5,000 texts take one to two minutes. Choosing by shared words did as well as the embeddings, and ten of the latest texts instead of five did as well as both. So Tab only takes more of the latest.
- **How many examples:** five, and up to twenty when they are short, as long as all of them are no longer than 1,000 letters. With more room the model takes too long to read them when the cursor comes to another field.
- **Tab now starts to read as soon as the cursor comes to a field.** It waited 150 ms before. That pays for the extra examples: over three rounds, half of the first suggestions came within 500 ms before and 516 ms after when somebody typed at once, and 9 of 10 within 1.07 and 0.97 seconds. After a second of rest it was 67 ms both times, and every later letter took as long as before.

The ways that didn't make it are in `evaluate` at commit `9a98c7a`.

## What training costs

One Adapter: rank 8, all 28 layers, sequences of 512 tokens, 17 MB.

| Texts | Tokens | Time | Most memory, whole process |
| --- | ---: | ---: | ---: |
| 200 long ones, 3 passes | 11,000 | 6 to 7 min | 3.4 GB |
| 1,000 long ones, 1 pass | 54,000 | 7 to 10 min | 3.6 GB |
| 5,000 short messages, 2 passes | 60,000 | 14 min | 3.4 GB |
| 5,000 long ones, 1 pass | 260,000 | 30 to 34 min | 3.8 GB |

- **Speed:** 137 tokens a second when nothing else runs. The whole range was 110 to 175.
- **8 GB:** the [small-model research](https://github.com/mia-cx/steno/blob/research/small-models/docs/research/small-models/small-models.md) leaves about 3.6 GB for training there. With a smaller cache it took 2.95 GB in a short test, and was 12% slower. Nothing here ran on an 8 GB Mac.
- **Heat:** the whole Mac took up to 32 W, against about 15 W before. The hottest part of the chip reached 80 °C, and macOS never raised its heat level. Every stretch was at most ten minutes with ten minutes of rest, so half an hour without a break is untested.
- **Settings that matter:** all 28 layers learned more than the last 16 in the same time. At a rate of 2e-4 the model learns texts by heart from the second pass on, so that rate only goes with one pass.
- It can stop at any moment and go on later. The state is 105 MB.

## Does the Adapter do the same in llama.cpp?

Yes. At 100 places in Dutch texts, with the Adapter trained on 5,000 of them:

| MLX against llama.cpp | Without the Adapter | With it |
| --- | ---: | ---: |
| Same next piece of text | 95% | 95% |
| Difference in the odds of that piece | 0.007 | 0.007 |
| What the Adapter itself changes | | 0.130 |

With 32 bits in MLX the difference is 0.005 in both, so it comes from rounding.

**No second model is needed.** MLX can open the Q4_K_M file that Tab runs: the 4-bit numbers move over as they are, and the weights differ by 0.6%. That takes 12 seconds, and saves a download of 1 GB.

## A changed Adapter in a running server

A running server can't take one, also not in the pinned b13805. It answers "success" to another path, and then uses no Adapter at all. Two ways work, in both versions tested:

| | Until the new one answers | Extra memory meanwhile |
| --- | ---: | ---: |
| Start a second server beside it, then end the first | 0.8 s | 0.6 GB |
| Shared service: write the new path in its preset, and ask for `/models?reload=1` | 0.7 s | none |

Give every Adapter a new file name. With another file under the same name, the service keeps the old one.

## Two problems in Steno that this showed

1. **Tab's server could fill the memory. This is solved.** llama.cpp keeps up to 8 GB of earlier prompts by itself. With examples that change at every word, that pushed this Mac into swap. Steno now starts its server with `--cache-ram 0`.
2. **Homebrew's llama.cpp mixes up answers with and without an Adapter.** Version 10090 gave another next piece in 17% of cases, after it had seen the same texts without the Adapter. The pinned b13805 did so in none. Steno takes an installed `llama-server` first, so before Adapters ship it should refuse old versions or prefer its own.

## What I would build

1. **Done:** the word model finishes half-typed words only, and the server keeps no earlier prompts.
2. **Done in the app:** it chooses the examples once for each field, not at every word as in this test. So the long wait with examples isn't there.
3. **Later, if Tab feels too general after some months:** an Adapter from 1,000 texts on, as something to switch on, on Macs with 16 GB. Train one pass at night with the charger in, keep the new Adapter only if it beats the old one on the latest 100 texts, and swap servers.
4. **No training in the cloud for this.** Half an hour on an Air is short enough, and everything stays on the Mac.

## What this doesn't show

- **The owner's own writing.** Three writers are few, and they differ a lot. Before anything is built, repeat the test on text that the owner approves. It takes one evening.
- **The chat style is made up**, from loose sentences with fixed habits. Real messages come back to the same people and subjects, which helps examples and Adapters both.
- The examples were matched by shared words, because Steno has no embedding model yet. A real one may choose better.
- Real people don't take every right word. The numbers compare ways with each other. They don't predict how much typing goes away.
- The rule for half-typed words came up during this test, from the same texts. On 24 fresh English texts it held up, and the final code was measured on all of them.
- Every Adapter was trained once, with settings chosen on the chat style and on 1,000 Dutch texts.
- The chat Adapter for 1,000 texts comes from a run that broke off after 70 of 84 steps. It had been best at step 56.

## Measure again

`training-on-the-mac/repeat.sh <folder> <gguf>` puts all the steps in order, about eight hours of computing. Put it behind the lock that the other measurements use. I ran the steps one by one, in short rounds, and never this script as a whole. It also picks slightly other test texts, so expect small differences. The tables with the word model everywhere need the code from before that change (`bf70b37`), and the ones with examples need `6c12832`, because `e` stands for what Tab has now. The parts also work alone, and each says at the top how:

| Script | What it does |
| --- | --- |
| `texts.py` | Collects the three writers |
| `model.py` | Opens the GGUF in MLX |
| `train.py` | Trains, and writes the Adapter for llama.cpp |
| `cost.py`, `heat.m` | Time, memory and heat |
| `agree.py` | MLX against llama.cpp |
| `evaluate/` | Writes held-out texts with Steno's own Tab |
| `table.py`, `compare.py` | The tables, and one way against another |
| `swap.py` | A changed Adapter in a running server |

The writers are Cory Doctorow's [Pluralistic](https://pluralistic.net) (CC BY 4.0), Multatuli's [Woutertje Pieterse](https://www.gutenberg.org/ebooks/23796) (public domain), and sentences from [Tatoeba](https://tatoeba.org) (CC BY 2.0 FR) rewritten with fixed habits. Their texts aren't in this repo.
