#!/bin/bash
# Runs the checks that need nobody: insertion, the clipboard's return and finding the cursor.
# It also runs the whole app at the back, where it may only look at the test app.
# They use private clipboards and windows at the back, send no keys and never take focus.
cd "$(dirname "$0")"; T="Steno Field Test.app/Contents/MacOS/field-test"; O=$(mktemp -d)
"$T" insert 1 > "$O/1" 2>&1 & A=$!; "$T" insert 2 > "$O/2" 2>&1 & B=$!; "$T" insert rest > "$O/3" 2>&1 & C=$!; "$T" positions > "$O/4" 2>&1 & D=$!
# `open` makes the app answer for its own permission, not for this terminal's.
live() {
  "$T" wait & local pid=$!; local log="$O/5"; touch "$log"
  open -g -n "Steno Prototype.app" --env STENO_LOG="$log" --env STENO_RESULTS="$O/results.json" --args --selftest live $pid cx.mia.steno.prototype.fieldtest "$PWD/$T"
  for ((i = 0; i < 150; i++)); do grep -q -E '^(DONE|FAIL panic)' "$log" && break; sleep .1; done
  kill $pid; grep -q ^DONE "$log" || kill "$(sed -n 's/^overlay.* pid=\([0-9]*\) .*/\1/p' "$log")"; grep -q ^DONE "$log" || echo "FAIL the whole app did not finish" >> "$log"; ! grep -q ^FAIL "$log"
}
live 2>/dev/null & E=$!; STENO_LOG="$O/6" "Steno Prototype.app/Contents/MacOS/steno-prototype" --selftest menu & G=$!
F=0; for P in $A $B $C $D $E $G; do wait $P || F=1; done
cat "$O"/?; echo; echo "$(cat "$O"/? | grep -c ^PASS) passed, $(cat "$O"/? | grep -c ^FAIL) failed"; exit $F
