# GPUI on the Mac: throwaway prototype

Throwaway code for [issue 19](https://github.com/mia-cx/steno/issues/19). Never merge it. What it showed is in [RESULTS.md](RESULTS.md).

Run it: `./run.sh`

That builds, signs and opens it. `./check.sh` measures and opens the apps already built. `guard.sh` builds with 4 jobs and stops when less than 8 GiB is free.

`vendor/` holds `gpui-whiteboard` 0.7.1 and `gpui-pdf` 0.8.3, both MIT with their licences. Only their `gpui` dependency lines changed.
