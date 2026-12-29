# GPUI on the Mac: throwaway prototype

Throwaway code for issues [19](https://github.com/mia-cx/steno/issues/19) and [20](https://github.com/mia-cx/steno/issues/20). Never merge it. [TYPING.md](TYPING.md) covers typing into other apps. [RESULTS.md](RESULTS.md) covers the earlier window, transcript and whiteboard checks.

Run it: `./run.sh`

That builds, signs and opens it. `./test.sh` runs the checks that need nobody. `./capture.sh` captures every page of the window. `./check.sh` measures and opens the apps already built. `guard.sh` builds with 4 jobs and stops when less than 8 GiB is free.

`vendor/` holds `gpui-whiteboard` 0.7.1 and `gpui-pdf` 0.8.3, both MIT with their licences. Only their `gpui` dependency lines changed.
