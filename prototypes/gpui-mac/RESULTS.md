# Results: GPUI on the Mac

Measured on 2026-12-25 on an Apple M4 with 16 GB, macOS 27.3, `gpui` 0.3.0 and `gpui-kit` 1.1.0, release build.

| Check | Result |
| --- | --- |
| 1. Overlay | **Needs Mia.** It works over the test app's own field. TextEdit, a browser and full-screen apps are unproven. |
| 2. Transcript selection | **Passes.** How smooth it feels is left for Mia. |
| 3. Whiteboard and PDF | **Passes**, with no code changes. |
| 4. Menu bar | **Passes.** A real click on the icon is left for Mia. |

Nothing found so far reopens the choice of GPUI. Check 1 still could.

**The screen was locked during the runs of 2026-12-25.** macOS then reports all windows as hidden, GPUI stops drawing, and no app can take focus. The tests asked GPUI for frames the way AppKit does, so layout, text and drawing ran for real. The display's own timing did not. `check.sh` repeats checks 1 and 2 on an unlocked screen, and Mia ran it on 2026-12-28. Those numbers are marked "unlocked" below.

## 1. Overlay

Measured, against a separate test app with its own text field, over 240 typed pieces of text with line breaks and one window move:

- The overlay reached the right position every time. Lag was 9.4 ms (median), 13.7 ms (95th percentile) and 28.3 ms (worst). This runs from sending the cursor position to macOS reporting the window there. It leaves out finding the cursor and the screen's refresh.
- Unlocked, the lag was 15.8 ms (median), 18.2 ms (95th percentile) and 22.5 ms (worst).
- Unlocked, typing kept its focus in all 240 steps. The grey text never blocked a click.
- The background is transparent: 17,083 of 18,480 pixels are fully clear ([capture](captures/overlay.png)).
- macOS reports that the window ignores the mouse.

Built, not proven:

- TextEdit, Helium and full-screen apps. The app has no permission yet.

**Trap:** Mia saw the grey text one line too high. When asked where an empty range is, macOS's own text fields (`NSTextView`, which TextEdit uses) answer exactly one line too high. For a real character they answer correctly. Steno now asks for both and corrects the line. The first line, line ends, line starts and empty lines are right in both of Apple's text engines, 18 of 18 cases. An empty field has no character to compare with, so the grey text stays hidden there. Talk and Tab both need this correction.

Read in source: GPUI's pop-up window does not activate its app, but it says it can take the keyboard. The prototype opens it without focus and lets the mouse pass through. No separate AppKit panel was needed so far.

## 2. Transcript selection

2,000 turns, growing by 20 words a second, with accents and emoji. The selection is kept as turn and byte.

- A drag over 52 turns started and ended at the exact characters.
- After scrolling to the start, the end and back, the highlight was redrawn exactly.
- The copy matched: 7,985 characters, while 16 new turns arrived.
- The copy also matched when the selection ended inside the turn still being written.
- The final version passed 12 of 12 repeated runs.

The mouse and scroll events were sent inside the app. The copy went through a private pasteboard, so the real Cmd+C is left for Mia.

| | Median | 99th percentile | Worst |
| --- | --- | --- | --- |
| Draw time, following the end | 0.9 ms | 2.0 ms | 2.1 ms |
| Draw time, dragging the selection | 1.3 ms | 2.5 ms | 2.5 ms |
| Draw time, fast scroll to the start | 2.9 ms | 4.2 ms | 4.6 ms |
| Draw time, fast scroll to the end | 4.2 ms | 5.9 ms | 5.9 ms |

A 60 Hz screen allows 16.7 ms per frame. Draw time is GPUI's layout and scene building, without the graphics chip's work or the wait for the screen.

Memory: 14 MB before the window, 95 MB with 2,000 turns, 96 MB at the end.

**Trap:** the first version crashed in 3 of 4 repeated runs. GPUI panics when code asks a text row for a position before that row is painted, and a list also measures rows it does not paint. The fix is to look up positions only in rows painted in the last frame.

## 3. Whiteboard and PDF

- **Changes:** 3 dependency lines, 0 lines of code. `gpui-whiteboard` 0.7.1 needed two lines and `gpui-pdf` 0.8.3 one, each from `gpui-pre` to `gpui` 0.3.0.
- **Their own tests:** all 137 pass on `gpui` 0.3.0.
- **Together:** both draw in one window with a GPUI Kit button ([capture](captures/whiteboard-and-pdf.png)). Going to page 3 of the PDF works. The window uses 104 MB.
- **Agent use:** a board written as plain JSON shows up. A mistake in that JSON gives an empty board and only a log warning, so Steno has to check it first.

Drawing on the whiteboard by hand was not tested. Both crates follow `gpui-pre`, so a later version may need more changes.

## 4. Menu bar

- The app starts with a menu bar item, no window and no Dock icon. It uses 39 MB after opening and closing two windows.
- The menu's own action opens the transcript. Closing the window leaves the app running. Both worked twice in a row.
- GPUI's setting for this is called "headless", but windows still open.

## Checklist for Mia

On the branch `prototype/talk-typing`, [TYPING.md](TYPING.md) replaces steps 2 and 3. Steps 4 and 5 need the branch `prototype/gpui-mac`, because the menu no longer opens the transcript here.

1. Unlock the Mac, run `/Volumes/Daedalus/mia-cx/steno/prototypes/gpui-mac/check.sh` in a terminal, and keep your hands off for about a minute. Three short lines then appear in the menu bar.
2. Click the three lines and choose **Ask for permission**. Allow **Steno Prototype** in the settings that open. On macOS 27.3 the list should be called "System & App Protection Override".
3. Choose **Turn overlay on or off**. Type in TextEdit, then in Helium, then in a full-screen app. Grey text should follow your cursor, typing should never stop, and a click on the grey text should land in the app below.
4. Choose **Open transcript**. Drag over many turns, scroll away and back, press Cmd+C and paste into TextEdit. The text should match and scrolling should feel smooth.
5. Close the transcript. The three lines should stay. Choose **Quit Steno Prototype** when done.

`check.sh` saves its numbers in `visible-results.txt`. The app logs which method found the cursor in `/tmp/steno-prototype.log`, never what you type.
