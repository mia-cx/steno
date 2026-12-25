# GPUI on the Mac: throwaway prototype

Throwaway code for [issue 19](https://github.com/mia-cx/steno/issues/19). Never merge it.

**State: scaffold only.** `src/main.rs` is empty, so there is no app to run yet. None of the four checks has a result.

- `Cargo.toml` pins `gpui-kit` 1.1.0 and `gpui` 0.3.0.
- `vendor/` holds `gpui-whiteboard` 0.7.1 and `gpui-pdf` 0.8.3 (both MIT, licences included). Only their `gpui` dependency lines changed: two lines in the whiteboard, one in the PDF viewer. Neither has finished compiling against `gpui` 0.3.0.
- `guard.sh <command>` runs a build with 4 jobs and kills it when free space drops below 8 GiB.
