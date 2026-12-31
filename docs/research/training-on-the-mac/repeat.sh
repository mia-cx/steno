#!/bin/bash
# The whole study: repeat.sh <a folder with 2 GB of room> <Qwen3-1.7B-Base.Q4_K_M.gguf>. Takes about eight hours of
# computing. It skips what is there already, so it can be stopped at any time.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; root="$here/../../.."; gguf="$2"; mkdir -p "$1"; cd "$1"
export HF_HUB_DISABLE_TELEMETRY=1 PYTHONDONTWRITEBYTECODE=1
[[ -d .venv ]] || { uv venv --python 3.13 .venv; uv pip install --python .venv/bin/python mlx-lm==0.32.2 gguf numpy; }
python=.venv/bin/python
[[ -x heat ]] || clang -fobjc-arc -framework Foundation -framework IOKit "$here/heat.m" -o heat
# Only scripts/cargo knows which folder it builds in, so cargo has to say where the program is.
[[ -x evaluate ]] || { built="$("$root/scripts/cargo" build --manifest-path "$here/evaluate/Cargo.toml" \
    --message-format=json-render-diagnostics | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p')"
  /bin/cp "$built" .; }
mkdir -p base adapters results
for file in config.json tokenizer.json; do
  [[ -f base/$file ]] || curl -sfL -o base/$file https://huggingface.co/Qwen/Qwen3-1.7B-Base/resolve/main/$file
done
./evaluate header > base/header.txt
[[ -d texts ]] || $python "$here/texts.py" texts

# <writer> <texts> <settings>
learn() { local name=$1-$2; [[ -f adapters/$name.done ]] && return
  # It stops after some minutes with 75, and goes on when it is asked again.
  while :; do code=0
    $python "$here/train.py" "$gguf" base texts/$1.json $2 adapters/$name.gguf layers=28 "${@:3}" | tee -a results/train-$name.txt || code=$?
    [[ $code == 75 ]] || break
  done
  [[ $code == 0 ]] && touch adapters/$name.done; }
# <writer> <adapter or -> <texts> <uses>
try() { local log=results/$1.$2.$3.$4.0.log adapter=-; [[ $2 == - ]] || adapter=$PWD/adapters/$2.gguf
  [[ -s $log ]] || { ./evaluate "$gguf" $adapter texts/$1.json $3 $4 $([[ $1 == chat ]] && echo 100 || echo 48) > $log.new; mv $log.new $log; }; }

for writer in chat dutch english; do
  learn $writer 200 passes=3 rate=5e-5
  if [[ $writer == chat ]]; then more="passes=2 rate=5e-5"; else more="passes=1 rate=2e-4"; fi
  learn $writer 1000 $more; learn $writer 5000 $more
  try $writer - 5000 s
  for count in 200 1000 5000; do
    try $writer $writer-$count $count -
    try $writer - $count ew
    try $writer - $count w; try $writer $writer-$count $count w
  done
  try $writer $writer-5000 5000 ew
done
$python "$here/cost.py" "$gguf" base texts/dutch.json
$python "$here/agree.py" "$gguf" base texts/dutch.json adapters/dutch-5000.gguf 28 8 2
$python "$here/swap.py" "$(command -v llama-server)" "$gguf" $PWD/adapters/dutch-1000.gguf $PWD/adapters/english-1000.gguf "$PWD"
$python "$here/table.py" results
