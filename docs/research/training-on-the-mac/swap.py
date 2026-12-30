"""Can a running llama.cpp take a changed Adapter?

    python3 swap.py <llama-server> <gguf> <first adapter> <second adapter> <a folder for scratch>
"""

import json
import os
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

PORT = 18931
PROMPT = "Beste vriend,\n\nIk schryf u"


def call(path, body=None, port=PORT):
    data = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(f"http://127.0.0.1:{port}/{path}", data, {"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=60) as answer:
        return json.load(answer)


def start(program, *arguments, port=PORT):
    clean = {name: value for name, value in os.environ.items() if not name.startswith("LLAMA_")}
    server = subprocess.Popen([program, *map(str, arguments), "--port", str(port), "--offline", "--no-webui"],
                              env=clean, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait(lambda: call("health", port=port))
    return server


def wait(ask, most=60):
    began = time.time()
    while True:
        try:
            return ask()
        except (OSError, KeyError, StopIteration) as error:
            if time.time() - began > most:
                raise error
            time.sleep(0.02)


def say(model=None, port=PORT):
    body = {"prompt": PROMPT, "n_predict": 16, "temperature": 0} | ({"model": model} if model else {})
    return call("completion", body, port)["content"]


def footprint(server):
    seen = subprocess.run(["footprint", str(server.pid)], capture_output=True, text=True).stdout
    return next((line.split("Footprint: ")[1].split(" (")[0] for line in seen.splitlines() if "Footprint: " in line), "?")


def main():
    program, gguf, first, second, scratch = sys.argv[1:]
    print(subprocess.run([program, "--version"], capture_output=True, text=True).stderr.splitlines()[0])
    adapter = Path(scratch) / "adapter.gguf"
    size = ["--ctx-size", 4096, "--parallel", 2, "--kv-unified"]

    # What each Adapter says, to recognise it later.
    known = {}
    for name, path in [("first", first), ("second", second)]:
        server = start(program, "--model", gguf, "--lora", path, *size)
        known[say()] = name
        server.kill()
        server.wait()
    assert len(known) == 2, "the two say the same, so nothing can be told"
    who = lambda text: known.get(text, "neither")

    # 1. One server, and another file in the same place.
    shutil.copy(first, adapter)
    server = start(program, "--model", gguf, "--lora", adapter, *size)
    before = who(say())
    shutil.copy(second, f"{adapter}.new")
    os.replace(f"{adapter}.new", adapter)
    call("lora-adapters", [{"id": 0, "scale": 1}])
    print("another file in the same place:", before, "->", who(say()))
    answers = []
    for body in [[{"path": second, "scale": 1}], [{"id": 1, "path": second, "scale": 1}]]:
        try:
            answers.append(call("lora-adapters", body))
        except urllib.error.HTTPError as error:
            answers.append(error.code)
    print("asking for another path:", answers, "->", who(say()))

    # 2. A second server beside it, and then the first one goes.
    began = time.time()
    other = start(program, "--model", gguf, "--lora", second, *size, port=PORT + 1)
    ready = time.time() - began
    text = say(port=PORT + 1)
    print(f"a second server beside it: ready in {ready:.2f} s, first answer after {time.time() - began:.2f} s,",
          who(text), "| memory of each:", footprint(server), footprint(other))
    for one in [server, other]:
        one.kill()
        one.wait()

    # 3. The shared service, which runs each model in a process of its own.
    preset = Path(scratch) / "models.ini"
    describe = lambda path: preset.write_text(
        f"version = 1\n\n[tab]\nmodel = {gguf}\nlora = {path}\nctx-size = 4096\nparallel = 2\nkv-unified = true\n")
    describe(first)
    router = start(program, "--models-preset", preset)
    state = lambda: next(one["status"]["value"] for one in call("models")["data"] if one["id"] == "tab")

    def loaded():
        if state() != "loaded":
            raise StopIteration
    call("models/load", {"model": "tab"})
    wait(loaded)
    before = who(say("tab"))
    describe(second)
    began = time.time()
    call("models?reload=1")
    text = wait(lambda: say("tab"))
    print(f"the shared service, with the new path in its preset: {before} -> {who(text)} in {time.time() - began:.2f} s,",
          "same process:", router.poll() is None)
    # The same place again, but another file.
    shutil.copy(first, adapter)
    describe(adapter)
    call("models?reload=1")
    before = who(wait(lambda: say("tab")))
    shutil.copy(second, adapter)
    call("models?reload=1")
    quiet = who(wait(lambda: say("tab")))
    began = time.time()
    try:
        call("models/unload?wait=1", {"model": "tab"})
    except urllib.error.HTTPError:
        call("models/unload", {"model": "tab"})
    wait(lambda: state() == "unloaded" or next(iter([])))
    call("models/load", {"model": "tab"})
    wait(loaded)
    print(f"the shared service, another file in the same place: {before} -> {quiet} after a refresh,",
          f"{who(say('tab'))} after unload and load, in {time.time() - began:.2f} s")
    router.terminate()
    router.wait()


if __name__ == "__main__":
    main()
