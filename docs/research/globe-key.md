# The key to talk

Found on 31 December 2026, on macOS 27.3 with a built-in keyboard. The code is `crates/steno-mac/src/hold.rs`, and what macOS does with 🌐 is in `globe.rs`.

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

## Any other key

- **A modifier alone** works as 🌐 does. Its number says which side it is, and so do the flags of its event. While a key on the right is down, `keyState` [says no](https://github.com/ayangweb/BongoCat/blob/master/docs/technical-design.md) for it, as for 🌐, so only the flags tell.
- With ⌘, ⌥, ⌃ or ⇧, a click within the first second is another key too: ⌘ with a click opens a new tab. A second modifier also is, whether it came before or after.
- **🌐 with another key** is a normal shortcut for macOS, with a flag of its own (`kEventKeyModifierFnMask`). macOS has 🌐Q and 🌐F in its own list that way, and other apps register such shortcuts. The `global-hotkey` crate leaves that flag out, so Steno registers its shortcuts itself.
- **Caps Lock** can't be held. macOS tells about the press and never about the release, [also in an event tap](https://github.com/ayangweb/BongoCat/blob/master/docs/technical-design.md), and `keyState` gives whether the lock is on. Whoever turns Caps Lock into ⌃ or 🌐 in the settings of macOS can hold that.
- **Who has a combination:** `CopySymbolicHotKeys` lists those of macOS. For other apps, registering with `kEventHotKeyExclusive` fails. A menu item such as ⌘C is in neither, so Steno takes it when the owner chooses it.
- While Steno waits for a key, `PushSymbolicHotKeyMode` keeps macOS and other apps from acting on it. It needs the permission to control apps, and ends by itself when Steno is no longer in front.

## A mouse button

- Any app hears it without a permission, and so does the app in front, where it means Back.
- Only an event tap takes the click away, and that needs the permission to control apps. It asks for the presses and releases of extra buttons and nothing else, so moving, scrolling, left and right never wait for Steno.
- A tap that stays when the owner takes the permission away can [stop the mouse of the whole Mac](https://github.com/cjpais/Handy/issues/1281). So Steno looks once a second, and lets go of it then. It also turns the tap on again when macOS turned it off.
- With only some apps allowed (macOS 27.3), it isn't known whether the tap takes clicks in those. The dictation works either way.
