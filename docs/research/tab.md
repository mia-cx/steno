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

## The text in the window

Measured on 1 January 2027 on the same Mac, for [issue 127](https://github.com/mia-cx/steno/issues/127). Tab reads the text around the field from a picture of its window. The 20 windows are made up, in English and Dutch: a message, a mail, an issue or an advertisement with its answer, older lines above it, and a sidebar. They are in [`tab-window/windows.json`](tab-window/windows.json).

**With 1,000 letters from around the field, Tab saves 38.6 keys in 100 there, and 13.1 without them.** It helped in all 20 windows. The range of chance is +20 to +32. That is Tab's own code: `evaluate windows` in [`training-on-the-mac`](training-on-the-mac). The answers repeat names and words from the window on purpose, so real writing will gain less, and nothing at all where nobody answers anything.

How much of the window, and which part? These rows come from a simpler script with the same prompt and model, but without the word model and the names, so they only compare with each other.

| What the model gets of the window | Keys saved | Next word right | Time to read it |
| --- | ---: | ---: | ---: |
| Nothing | 12.1% | 16.7% | |
| The nearest 500 letters | 35.2% | 36.0% | 0.4 s |
| **The nearest 1,000, as Tab has it** | **35.8%** | **37.2%** | **0.5 to 0.7 s** |
| The nearest 2,000 | 36.3% | 37.9% | 1.4 s |
| The nearest 4,000 | 37.1% | 38.7% | 2.7 s |
| The first 1,000 from the top | 13.4% | 17.7% | |
| The first 4,000 from the top, as StenoTab cut it | 13.2% | 16.7% | |
| The nearest 1,000, at the start of the prompt | 36.0% | 37.2% | |

- **Which text counts more than how much.** What stands right above the field is nearly all of the gain. Text beside the field, such as a list of conversations, comes last.
- **It stands right before the owner's text.** At the start of the prompt it helps as much, but then the model has to read everything again after each look.
- **The model reads it in a pause** of 0.7 seconds. While somebody types on, they get suggestions without it.
- **No suggestion gets slower.** Through the whole Engine, with a picture that takes half a second:

| From the last letter to the grey text | Without a window | With one |
| --- | ---: | ---: |
| The first, a second after the cursor came: 9 of 10 within | 76 ms | 79 ms |
| The first, typing at once: 9 of 10 within | 71 ms | 73 ms |
| The next ones: half within | 65 to 67 ms | 62 to 64 ms |
| The next ones: 9 of 10 within | 74 to 76 ms | 76 to 77 ms |
| The slowest of each field: 9 of 10 within | 98 to 102 ms | 102 to 104 ms |

- Who types on just while the model reads the new text waits for the rest of that, at most the time in the table above, and once for each look.
- **It looks again** at the first letter after three seconds of rest, when the last look is 30 seconds old, or when the field was sent. So the model reads for at most half a second in 30.

### Reading the picture

Apple's text recognition has a fast and an accurate way. Tab uses the fast one.

| | Fast | Accurate |
| --- | ---: | ---: |
| One window | 30 ms | 170 ms |
| The first one after a new version of Steno | 30 ms | 8 to 42 s |
| Words right on a Retina screen, 13 points | 98 to 99% | 100% |
| Worked, with 3 GB free on the disk | always | mostly not |

- The accurate way runs on the Neural Engine. macOS prepares it for every program and keeps the result in a cache. Here it often failed right after it had worked. The full disk is the likely reason, because macOS clears its caches then, but that isn't proven.
- The fast way knows English, German, French, Spanish, Italian and Portuguese, and reads Dutch well. When all of them are asked for, accents come out right in two of three words, instead of one of three. It can't read other alphabets, such as Greek, Russian or Japanese.
- Small, grey and white-on-dark text is read as well as black on white. On a screen without Retina it reads 82% at 13 points, and 97% when the picture is made twice as large, so Tab asks for that. At 11 points it is 69% there.
- Taking the picture itself wasn't measured, because no test takes one of a real window.

## Private browser windows

Read on 1 January 2027, for [issue 134](https://github.com/mia-cx/steno/issues/134), in the source of the browsers and in the files of the ones installed on this Mac. No browser was opened for it. **No browser has an attribute that says a window is private. Each one says it in the title that the window has for VoiceOver (`AXTitle`).** That title comes from the browser, after or around the title of the page, so a page can add words to it and can't take any away.

| Browser | What the title of a private window has | Where that is from |
| --- | --- | --- |
| Safari 27.3 | The page, then ", Private Browsing", in the language of Safari. In Thai it stands in front. | `-[BrowserWindow accessibilityTitle]` in Safari's own framework, and its texts in every language |
| Firefox, Zen | The page, the profile, then "— Private Browsing". Without a page: "Mozilla Firefox — Private Browsing". | `getWindowTitleForBrowser` in `Tabbrowser.sys.mjs`, the same in Zen 1.24, and `browser-main-private-*` in `firefox-l10n` |
| Chrome, Chromium, Helium | "The page - Google Chrome (Incognito)". An ordinary one: "The page - Google Chrome", and " - Mia" with more than one profile. | `AnnotateAccessibleWindowTitleForProfile` in `profile_view_utils.cc`, and all 81 translations |
| Brave | The same with "(Private)" | `generated_resources_override.grd` in `brave-core`, and all 81 translations |
| Edge | The same with "(InPrivate)", in every language | The texts of Edge 158. Its code isn't public. |
| Arc, Vivaldi | Not known. Arc isn't public, and Vivaldi writes its title in an interface of its own. | |

- **In doubt, Tab counts the window as a private one.** So it learns nothing and takes no picture in Arc and Vivaldi, and in a browser window without a title.
- In a browser made from Chromium a window only counts as ordinary with the name of the browser in the title. While a page asks something, such as a name or a password, the whole window has the title of that question, and "(Incognito)" is gone.
- A page that writes "Private Browsing" in its own title makes Tab careful in Safari and Firefox. Nothing else happens.
- Chrome in Russian writes the profile in brackets too. So with more than one profile Tab never learns there.
- Firefox that always browses privately, a choice in its settings, says so nowhere. Tab can't tell, and learns there. The same goes for browsers that aren't in the table, such as Opera, Orion and DuckDuckGo.
- A guest window of Chrome counts as private where the title says it in brackets after the name, which is every language except Mongolian.
- Whether each browser really gives these titles to another app was not seen in a real window.
