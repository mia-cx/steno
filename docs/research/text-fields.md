# Reading and typing into other apps from Rust on macOS

Checked 2026-12-25 by reading source and Apple's documentation. Nothing was built or run on a Mac.

## Answer

- Do it all in Rust, with the `objc2` crates that call Apple's own functions. No Swift part is needed.
- Talk should write straight into native fields, and paste into web pages, Electron apps and anything that refuses.
- Talk's default key should be a normal combination such as Option+Space. macOS reports press and release for it, apparently with no permission.
- Holding Fn or right Command needs a system-wide key listener, which needs far more access.
- The biggest problem is new. macOS 27.3 replaced the old Accessibility switch for apps like Steno with a frightening one.
- On 27.3 a person can allow Steno in chosen apps only. The usual way of sending Cmd+V is then dropped with no error.
- So Talk must always keep the text, check that it landed, and offer a copy.

## The five jobs

| Job | Recommended route | Needed by | Permission |
| --- | --- | --- | --- |
| 1. Find the focused field | Ask the system, then the front app. Wake Electron apps with `AXManualAccessibility`. | Tab, Talk | App control |
| 2. Read around the cursor | Selected range, then only the text near it | Tab | App control |
| 3. Insert text | Set the selected text. If refused or on a web page, paste and restore the clipboard. | Tab, Talk | App control |
| 4. Draw at the cursor | Ask for the cursor's rectangle, then move a click-through panel there | Tab | App control to locate it, none to draw |
| 5. Key that works while held | `global-hotkey` for combinations. An event tap for Fn or right Command. | Talk | None seen for combinations. Full app control for the tap. |

"App control" is one permission with three names, listed under Permissions.

Labels below: **[source]** read in source, **[documented]** in a maker's documentation, **[reported]** said by users or a pull request, **[inferred]** my conclusion.

## Permissions

| macOS | Name in Privacy & Security |
| --- | --- |
| 26 and older | Accessibility |
| 27.0 to 27.2 | Device Control and Data Access |
| 27.3 and later | System & App Protection Override |

[source: [Anarlog permissions.rs](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/apps/desktop/src/platform/permissions.rs#L292)]

What changed in 27.3:
- The "Accessibility" list is now for assistive tools. Those can request a special entitlement. Permissions granted earlier stay. [documented: [27.3 release notes](https://developer.apple.com/documentation/macos-release-notes/macos-27_3-release-notes)]
- A person can allow everything, or choose apps. Each chosen app is set to "Ask First" or "At Any Time". [documented: [Apple Support](https://support.apple.com/en-us/149699)]
- Allowing everything warns that the app can "capture every keystroke". [documented: same page]
- Apple tells developers to cope with access to only some apps. [documented: release notes]
- Handy's setup got stuck on 27.3, because its "Allow" button did nothing. [reported: [#2727](https://github.com/cjpais/Handy/issues/2727), [#2546](https://github.com/cjpais/Handy/issues/2546)]

What "chosen apps" breaks, from one tester's log in [Handy PR #2747](https://github.com/cjpais/Handy/pull/2747) (open, on 27.3):
- Keys posted at the lowest level (the HID tap) are dropped. Handy still logs success. [reported]
- Keys posted to the session tap, or to the app's process, arrive in the chosen apps. [reported]
- With "Ask First", the first paste is lost while macOS shows its question. [reported]
- Handy's event-tap shortcut never fires. [reported]

A second tester confirmed the paste result in TextEdit. [reported: [PR #2559](https://github.com/cjpais/Handy/pull/2559)]

StenoTab, Anarlog and `enigo` 0.6 all post at the HID tap. [source: [StenoTab](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/GlobalInputMonitor.swift#L91), [Anarlog](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/dictation-ui-macos/swift-lib/src/TextInsertion.swift#L446), [enigo](https://github.com/enigo-rs/enigo/blob/24beca2abfd89e2b2b291db90248e1a17e6f84c1/src/macos/macos_impl.rs#L294)]

Other permissions:
- **Microphone:** Talk needs it. Handy declares it. [source: [Info.plist](https://github.com/cjpais/Handy/blob/cbde284ecdd9c157a9fea81ee7459b4967f9d840/src-tauri/Info.plist)]
- **Input Monitoring:** needed for a tap that only listens. A tap that can block keys needs app control instead. [documented: [WWDC 2019](https://developer.apple.com/videos/play/wwdc2019/701/)]
- **Clipboard:** Apple documents that reading the general clipboard from code asks the person first, unless they started a paste. [documented: [AccessBehavior](https://developer.apple.com/documentation/appkit/nspasteboard/accessbehavior-swift.enum/default)] macOS 27.2 removed the developer preview switch for this. [documented: [27.2 release notes](https://developer.apple.com/documentation/macos-release-notes/macos-27_2-release-notes)] I could not confirm whether the question now appears for everyone. Saving the old clipboard is such a read, so this matters.

**Suggested setup [inferred]:** ask for the microphone first. Let Talk work at once by copying its text. Then offer automatic insertion, name the right pane for the macOS version, and accept "chosen apps".

## 1. Find the focused field

StenoTab's order, which works today:
1. Ask the system for the focused element. If that fails, ask the front app. [source: [AccessibilityReader L66](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/AccessibilityReader.swift#L66)]
2. In known web-based apps, search up to 600 elements for the focused text field, and remember it. [source: [L170](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/AccessibilityReader.swift#L170)]

Change one thing. StenoTab wakes web-based apps with `AXEnhancedUserInterface`. Use `AXManualAccessibility`:
- Electron documents it for this purpose. [documented: [Electron](https://github.com/electron/electron/blob/main/docs/tutorial/accessibility.md)]
- Anarlog avoids the older one because it "moves and animates windows". [source: [commit 98e033c](https://github.com/fastrepl/anarlog/commit/98e033c3eb)]
- Chrome's own app code handles only the older one, after a two-second wait. [source: [Chromium](https://github.com/chromium/chromium/blob/e6a4439fb63574c9a44703d3cacfbf198ab0883d/chrome/browser/chrome_browser_application_mac.mm#L374)] So Chrome needs its own test.

Also copy from Anarlog:
- Set a timeout on every call, so a frozen app cannot freeze Steno. [source: [TextInsertion L52](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/dictation-ui-macos/swift-lib/src/TextInsertion.swift#L52)]
- Capture the field when Talk starts. Check that it still has focus just before inserting. [source: [L355](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/dictation-ui-macos/swift-lib/src/TextInsertion.swift#L355)]

## 2. Read around the cursor

- StenoTab reads the whole field, then splits it at the cursor. Positions count UTF-16 units, not Rust bytes. [source: [L91](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/AccessibilityReader.swift#L91)]
- Anarlog reads only a window around the cursor when a field is over 200,000 units. Use that. [source: [TextInsertion L173](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/dictation-ui-macos/swift-lib/src/TextInsertion.swift#L173)]
- StenoTab also keeps its own copy of the text from key presses, and corrects it every 0.4 seconds. [source: [CompletionCoordinator L162](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/CompletionCoordinator.swift#L162)]
- That copy needs the event tap, so on 27.3 it likely needs full access. Change notices from `AXObserver` might work with chosen apps. [inferred]

## 3. Insert text

| Project | Method | Weak spot |
| --- | --- | --- |
| StenoTab | One fake key press carrying all the text | `enigo` notes that macOS cuts these at 20 characters. StenoTab does not split. |
| Handy | Clipboard and Cmd+V by default. Typing in 20-character pieces is optional. | Fixed 60 ms wait before restoring |
| Anarlog | Set the selected text. If refused, Cmd+V. | HID tap, so chosen apps fail |

[source: [StenoTab](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/GlobalInputMonitor.swift#L72), [Handy defaults](https://github.com/cjpais/Handy/blob/cbde284ecdd9c157a9fea81ee7459b4967f9d840/src-tauri/src/settings.rs#L675), [enigo](https://github.com/enigo-rs/enigo/blob/24beca2abfd89e2b2b291db90248e1a17e6f84c1/src/macos/macos_impl.rs#L315), [Anarlog](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/dictation-ui-macos/swift-lib/src/TextInsertion.swift#L363)]

Recommended order for Talk:
1. Stop if it is a password field or focus has moved. Keep the text.
2. In a native field, set `kAXSelectedText`. This leaves the clipboard alone.
3. Inside a web page (`AXWebArea`), skip step 2. Chromium editors accept that write and then change nothing. [source: [commit 98e033c](https://github.com/fastrepl/anarlog/commit/98e033c3eb)]
4. Otherwise paste. Post Cmd+V to the session tap when access is limited to chosen apps.
5. If nothing read the clipboard, say so and offer "Copy last dictation".

Find the V key from the current keyboard layout, or paste breaks on Dvorak. Handy does this in Rust. [source: [input.rs L77](https://github.com/cjpais/Handy/blob/cbde284ecdd9c157a9fea81ee7459b4967f9d840/src-tauri/src/input.rs#L77)]

### Putting the clipboard back

- Restoring after a fixed wait is a race. Slow apps paste the old clipboard. [reported: [#502](https://github.com/cjpais/Handy/issues/502)]
- Better: offer the text as a promise. macOS calls back when an app reads it. Restore after that. Handy has this in Rust as an opt-in beta, and Anarlog in Swift. [source: [Handy paste_tx](https://github.com/cjpais/Handy/blob/cbde284ecdd9c157a9fea81ee7459b4967f9d840/src-tauri/src/paste_tx/macos.rs), [Anarlog L395](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/dictation-ui-macos/swift-lib/src/TextInsertion.swift#L395)]
- A clipboard manager may be the first reader, so wait about a second after the read. Anarlog waits 1 second. Handy waits 0.2 and [plans 1](https://github.com/cjpais/Handy/pull/2514). [source]
- Restore only if nobody copied something new. Compare `changeCount`. [source: both]
- Save every item and format. Handy saves only plain text or an image, so it loses formatting and files. Anarlog saves everything. [source: [ClipboardSnapshot](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/dictation-ui-macos/swift-lib/src/ClipboardSnapshot.swift)]
- Mark the text as temporary for clipboard managers, and keep it off other devices with `currentHostOnly`. [source: [Anarlog L411](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/dictation-ui-macos/swift-lib/src/TextInsertion.swift#L411)]

### Where insertion fails

| Place | What happens | Plan |
| --- | --- | --- |
| Web pages, Electron | Direct write is accepted but ignored [source] | Paste |
| Terminals | Fake typing repeated text in Codex and Claude Code. Paste worked. [reported: [#692](https://github.com/cjpais/Handy/issues/692)] | Paste |
| Claude Duet | Cmd+V sent, but the clipboard is never read [reported: [#2677](https://github.com/cjpais/Handy/issues/2677)] | Try direct write, else offer a copy |
| Citrix and remote desktops | Fake typing drops characters [reported: [#2609](https://github.com/cjpais/Handy/issues/2609)] | Paste, or real key codes later |
| Password fields | Refuse on purpose | Never insert, never store |

### Password fields

- StenoTab and Anarlog refuse password fields. StenoTab checks role, subrole and `AXProtectedContent`. Anarlog checks the subrole. [source: [StenoTab L82](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/AccessibilityReader.swift#L82), [Anarlog L101](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/dictation-ui-macos/swift-lib/src/TextInsertion.swift#L101)] Handy has no field check that I found. [source, by search]
- While any app has secure input on, no event tap gets key presses, even if that app is in the background. [documented: [TN2150](https://developer.apple.com/library/archive/technotes/tn2150/_index.html)]
- Terminal's "Secure Keyboard Entry" and a stuck login window can leave it on. [source: [Handy secure_input.rs](https://github.com/cjpais/Handy/blob/cbde284ecdd9c157a9fea81ee7459b4967f9d840/src-tauri/src/secure_input.rs#L1)]

## 4. Draw a suggestion at the cursor

macOS gives the cursor's rectangle through `AXBoundsForRange`. StenoTab already handles these quirks:
- Chromium sometimes returns a zero-height rectangle. It is rejected. [source: [tests](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Tests/CompletionCoreTests/OverlayGeometryTests.swift)]
- Some native editors report the cursor one line off. It is corrected from the previous character. [source: [OverlayGeometry L45](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/CompletionCore/OverlayGeometry.swift#L45)]
- If the rectangle is missing, it tries WebKit's text markers, then guesses from the field's frame. [source: [L413](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/AccessibilityReader.swift#L413)]
- Web editors often hide their font. Size is estimated from cursor height, then corrected from how far the cursor moves. [source: [EditorTypography](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/CompletionCore/EditorTypography.swift), [TypographyScaleEstimator](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/CompletionCore/TypographyScaleEstimator.swift)]
- After accepting a word, it retries nine times until the cursor has really moved. [source: [CompletionCoordinator L1341](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/CompletionCoordinator.swift#L1341)]
- Accessibility counts from the top left and AppKit from the bottom left, per screen. It converts. [source: [L460](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/AccessibilityReader.swift#L460)]

The panel is borderless, never takes focus, ignores the mouse, and shows on every Space and over full-screen apps. [source: [SuggestionOverlay L20](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/SuggestionOverlay.swift#L20)]

**Where GPUI must cooperate:** it has no click-through or "set position" on macOS, so Steno sets both on the native window. See [gpui-kit.md](gpui-kit.md), section 7. If a GPUI window lags or blurs, draw this one panel with `objc2-app-kit` and Core Text, as StenoTab does. [inferred]

## 5. A key that works while held

**Normal combinations: `global-hotkey` 0.11.**
- It uses Apple's older hotkey call and reports both press and release. [source: [macos/mod.rs](https://github.com/tauri-apps/global-hotkey/blob/07e56d400f51543a56e7ea24ffb3f5554d9dba0a/src/platform_impl/macos/mod.rs#L58)]
- A 27.3 tester found the shortcut worked without the override. [reported: [#2546](https://github.com/cjpais/Handy/issues/2546)]
- It still works during secure input. Handy uses this route as its fallback. [source: [secure_input.rs L13](https://github.com/cjpais/Handy/blob/cbde284ecdd9c157a9fea81ee7459b4967f9d840/src-tauri/src/secure_input.rs#L13)]
- Never re-register the key while it is held. The release is then lost and recording never stops. [reported: [#1999](https://github.com/cjpais/Handy/issues/1999)]

**Fn or right Command: an event tap.** Two MIT options:
- [`handy-keys`](https://github.com/handy-computer/handy-keys/blob/ac7ffc34a5b69a829634328e48dbde9aa127b593/src/platform/macos/listener.rs) 0.3.6: published, covers three systems, many edge cases fixed. Prefer this one.
- [`shortcut-macos`](https://github.com/fastrepl/anarlog/tree/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/shortcut-macos): small, not published. It cancels when another key follows quickly, so Cmd+C does not start Talk. Borrow that rule.

Tap lessons, all from source or reports:
- Turn the tap back on after macOS disables it. [source: [tap.rs L162](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/shortcut-macos/src/tap.rs#L162)]
- Turn it off when permission is withdrawn, or the whole Mac stops responding. [source: [handy-keys L255](https://github.com/handy-computer/handy-keys/blob/ac7ffc34a5b69a829634328e48dbde9aa127b593/src/platform/macos/listener.rs#L255)]
- Ignore Steno's own fake keys, or press and release can swap. [reported: [#2501](https://github.com/cjpais/Handy/issues/2501)]
- Listen only for the events needed. Handy once broke mouse back buttons. [reported: [#1758](https://github.com/cjpais/Handy/issues/1758)]
- Fn from most non-Apple keyboards never reaches the Mac. [documented: [Handy README](https://github.com/cjpais/Handy#fn-and-globe-key-shortcuts-macos)]

Tab's accept key could be a hotkey registered only while a suggestion shows. That may avoid the tap. [inferred]

## What StenoTab gives Tab

**Tested apps in its README:** Chrome, Arc, Discord, Slack, ChatGPT and Codex, plus native editors. The code's web list matches, with Discord's test versions. Safari, VS Code, Firefox and terminals are not on it, so the deep search is skipped there. [source: [L26](https://github.com/mia-cx/stenotab/blob/244dc98267ed2426112ca7098d4031ffcd7037c2/Sources/StenoTab/AccessibilityReader.swift#L26)] Replace the list with a check for `AXWebArea`, as Anarlog does. [inferred]

**Plain logic that moves to Rust easily, with its tests:**
- `ShadowTextBuffer`, `SuggestionAcceptance`, `SuggestionConsumption`, `TextElementPolicy`, `KeyboardShortcutPolicy`
- `TypographyScaleEstimator`, `EditorTypography`, `LeadingWhitespaceCompensation`
- `OverlayGeometry` and `CaretReanchorPolicy`, once Apple's rectangle types are replaced

Swift counts whole visible characters. Rust needs `unicode-segmentation` to match when deleting an emoji. [inferred]

**Rewritten against `objc2`:** `AccessibilityReader`, `GlobalInputMonitor`, `SuggestionOverlay`.

StenoTab has no license file, says its README. Its owner should add one or confirm reuse before code moves.

## Rust crates or a small Swift part

| | Rust with `objc2` | Small Swift part |
| --- | --- | --- |
| Proof | Handy does promised paste, layout lookup and event taps in Rust | Anarlog does fields and paste in 552 lines of Swift |
| Build | Cargo only | Xcode tools and `swift-rs`, plus a text bridge between languages |
| Gain | One language, one set of types, shared tests | Shorter code, and StenoTab's reader could be reused |
| Cost | `unsafe` calls and manual types | Two toolchains, and errors passed as strings |

**Use Rust.** Every call needed is a plain C or Objective-C function. None is Swift-only. [inferred from the sources above]

| Need | Crate |
| --- | --- |
| Fields, reading, direct write | `objc2-application-services` 0.3.2. It has the needed [`AXUIElement` calls](https://docs.rs/objc2-application-services/0.3.2/objc2_application_services/struct.AXUIElement.html). |
| Sending keys | `objc2-core-graphics` 0.3.2 |
| Clipboard, front app, panel | `objc2-app-kit` 0.3.2 |
| Shortcuts | `global-hotkey` 0.11, and `handy-keys` 0.3.6 if Fn is wanted |

Skip these:
- `enigo`: always posts at the HID tap, which fails with chosen apps.
- `arboard`: a general clipboard crate. Steno needs promises and full snapshots. [inferred]
- `axuielement` 0.11: seven months old, and it contains a Swift bridge anyway. [documented: [README](https://github.com/doom-fish/axuielement-rs)]
- `accessibility` 0.2: last released March 2025. [source: [crates.io](https://crates.io/crates/accessibility)]

Put all of it behind one boundary: capture field, read, insert, cursor rectangle, hold key. Accessibility calls can block, so run them off GPUI's main thread. Clipboard promises and keyboard layout lookups need the main thread. [source for the last two: Handy; rest inferred]

## Windows and Linux

| Job | Windows | Linux |
| --- | --- | --- |
| Find and read | UI Automation | AT-SPI, only if the app supports it |
| Insert | `SendInput` with Unicode, or paste | AT-SPI insert, or paste with helper tools |
| Overlay | Click-through topmost window | X11 works. Wayland depends on the desktop. |
| Hold key | Keyboard hook, or hotkey plus a release check | X11 grab, or the GlobalShortcuts portal, which reports press and release |

- Windows blocks typing into apps run as administrator, and does not say so. [documented: [SendInput](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-sendinput)]
- The portal has `Activated` and `Deactivated` signals. [source: [portal file](https://github.com/flatpak/xdg-desktop-portal/blob/main/data/org.freedesktop.portal.GlobalShortcuts.xml)]
- Anarlog has working Rust for both: [windows.rs](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/apps/desktop/src/dictation/insertion/windows.rs), [linux.rs](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/apps/desktop/src/dictation/insertion/linux.rs). It refuses Qt fields on Linux. [source]
- Handy tries up to five Linux typing tools, by desktop. [source: [clipboard.rs L208](https://github.com/cjpais/Handy/blob/cbde284ecdd9c157a9fea81ee7459b4967f9d840/src-tauri/src/clipboard.rs#L208)] Expect Wayland to be the hardest target. [inferred]
- Overlay and Windows key rows are inferred.

## What must be tested on the Mac

Use a signed build on macOS 27.3. The first three could change the plan.

1. **Chosen apps.** Allow only TextEdit and Chrome. Check finding the field, direct write, Cmd+V to the session tap, and an app that is not allowed.
2. **Hold key with no permission.** Hold Option+Space for ten seconds in several apps, and again with Terminal's Secure Keyboard Entry on.
3. **Clipboard question.** Does saving the old clipboard make macOS ask? If so, use direct write more, and make restoring optional.
4. **Insertion in real apps.** TextEdit, Notes, Mail, Safari, Chrome, Slack, Discord, VS Code, Terminal, Ghostty, Claude. Use three lines of Dutch and English with an emoji. Record which route worked.
5. **Clipboard return.** Copy formatted text, an image and a file in turn. Dictate, then paste each one back.
6. **Fn with less access.** Does a listen-only tap with Input Monitoring see Fn? It cannot stop the emoji picker from opening.
7. **Tab without a tap.** Do `AXObserver` notices arrive fast enough, and can Tab be a temporary hotkey?
8. **Overlay.** Cursor position on two screens with different scaling, and in Chrome and Slack.

## Not confirmed

- An Apple forum thread about event taps in 27.3 sits behind a human check, so I did not read it: [thread 857997](https://developer.apple.com/forums/thread/857997).
- The 27.3 behaviour comes from a few testers and two open pull requests, not from Apple's documentation.
