#!/bin/bash
# Runs a command and kills it if free space drops below 8 GiB. Prints time and lowest free space.
export CARGO_HOME=/Volumes/Daedalus/steno-scratch/cargo CARGO_TARGET_DIR=/Volumes/Daedalus/steno-scratch/target CARGO_BUILD_JOBS=4
LIMIT=8388608; free() { df -k /Volumes/Daedalus | awk 'END{print $4}'; }
F=$(free); LOW=$F; [ "$F" -lt $LIMIT ] && { echo "GUARD: only $F KB free, not starting"; exit 99; }
T=$SECONDS; set -m; "$@" & PID=$!
while kill -0 $PID 2>/dev/null; do
  F=$(free); [ "$F" -lt "$LOW" ] && LOW=$F
  [ "$F" -lt $LIMIT ] && { kill -TERM -- -$PID; echo "GUARD: stopped at $F KB free"; exit 99; }
  sleep 1
done
wait $PID; RC=$?
echo "GUARD: exit $RC, $((SECONDS-T))s, lowest free $((LOW/1024)) MB, now $(($(free)/1024)) MB"; exit $RC
