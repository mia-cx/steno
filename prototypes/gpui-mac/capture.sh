#!/bin/bash
# Captures the settings window with made-up results, by window number, in windows at the back.
cd "$(dirname "$0")"; mkdir -p captures; APP="Steno Prototype.app/Contents/MacOS/steno-prototype"
shot() { # name, page, light or dark, state, small
  local log; log=$(mktemp); STENO_LOG="$log" "$APP" --selftest window "$2" "$3" "$4" "$5" & local pid=$!
  for ((i = 0; i < 100; i++)); do grep -q '^window=' "$log" && break; sleep .1; done
  screencapture -x -o -l"$(sed -n 's/^window=//p' "$log")" "captures/$1.png"; kill $pid; wait $pid 2>/dev/null
  grep -h -E 'FAIL|panic' "$log" | sed "s/^/$1: /"; command rm "$log"
}
shot setup-start-light setup light start & shot setup-start-dark setup dark start &
shot setup-chosen-light setup light chosen & wait
shot apps-light apps light all & shot apps-dark apps dark chosen & shot apps-small apps light chosen small & wait
shot clipboard-light clipboard light chosen & shot tab-dark tab dark chosen & shot tab-light tab light chosen & wait
ls captures
