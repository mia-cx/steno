#!/bin/bash
# Repeats the measurements that need an unlocked screen (about a minute), then opens the prototype.
# FORCE=1 runs it behind the lock screen, where focus and click results mean nothing.
# It uses the signed apps next to it and needs no build. Results: visible-results.txt
cd "$(dirname "$0")"; L=/tmp/steno-prototype.log; OUT=visible-results.txt
if [[ -z "${FORCE:-}" ]] && ioreg -n Root -d1 | grep -q '"CGSSessionScreenIsLocked"=Yes'; then echo "The screen is locked. Unlock it and run this again."; exit 1; fi
until_line() { for ((i = 0; i < 160; i++)); do grep -q "$1" $L && return; sleep .5; done; echo "no answer: $1" >> $L; }
pkill -x steno-prototype; pkill -x field-test
echo "Leave the mouse and keyboard alone for about a minute."
: > $L; open -g -n "Steno Prototype.app" --args --selftest overlay; until_line '^overlay window'
open -n "Steno Field Test.app" --args "$(sed -nE 's/^overlay window=([0-9]+).*/\1/p' $L)"; until_line '^DONE field'
pkill -x steno-prototype; cp $L $OUT
# Finds the cursor in 18 small texts, in a window at the back.
"Steno Field Test.app/Contents/MacOS/field-test" positions >> $OUT
: > $L; open -n "Steno Prototype.app" --args --selftest transcript; until_line '^DONE'; cat $L >> $OUT
pkill -x steno-prototype; sleep 1; : > $L
open "Steno Prototype.app"
cat $OUT; echo; echo "Saved in $PWD/$OUT. The prototype is now in the menu bar: three short lines."
