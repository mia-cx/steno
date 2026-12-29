# Typing into other apps on macOS 27.3

The test app for [issue 20](https://github.com/mia-cx/steno/issues/20), plus the grey text left over from [issue 19](https://github.com/mia-cx/steno/issues/19).

## Run it

```bash
open "/Volumes/Daedalus/mia-cx/steno/prototypes/gpui-mac/Steno Prototype.app"
```

`./run.sh` rebuilds it first. The window opens on **Setup**, which lists the steps for the permission. Every page says what to do and fills in by itself. The counts in the sidebar show what is left.

1. **Setup:** first hold Option+Space for ten seconds, without any permission. Then allow Steno in chosen apps and leave one app out. Then try the key with Terminal's Secure Keyboard Entry.
2. **App Settings:** hold and release Option+Space in each app, and mark the result right or wrong. Turn on completions to see the grey text. Try it once in a full-screen app.
3. **Clipboard:** copy formatted text, an image and a file in turn, and insert after each.
4. **Tab Key:** type in a few apps, then turn on the accept key and press Tab while grey text shows.
5. To compare, allow Steno in all apps and repeat what you want. Results stay apart for each permission.

Everything is saved in `results.json` next to the app. It holds app IDs, routes, timings and verdicts, never text, clipboard contents or window titles. Delete it to start over.

## Proven

`./test.sh` checks this in windows at the back, with private clipboards and no key presses. 55 of 55 passed on macOS 27.3 (26C60).

- **Direct write:** the sample lands at the cursor and replaces a selection, in both of Apple's text engines. A locked field falls back to pasting. macOS runs these questions inside the test app itself, so this does not prove crossing into another app.
- **Checking:** Steno reads the field again and finds the text, also when it was already there once.
- **Password field:** refused, and left unchanged.
- **Clipboard:** formatted text, an image, two files and an empty clipboard come back with the same items, formats and bytes. A second process confirmed that. If somebody copies something new meanwhile, that stays.
- **Promise:** macOS reports when another process reads the text. The old contents return a second later, or after three seconds when nobody reads.
- **V key:** the events read as Command+V on the current layout. They were never sent.
- **Change notices:** an app's own notices arrive for every change. The delay after a real key press is not measured.
- **No permission:** macOS refused the real app when it asked about the test app. The window gives that reason, keeps the text and offers Copy.
- **Hold key:** a shortcut registers without a permission. Real presses are not proven.
- **Cursor position:** still 18 of 18.
- **Menu:** every item shows the current state.

## Only Mia can prove

- That the permission steps work, and whether **Open Settings** makes macOS list Steno under Recently Requested.
- Whether macOS needs a restart after the permission. Steno restarts itself when a new process has the permission and the running one doesn't.
- Everything in real apps: finding the field, the direct write, Command+V at the session level, and an app that isn't allowed.
- Holding Option+Space, also with Secure Keyboard Entry.
- Whether macOS asks before Steno reads the clipboard. Steno guesses from the time it took, so a yes says "probably".
- Grey text in real apps and full screen, notice delays, and Tab as the accept key.

## Not done

- Slack, Chrome, VS Code and the Claude app are not installed on this Mac, so they have no row. They appear once installed.
- Steno can't check web pages by itself in `./test.sh`, because macOS doesn't answer questions about a web view from inside the same app.
- "Ask First" has no screen of its own. The first insertion probably fails while macOS asks.
- The window leaves out StenoTab's Models, Context & Privacy, Personalization and Prompt Lab, because nothing here works behind them.

## Found on the way

- `x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility` is the link to System & App Protection Override. `Privacy_AccessibilityApps` is the pane for assistive tools. Both are in the settings extension on this Mac.
- System Settings itself says **Always** and **Override System Protections**. Apple's support page says "At Any Time" and "Bypass System Protections".
- macOS 27.3 can answer whether Steno may control one app by its bundle ID (`kAXTrustedCheckOptionTargetBundleIdentifier`), or all apps with `*`. The idea comes from [Handy pull request 2559](https://github.com/cjpais/Handy/pull/2559).
- `CGEventSourceSecondsSinceLastEventType` tells how long ago a key was pressed, not which one. That measures notice delays without listening to keys. Whether it needs a permission shows on the Tab Key page.
- The menu library drops a single `&` from a title.

The V key lookup comes from [Handy](https://github.com/cjpais/Handy) (MIT). The paste order and clipboard rules follow Handy and [Anarlog](https://github.com/fastrepl/anarlog) (MIT). The window and menu copy StenoTab's.
