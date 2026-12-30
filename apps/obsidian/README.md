# Steno for Obsidian

Puts what you dictate in Steno into your notes, on the phone and the computer.

A Memo goes to the cursor, to the end of today's daily note, or into a new note. Steno decides which. Without a cursor it becomes a new note.

**Record a Memo** opens Steno from Obsidian, and the text comes back to the place where you started. It is a microphone in the ribbon and a command. On the phone, add the command to the toolbar above the keyboard to have it at hand.

## Install by hand

You need Obsidian 1.13 or newer, [Node](https://nodejs.org) and [pnpm](https://pnpm.io).

1. In this folder, run `pnpm install` and `pnpm build`.
2. In your vault, make the folder `.obsidian/plugins/steno` and copy `main.js` and `manifest.json` into it.
3. In Obsidian, open **Settings → Community plugins**, reload the list and turn on **Steno**.

For the phone, copy the same folder into the vault on the phone. On a Mac, Finder shows hidden folders such as `.obsidian` after Command+Shift+Period. Obsidian Sync brings the plugin along when **Installed community plugins** is on in its settings.

## Links

Steno opens this link to add a Memo. Every value is percent-encoded.

```
obsidian://steno?id=<id>&to=<cursor|daily|new>&text=<text>&x-success=<steno://…>
```

| Part | |
| --- | --- |
| `id` | Names the Memo. The same `id` again adds nothing. |
| `to` | `cursor`, `daily` or `new`. Anything else counts as `new`. |
| `text` | The Memo, as Markdown. |
| `x-success` | Optional. Opened once the text is saved, and again when the link is repeated. It has to start with `steno://`. |
| `vault` | Optional. The name of the vault, which Obsidian itself switches to. |

The plugin opens `steno://memo?id=<id>&to=cursor&key=<key>` to start a Memo. The key is random. The plugin makes it once for each vault and keeps it on this device, so Steno can tell the plugin from a website that opens the same kind of link. Steno asks once whether that key may start recordings. No other link has it.

The plugin remembers the note and the place for the last ten. Steno sends the Memo back with the same `id` and `to=cursor`, and the text goes to that place. A Memo with any other `id` goes to the cursor.

At the cursor, the plugin puts a space between the text and the words around it.

## Develop

`pnpm check` checks the types, builds, and runs the tests against a small fake of Obsidian's API.
