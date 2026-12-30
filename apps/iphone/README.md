# Steno for iPhone

Records Memos and in-person Calls, and turns them into text on the phone itself.

- **A Memo** is a thought that you speak. Steno cleans it and puts it in Obsidian, or gives it to Shortcuts, for Apple Notes and other apps.
- **A Call** is the people around the phone, with who said what. It goes on while the phone is locked.

Recording starts at once, also while the speech models still load. They need one download of 0.7 GB.

## Start a recording

- In the app, with **Record Memo** or **Record Call**.
- With the Action button: **Settings → Action Button → Shortcut**, and pick **Record Memo**. Press again to stop.
- From the Lock Screen or Control Center: add the **Record Memo** or **Record Call** control.
- From Obsidian, with the microphone of the [Steno plugin](../obsidian). Steno asks once whether Obsidian may do that, and the text comes back to the cursor. Settings takes the permission back.

## Put Memos in Apple Notes

1. In Steno's settings, choose **Apple Notes or another app**.
2. In Shortcuts, make a shortcut with **Record Memo and Get Text**, then **If** *Text* **has any value**, and in it **Append to Note**.
3. Give that shortcut to the Action button. The first press starts the Memo, and the second one stops it and adds the text.

## How it fits together

| Part | Does |
| --- | --- |
| [`crates/steno-phone`](../../crates/steno-phone) | The bridge to the shared Rust crates. It decides what the models hear, what the words become, and what is stored. |
| `Core/Sources/StenoKit` | Records, asks the models, cleans and delivers, with the system behind small protocols. |
| `Core/Sources/Speech` | The speech models on the Neural Engine, and Apple's own model for clean-up. |
| `Core/Sources/Screens` | The interface. |
| `App`, `Widgets`, `Shared` | What only iOS has: the microphone, the Keychain, App Intents, the Live Activity and controls. |

The microphone only writes to the encrypted store, and the models only read from it. So a model that still loads, a model that fails and an app that iOS ended all go on in the same way.

## Build

You need Xcode 27 and Rust.

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-macabi
./build-core   # the Rust side, again after each change in the shared crates
./test         # the tests, on the Mac
./build        # the signed app; it installs nothing
```

Two tools run on the Mac:

- `measure <file.wav> <folder with the models>` plays a recording through the app's own code and prints who said what.
- `./capture <folder>` draws every screen as a picture, without a window.
