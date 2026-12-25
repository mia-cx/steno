# What GPUI Kit covers for Steno, and what it leaves to us

Checked 2026-12-25 by reading source. Nothing was built or run.
Versions read: GPUI Kit 1.1.0, GPUI 0.3.0, Anarlog at commit `2bc17ca`.

## Answer

Yes, GPUI Kit can carry Steno's interface. No gap calls for a web view.

- Ready: docks that split, stack as tabs and save their layout, plus Markdown display.
- Available as separate crates: a Markdown editor, a whiteboard and a PDF viewer. The last two target an older GPUI package and need porting.
- Steno writes: floating panes, the menu bar item, global shortcuts, and the overlay's macOS window settings.
- Biggest gap: selecting transcript text. In 1.1.0 the selection is lost when a selected row scrolls out of view, and a live transcript scrolls by itself.
- Main risk: GPUI underneath is still 0.x and changes often.

## The seven points

| # | Need | Verdict | What Steno writes | Existing code |
| --- | --- | --- | --- | --- |
| 1 | Docks | partly | Floating windows and saving them. Split, tabs and save are ready. | GPUI example, Sheprd |
| 2 | Live two-hour transcript with selection | partly | Selection that survives scrolling | Kit PR #5120, Anarlog |
| 3 | Markdown shown and edited | ready, with one extra crate | Wiring and theme | gpui-kit-markdown-editor |
| 4 | Whiteboard | partly | A port to GPUI 0.3.0 | gpui-whiteboard |
| 5 | PDF | partly | A port to GPUI 0.3.0 | gpui-pdf |
| 6 | Menu bar app and global shortcuts | build it | Tray item, shortcuts, event wiring | tray-icon, global-hotkey, Anarlog |
| 7 | Click-through overlay | build it | A small macOS layer over a GPUI pop-up window | JLiverTool, Script Kit, Anarlog |

Labels below: **[source]** read in source, **[claimed]** said by the project, **[inferred]** my conclusion.

## 1. Docks: partly

- The layout is a tree of splits and tab groups. A pane always lives in a tab group. [source: [dock/mod.rs](https://github.com/longbridge/gpui-kit/blob/v1.1.0/crates/base/src/dock/mod.rs)]
- Panes can be moved and split from code. [source: [move_panel, L599](https://github.com/longbridge/gpui-kit/blob/v1.1.0/crates/base/src/dock/dock_area.rs#L599), [split_at, L724](https://github.com/longbridge/gpui-kit/blob/v1.1.0/crates/base/src/dock/dock_area.rs#L724)]
- Dragging, drop targets and the drop preview are built in. [source: [drag.rs](https://github.com/longbridge/gpui-kit/blob/v1.1.0/crates/base/src/dock/drag.rs)]
- `dump` and `load` save and restore the whole layout. [source: [L988](https://github.com/longbridge/gpui-kit/blob/v1.1.0/crates/base/src/dock/dock_area.rs#L988), [L1069](https://github.com/longbridge/gpui-kit/blob/v1.1.0/crates/base/src/dock/dock_area.rs#L1069)]
- The dock example saves on every layout change and on quit. [source: [examples/dock](https://github.com/longbridge/gpui-kit/blob/v1.1.0/examples/dock/src/main.rs)]

**Gap: floating windows.** The placements are center, left, right and bottom. No dock code opens a window. [source: [state.rs](https://github.com/longbridge/gpui-kit/blob/v1.1.0/crates/base/src/dock/state.rs)]

Steno would write:
- "Move to new window" and "move back" for a pane. GPUI can move a live view between windows. [source: [move_entity_between_windows.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/examples/move_entity_between_windows.rs)]
- One dock area per floating window, and a file listing each window's position and layout. [inferred]
- Later, dragging a tab out of the window. [Sheprd](https://github.com/sheprd-labs/sheprd/blob/d7f46485180dd8da1e43c7b82044d10a33b3b61f/crates/sheprd-gpui/src/window/tab_float.rs) (Apache-2.0) draws a dragged tab in its own macOS window. [source]

A menu command is far less work than drag-out, so start there. [inferred]

## 2. Live transcript: partly

- `MessageScroller` is a list that only draws visible rows. It follows the end, holds position when the reader scrolls up, and re-measures a row that grows. [source: [message_scroller.rs](https://github.com/longbridge/gpui-kit/blob/v1.1.0/crates/component/src/message_scroller.rs#L63)]
- Two hours is likely one to two thousand turns. Row count should not be a problem for such a list. [inferred, not measured]
- Text can be selected across separate rows and copied. [source: [text-selection.md](https://github.com/longbridge/gpui-kit/blob/v1.1.0/website/base/text-selection.md)]

**Gap: selection dies on scroll.**
- [Issue #5115](https://github.com/longbridge/gpui-kit/issues/5115) (open): the selection clears when either end scrolls out of view. [claimed, with a sample program]
- [PR #5120](https://github.com/longbridge/gpui-kit/pull/5120) (open) keeps it. A review found it can copy text that was never highlighted. [claimed]
- That PR says a list following its end still clears the selection. That is Steno's live case. [claimed]

**Smaller bug.** [Issue #4883](https://github.com/longbridge/gpui-kit/issues/4883) (open): scrolling up can jump over rows whose text is parsed late. It affects Markdown over 4 KB in one row. Transcript turns are short, so plain text rows should avoid it. [claimed, workaround inferred]

Options, simplest first:
1. Stop following the end while text is selected, and offer "copy turn" and "copy all". This does not fix long selections.
2. Keep the selection in Steno's own data as "turn and character", and draw the highlight per row. Copy then reads from the transcript, not the screen. This fixes it fully. [inferred]
3. Wait for #5120.

Anarlog does not use GPUI Kit here. It has its own [selectable text](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/apps/desktop/src/ui/selectable_text.rs) and an ordinary scroll area. I saw no list that skips hidden rows. [source: [transcript.rs, L2913](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/apps/desktop/src/editor/transcript.rs#L2913)]

## 3. Markdown: ready to show, extra crate to edit

- `TextView` shows Markdown with tables, lists, images, code and selection. [source: [text-view.md](https://github.com/longbridge/gpui-kit/blob/v1.1.0/website/base/text-view.md)]
- `push_str` appends text as it arrives, which suits live Notes and Artifacts. [source: [state.rs, L441](https://github.com/longbridge/gpui-kit/blob/v1.1.0/crates/base/src/text/state.rs#L441)]
- The Kit has a code editor that can edit Markdown as plain source. [source: [editor.md](https://github.com/longbridge/gpui-kit/blob/v1.1.0/website/component/editor.md)]
- The maintainers chose not to put a formatted Markdown editor in the Kit. They exposed an API for an outside one. [source: [PR #3566](https://github.com/longbridge/gpui-kit/pull/3566), [PR #3580](https://github.com/longbridge/gpui-kit/pull/3580)]

**Use:** [gpui-kit-markdown-editor](https://github.com/wabzqem/gpui-kit-markdown-editor) 0.7.0, Apache-2.0 on [crates.io](https://crates.io/crates/gpui-kit-markdown-editor). It depends on `gpui-kit = "1.0"`. [source] It covers tables, task lists, undo, input methods and Markdown copy and paste. [claimed]

**Second choice:** [Markraft](https://github.com/ahonn/markraft) (MIT) has an editor crate on GPUI 0.3.0 with a large accessibility file. It is not published as a crate, and the app needs a patched macOS GPUI package. [source: [Cargo.toml](https://github.com/ahonn/markraft/blob/c1273f919378475c5cc52d0c3f25f9367ffd967d/Cargo.toml)]

## 4. Whiteboard: partly

The Kit only has a [brush example](https://github.com/longbridge/gpui-kit/blob/v1.1.0/examples/brush/src/main.rs) for freehand strokes. [source]

**Use:** [gpui-whiteboard](https://github.com/packetThrower/gpui-whiteboard) 0.7.1, MIT.
- Shapes, text, freehand, images, and arrows that stay attached to shapes. Move, resize, rotate, group, undo. [claimed: README]
- The board is stored as JSON, so an agent can write a draft board. It exports SVG and PNG. [claimed: README; agent use inferred]

**Catch:** it depends on `gpui-pre` 0.3.16. GPUI Kit 1.1.0 uses `gpui` 0.3.0. Rust treats those as different types, so they cannot share a window as is. [source: [Cargo.toml](https://github.com/packetThrower/gpui-whiteboard/blob/e3931f4713fa7578f8125dfe57b808813277689d/Cargo.toml#L14); effect inferred]

Steno would fork it or send a change upstream that switches the dependency. The code changes needed are unknown until someone compiles it. Most of the crate is one 438 KB file, which makes a long-lived fork unpleasant. [source for size, rest inferred]

## 5. PDF: partly

The Kit has no PDF code. [source: searched the 1.1.0 tree]

**Use:** [gpui-pdf](https://github.com/packetThrower/gpui-pdf) 0.8.3, MIT.
- Written in Rust on the `hayro` renderer, with no native library. It only keeps pages near the view in memory. Search is optional. [claimed: README]
- It has the same catch: it depends on `gpui-pre`. [source: [Cargo.toml](https://github.com/packetThrower/gpui-pdf/blob/63f158c62bf6f90787deadc44a02e67cd329a377/Cargo.toml#L14)]

**Fallback on the Mac:** GPUI 0.3.0 can host a native macOS view, so Apple's PDFKit could sit in a pane. [source: [native_view.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/examples/native_view.rs); PDFKit use inferred] It would not carry over to Windows and Linux.

## 6. Menu bar app and shortcuts: build it

**Without a main window: GPUI supports it.**
- On macOS the app keeps running when the last window closes. [source: [QuitMode, app.rs L531](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app.rs#L531)]
- `ActivationPolicy::Accessory` hides the Dock icon but still allows windows. Its comment names "a menu bar utility" as the use. [source: [platform.rs, L162](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/platform.rs#L162)]

**Menu bar item: not in the Kit.** The maintainers closed the request as out of scope and recommend the `tray-icon` crate. [source: [issue #3843](https://github.com/longbridge/gpui-kit/issues/3843)]
- Anarlog uses `tray-icon` 0.27. [source: [Cargo.toml](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/apps/desktop/Cargo.toml), [tray.rs](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/apps/desktop/src/platform/tray.rs)]
- [gpui-tray](https://github.com/domenkozar/gpui-tray) (Apache-2.0) fits GPUI better, but its Kit support targets `gpui-pre` 0.3.4. [source: [Cargo.toml](https://github.com/domenkozar/gpui-tray/blob/44296d49569069213ecda39bd1d27f7038d29719/Cargo.toml)]

**Global shortcuts: in neither the Kit nor GPUI.** [source: searched both trees] Anarlog uses two routes:
- `global-hotkey` 0.8 for normal combinations. [source: [shortcuts.rs](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/apps/desktop/src/platform/shortcuts.rs#L12)]
- Its own [shortcut-macos](https://github.com/fastrepl/anarlog/tree/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/shortcut-macos) crate for Fn and right Command. It listens to system key events, and its error text points to the Accessibility or Input Monitoring permission. [source]

Tab needs the second route too, because it must catch the accept key only while a suggestion shows. [inferred] The crate is MIT and its key filter can swallow a key. [source: [tap.rs](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/shortcut-macos/src/tap.rs)]

## 7. Click-through overlay: build it

**What GPUI 0.3.0 gives on macOS.** A `PopUp` window is a panel that does not activate the app. It sits at pop-up level, on every Space and over full-screen apps. With `focus: false` it opens without taking the keyboard. [source: [window.rs L1078](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_macos/src/window.rs#L1078), [L1323](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_macos/src/window.rs#L1323), [L1383](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_macos/src/window.rs#L1383)]

**What is missing on macOS:**
- Click-through. `set_input_region` exists but is Wayland only in 0.3.0. GPUI's main branch adds X11, still not macOS. [source: [window.rs L3170](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L3170), [main](https://github.com/zed-industries/gpui/blob/cdd4e3f8a47e338e8a0f0142f8072668e9612cc6/crates/gpui/src/window.rs#L2841)]
- Moving a window after it opens. There is `resize`, but no "set position". Tab needs this, since the text cursor moves. [source: searched window.rs]
- A guarantee against focus. The panel says it can take the keyboard. [source: [L428](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_macos/src/window.rs#L428)]

**What Steno writes.** GPUI exposes the native window, so this is a few direct macOS calls: ignore mouse events, set the position, show without activating, drop the shadow. These projects do it over GPUI:

| Project | Licence | Shows |
| --- | --- | --- |
| [JLiverTool overlay.rs](https://github.com/powerlive-io/JLiverTool/blob/16ef3055e2c4fbc12beb5599a72746f61cc60c02/crates/jlivertool-ui/src/platform/overlay.rs) | MIT | Click-through on macOS, Wayland and X11. Closest match. |
| [Script Kit hud_manager](https://github.com/johnlindquist/script-kit-next/blob/018c75dc573a8e5294200fbfdb592cdd434e69ea/src/hud_manager/mod.rs#L939) | Apache-2.0 | Optional click-through, shown while the app is in the background |
| [Sheprd tab_float.rs](https://github.com/sheprd-labs/sheprd/blob/d7f46485180dd8da1e43c7b82044d10a33b3b61f/crates/sheprd-gpui/src/window/tab_float.rs) | Apache-2.0 | Click-through, and moving the window to follow a point |
| [Cap](https://github.com/CapSoftware/Cap/blob/main/apps/desktop-gpui/src/platform.rs) | AGPL-3.0 | Same idea. Read only, don't copy into an MIT or Apache app. |

**Anarlog's dictation bar** is the model for Talk's indicator:
- A transparent `PopUp` window with `focus: false`, placed at the bottom of the screen with the pointer. [source: [window.rs](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/apps/desktop/src/dictation/window.rs)]
- It sets `setBecomesKeyOnlyIfNeeded` so a click on the bar leaves focus in the other app. [source: same file]
- It has buttons, so it is not click-through. I found no click-through call in the repo. [source, by code search]

**overlay-kit** is a set of macOS helpers for native panels, not GPUI windows. The desktop app does not depend on it; only `crates/detect` does. Its [panel settings](https://github.com/fastrepl/anarlog/blob/2bc17ca8851694e0879d747eda5d7ae554a169f3/crates/overlay-kit/src/macos/panel.rs) are a good checklist. [source]

Finding the text cursor in another app is a separate job, through macOS Accessibility. No interface kit does that. [inferred]

## Versions, breakage, licences, screen readers

**Three GPUI packages:**

| Package | What it is | Latest |
| --- | --- | --- |
| `gpui` | Official, from Zed's team, in its own repo | 0.3.0, 2026-12-09 |
| `gpui-pre` | Snapshots of Zed's GPUI, about weekly. The Kit's default until 0.13. | 0.3.16, 2026-12-07 |
| `gpui-fast` | Longbridge's fork with speed work and fixes, kept close to official | 0.1.24, 2026-12-21 |

[source: crates.io pages for [gpui](https://crates.io/crates/gpui), [gpui-pre](https://crates.io/crates/gpui-pre), [gpui-fast](https://crates.io/crates/gpui-fast)]

GPUI Kit 1.1.0 pins `gpui = "=0.3.0"`. `gpui-fast` is an optional switch. The feature that selects official GPUI is still called `gpui-pre`, which is confusing. [source: [Cargo.toml](https://github.com/longbridge/gpui-kit/blob/v1.1.0/Cargo.toml#L63), [1.0.0 notes](https://github.com/longbridge/gpui-kit/releases/tag/v1.0.0)]

**How often it breaks:**
- 0.9, 0.10, 0.11, 0.12, 0.13 and 1.0 each had breaking changes. They came out within six weeks. [source: [releases](https://github.com/longbridge/gpui-kit/releases)]
- From 1.0 the Kit promises no breaking changes to its own API until 2.0. [claimed: [CONTRIBUTING](https://github.com/longbridge/gpui-kit/blob/v1.1.0/CONTRIBUTING.md#api-compatibility)]
- GPUI's own API is excluded and may change in any 1.x minor release. [claimed: same page]
- GPUI's main branch already holds over 50 notes for breaking changes after 0.3.0. [source: [release_notes/breaking](https://github.com/zed-industries/gpui/tree/cdd4e3f8a47e338e8a0f0142f8072668e9612cc6/release_notes/breaking)]

So pin exact versions, and keep window, overlay and drawing code behind Steno's platform boundary. Kit components should upgrade easily; our own GPUI code will not. [inferred]

Anarlog avoids this by pinning its own Zed fork. The fork is three commits ahead, all about rounded corners. [source: [compare](https://github.com/zed-industries/zed/compare/main...fastrepl:zed:8f2f1337a96cbe87af8ba3da9fb50b2c27308ce6)]

**Licences.** GPUI, GPUI Kit, `gpui-pre` and `gpui-fast` are Apache-2.0. The Kit's icons come from Lucide, which has its own licence file. [source: crates.io, [Kit README](https://github.com/longbridge/gpui-kit/blob/v1.1.0/README.md#license)]

**Screen readers.**
- GPUI connects to VoiceOver through AccessKit. [source: [window.rs L2607](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_macos/src/window.rs#L2607)] The Kit gives its controls roles and names. [claimed: [accessibility.md](https://github.com/longbridge/gpui-kit/blob/v1.1.0/website/docs/accessibility.md)]
- Known bug in 1.1.0 on official GPUI: controls in cached views vanish from VoiceOver after a redraw. It is fixed on GPUI's main branch and in `gpui-fast`. [claimed: [issue #4335](https://github.com/longbridge/gpui-kit/issues/4335)]
- Until then, don't cache views that hold controls while a screen reader is on. [claimed: same issue]
- The whiteboard and PDF crates turned up no accessibility code in a search. Treat both as unreadable by screen readers. [inferred]

## What a Mac prototype must prove

In this order. The first two could change the plan.

1. **Overlay.** A GPUI pop-up shows grey text at the cursor in TextEdit, a browser and a full-screen app. Typing never stops, clicks pass through, and it follows the cursor without lag.
2. **Selection.** A fake two-hour transcript of 2,000 turns grows live. Select across 50 turns, scroll away and back, and copy. The copied text is exact. Record memory and frame rate.
3. **Whiteboard and PDF port.** Switch both crates to `gpui` 0.3.0 and compile them in one app with GPUI Kit 1.1.0. Count the errors.
4. **Menu bar.** The app starts with no window or Dock icon. A tray click opens the Call window, and closing it leaves the app running. Holding Fn starts and stops Talk.
5. **Floating pane.** Move the transcript pane to its own window during a live update, move it back, quit, and restore both windows.
6. **VoiceOver.** Read the transcript, the dock tabs and the Notes editor.
