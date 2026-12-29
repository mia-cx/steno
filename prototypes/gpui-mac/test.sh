#!/bin/bash
# Runs the checks that need nobody: insertion, the clipboard's return and finding the cursor.
# They use private clipboards and windows at the back, send no keys and never take focus.
cd "$(dirname "$0")"; T="Steno Field Test.app/Contents/MacOS/field-test"; O=$(mktemp -d)
"$T" insert 1 > "$O/1" 2>&1 & A=$!; "$T" insert 2 > "$O/2" 2>&1 & B=$!; "$T" insert rest > "$O/3" 2>&1 & C=$!; "$T" positions > "$O/4" 2>&1 & D=$!
F=0; for P in $A $B $C $D; do wait $P || F=1; done
cat "$O"/*; echo; echo "$(cat "$O"/* | grep -c ^PASS) passed, $(cat "$O"/* | grep -c ^FAIL) failed"; exit $F
