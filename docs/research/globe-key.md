# 🌐 as the key to talk

Found on 31 December 2026, on macOS 27.3 with a built-in keyboard. The code is `crates/steno-mac/src/globe.rs`.

## Answer

**Steno hears 🌐 without any permission.** macOS tells every app when a modifier key goes down or up (`flagsChanged`), and 🌐 is key 63 there. A program without a single permission got that monitor here. It heard a real press of 🌐 two milliseconds after it happened. Another project [saw the same](https://github.com/zachlatta/freeflow/pull/384) with every permission off. An event tap can't do it: it needs a permission, and stays silent when the owner only [chose some apps](https://github.com/cjpais/Handy/issues/2747).

## 🌐 with another key

- Arrows, Home, End, Page Up, Page Down, Delete and the F keys say that Fn is down by themselves. So only key 63 counts, and never the Fn flag alone.
- No event says that another key went down, because that needs a permission. But anybody may ask how long ago a key went down, without which one. While 🌐 is down, Steno asks that every 20 ms. Otherwise nothing runs.
- Another key counts only in the first second after 🌐 went down. Later it is a bump, or somebody who turns the volume down, and the dictation goes on.
- Whether 🌐 is still down is only in the Fn flag. The question for key 63 (`CGEventSource.keyState`) said no while it was down.
- Only the keyboard itself counts there, so a text that Steno pastes meanwhile isn't another key.
- Keys for the volume, the brightness and the music come as an event of their own (`systemDefined`).
- The press that ends hands-free counts at its release. Before that it can still turn out to be 🌐 with an arrow.

## What macOS does with 🌐

- The setting is `AppleFnUsageType` of `com.apple.HIToolbox`: 0 is nothing, 1 the input source, 2 Emoji & Symbols, and 3 Dictation at two presses.
- Without a choice, it depends on the keyboard layouts and on the shortcut for Dictation. Only `TISGetFnUsageType` in Carbon knows the answer, and Apple doesn't document it. With two layouts it is the input source.
- Both answers together take less than a microsecond. Steno looks once a second and never writes the setting.
- An app can't stop what macOS does. So Setup asks the owner to choose Do Nothing.

## Not known yet

Whether macOS also does its own thing when 🌐 is held for long, and not only at a short press. Only a real finger can tell.
