// Tries Steno's fields in a real Chromium: node crates/steno-mac/tests/browser.mjs <debug port> <built `windows` test>
//
// Not part of `scripts/check`, because it needs a browser that was started for it, in the background and with a debug
// port. It opens a tab of its own, gives it an emulated focus and closes it. Nothing comes to the front, no key is
// pressed, and the clipboard is a private one.
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";

const [port, program] = process.argv.slice(2);
const wait = (time) => new Promise((done) => setTimeout(done, time));

const { webSocketDebuggerUrl } = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json();
const socket = new WebSocket(webSocketDebuggerUrl);
await new Promise((done) => (socket.onopen = done));
const open = new Map();
socket.onmessage = ({ data }) => {
  const { id, result, error } = JSON.parse(data);
  open.get(id)?.(result ?? Promise.reject(new Error(error.message)));
};
const call = (method, params = {}, sessionId) =>
  new Promise((done) => {
    const id = open.size + 1;
    open.set(id, done);
    socket.send(JSON.stringify({ id, method, params, sessionId }));
  });

const FIELDS = `<input id=input value="een twee"><textarea id=area>een twee</textarea>
  <div id=editor contenteditable>een twee</div><div id=chat role=textbox aria-multiline=true contenteditable>een twee</div>
  <input id=password type=password value=geheim><button id=button>knop</button>
  <iframe id=frame srcdoc="<input id=inner value='een twee'>"></iframe>`;
const { processInfo } = await call("SystemInfo.getProcessInfo");
const browser = processInfo.find(({ type }) => type === "browser").id;
// The first tab, because only the one that its window shows can have the focus.
const { targetInfos } = await call("Target.getTargets");
const { targetId } = targetInfos.find(({ type }) => type === "page");
const { sessionId } = await call("Target.attachToTarget", { targetId, flatten: true });
const page = (method, params) => call(method, params, sessionId);
const run = async (expression) =>
  (await page("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true })).result.value;
await page("Emulation.setFocusEmulationEnabled", { enabled: true });
const load = async (html) => {
  await page("Page.navigate", { url: "about:blank" });
  await wait(300);
  await run(`document.body.innerHTML = ${JSON.stringify(html)}; 1`);
  await wait(300);
};

const steno = spawn(program, ["browser", browser], { stdio: ["pipe", "pipe", "inherit"] });
const lines = createInterface({ input: steno.stdout })[Symbol.asyncIterator]();
const tell = (line) => steno.stdin.write(`${line}\n`);
const answer = async () => (await lines.next()).value;

let failed = 0;
const check = (name, isRight, seen) => {
  failed += !isRight;
  console.log(`${isRight ? "PASS" : "FAIL"} ${name}: ${seen}`);
};
const fix = async () => {
  tell("fix");
  const [time, ...seen] = (await answer()).split(" ");
  return { time: Number(time), seen: seen.join(" ") };
};
const select = {
  input: (from, to) => `input.focus(); input.setSelectionRange(${from}, ${to})`,
  area: (from, to) => `area.focus(); area.setSelectionRange(${from}, ${to})`,
  editor: (from, to) => inside("editor", from, to),
  chat: (from, to) => inside("chat", from, to),
  inner: (from, to) => `{ const { inner } = frame.contentWindow; inner.focus(); inner.setSelectionRange(${from}, ${to}) }`,
};
const inside = (id, from, to) =>
  `${id}.focus(); getSelection().setBaseAndExtent(${id}.firstChild, ${from}, ${id}.firstChild, ${to})`;
const content = {
  input: "input.value", area: "area.value", inner: "frame.contentWindow.inner.value",
  editor: "editor.innerText", chat: "chat.innerText",
};
const focus = async (code) => {
  await run(`${code}; 1`);
  await wait(150);
};

await load(FIELDS);
await focus(select.input(3, 3));
const first = await fix();
check("the first field in this browser is found", first.seen === "TextField true 3 0 5", `${first.seen} in ${first.time} ms`);

for (const [id, role] of Object.entries({ input: "TextField", area: "TextArea", editor: "TextArea", chat: "TextArea", inner: "TextField" })) {
  await load(FIELDS);
  await focus(select[id](4, 8));
  const { seen, time } = await fix();
  check(`${id} is found with its selection`, seen === `${role} true 4 4 0`, `${seen} in ${time} ms`);

  for (const [what, from, to, text, wanted] of [
    ["at the cursor", 3, 3, " en één 👩‍💻", "een en één 👩‍💻 twee"],
    ["over a selection", 4, 8, "drie", "een drie"],
    ["over the same words", 4, 8, "twee", "een twee"],
  ]) {
    await load(FIELDS);
    await focus(select[id](from, to));
    await fix();
    tell(`insert ${text}`);
    const asked = await answer();
    if (asked === "paste") await page("Input.insertText", { text });
    const result = asked === "paste" ? await answer() : asked;
    const now = await run(content[id]);
    check(`${id}, ${what}`, result === "Confirmed" && now === wanted, `${result}, right text ${now === wanted}`);
  }

  await load(FIELDS);
  await focus(select[id](3, 3));
  await fix();
  await focus(id === "input" ? select.area(3, 3) : select.input(3, 3));
  tell("insert nee");
  const moved = await answer();
  check(`${id}, another field meanwhile`, moved === "Refused(FieldChanged)", moved);
}

await load(FIELDS);
for (const [id, wanted] of [["password", "Password"], ["button", "NoField"]]) {
  await focus(`${id}.focus()`);
  const { seen } = await fix();
  check(`${id} is refused`, seen === wanted, seen);
}
await focus("document.activeElement.blur()");
check("a page without a focused field is refused", (await fix()).seen === "NoField", "");

await load(FIELDS);
await focus(select.area(3, 3));
await fix();
tell("insert een\\ntwee");
if ((await answer()) === "paste") await page("Input.insertText", { text: "een\ntwee" });
const lineBreak = await answer();
check("a line break in a field of more lines", lineBreak === "Confirmed", lineBreak);

const row = (n) => `<p><b>naam ${n}</b> een bericht met <a href=#>een link</a></p>`;
await load(Array.from({ length: 4_000 }, (_, n) => row(n)).join("") + FIELDS);
await wait(1_000);
await focus(select.chat(3, 3));
const big = await fix();
check("a field below 4,000 messages is found", big.seen === "TextArea true 3 0 5" && big.time < 500, `${big.seen} in ${big.time} ms`);

steno.stdin.end();
await page("Page.navigate", { url: "about:blank" });
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
