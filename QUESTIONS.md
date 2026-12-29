# Open questions

Answer by number. "Yes to all" accepts every pick.

## Models

**19. Which speech model does Steno use by default?**
One model for both dictation and live Calls means one download and one thing in memory. Nemotron Labs Unified (0.74 GB) does both, in Dutch and English, and gets about 8 in 100 Dutch words wrong. Cohere Nano (0.53 GB) gets about 5 wrong, but can't transcribe live and takes no word list.
Pick: Nemotron, unless Nano clearly wins on Mia's own voice.

**24. Does Steno pick the best model that fits each Mac?**
The other choice is the 8 GB model for everyone, with larger ones picked by hand.
Pick: yes. An 8 GB Air gets the small one and a larger Mac gets a better one.

**25. Which speech model do really limited machines get?**
Whistle is only 17 MB, but in our test it got 30 in 100 Dutch words wrong and 14 in 100 English ones. Cohere Nano gets about 5 and 4 wrong in its 528 MB version. Its 335 MB version is as good in English, but nobody has published Dutch for it.
Pick: the 335 MB Cohere Nano as the small default, once a Dutch test confirms it. Whistle becomes an optional download, labelled as less accurate, if adding its separate engine turns out to be easy.

## Dictation

**20. How long does Steno keep dictations?**
Mia wants longer than 30 days.
Pick: text for 90 days, audio for 7 days, both adjustable.

**21. How do the three word lists work?**
The dictionary holds names and terms Steno should recognise. Corrections fix a word it keeps getting wrong. Text replacements turn a short phrase into a longer text.
Pick: Call and Tab also use the dictionary and corrections. Text replacements stay in dictation. Steno asks before it saves a correction it noticed.

## Privacy

**22. What gets hidden before text goes to a cloud model?**
Pick: passwords, API keys, bank details and ID numbers. Names stay, because notes are useless without them.

**23. Does Steno remind you to tell people that you're recording?**
Pick: yes, when a Call starts, with a sentence to paste into the chat and a switch to turn the reminder off.

## Order

**26. When does the iPhone app get built?**
The build order is Talk, then Call, then Tab. The iPhone app needs only what Talk has.
Pick: right after Talk.
