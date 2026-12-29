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

// What Tab needs: where the cursor is, and how soon a change is read here.
const ask = async (order) => {
  tell(order);
  return JSON.parse(await answer());
};
const FOR_TAB = `<style>* { font: 18px Georgia } input, div { width: 300px; margin: 9px }</style>
  <input id=input value="een twee"><div id=editor contenteditable>een twee</div>
  <div id=left dir=rtl contenteditable>שלום לכם</div>`;
// The page's own answer, in points from the top left of the screen.
const PLACES = `(() => {
  const [x, y] = [screenX + (outerWidth - innerWidth) / 2, screenY + outerHeight - innerHeight];
  const canvas = document.createElement("canvas").getContext("2d");
  canvas.font = "18px Georgia";
  const [box, style] = [input.getBoundingClientRect(), getComputedStyle(input)];
  const start = box.left + parseFloat(style.borderLeftWidth) + parseFloat(style.paddingLeft);
  const end = (field, side) => {
    const range = document.createRange();
    range.selectNodeContents(field);
    const line = range.getBoundingClientRect();
    return [x + line[side], y + line.top + line.height / 2];
  };
  return { input: [x + start + canvas.measureText("een twee").width, y + box.top + box.height / 2],
    editor: end(editor, "right"), left: end(left, "left") };
})()`;
await load(FOR_TAB);
await focus(select.input(8, 8));
check("without the heavier switch there is no cursor", (await ask("where")) === null, "");
await ask("cursor on");
const switched = Date.now();
while (!(await ask("where")) && Date.now() - switched < 6_000) await wait(100);
check("with it there is one", Date.now() - switched < 6_000, `after ${Date.now() - switched} ms`);
const places = await run(PLACES);
const toEnd = { input: select.input(8, 8), editor: inside("editor", 8, 8), left: inside("left", 8, 8) };
for (const [id, code] of Object.entries(toEnd)) {
  await focus(code);
  await wait(300);
  const seen = await ask("where");
  const [x, y, height, size, room, isLeft] = seen ?? [];
  const off = [x - places[id][0], y + height / 2 - places[id][1]];
  const isRight = off.every((off) => Math.abs(off) <= 1.5) && Math.abs(size - 18) < 1.5 && room > 0 && isLeft === (id === "left");
  check(`the cursor in ${id} is where the page has it`, isRight, `off ${off.map((off) => off.toFixed(1))}, size ${size?.toFixed(1)}`);
}
const middle = (values) => values.toSorted((a, b) => a - b)[values.length >> 1];
for (const state of ["on", "off"]) {
  await ask(`cursor ${state}`);
  await wait(3_000);
  for (const id of ["input", "editor"]) {
    await load(FOR_TAB);
    await focus(toEnd[id]);
    await run(`window.times = []; ${id}.addEventListener("input", () => times.push(performance.timeOrigin + performance.now())); 1`);
    await ask("watch");
    await ask("reads");
    for (let n = 0; n < 20; n++) {
      await page("Input.insertText", { text: "a" });
      await wait(120);
    }
    const [times, reads] = [await run("times"), await ask("reads")];
    await ask("rest");
    const delays = times.map((time, n) => (reads.find(([, , length]) => length >= 9 + n)?.[0] ?? Infinity) - time);
    const [delay, most, took] = [middle(delays), Math.max(...delays), middle(reads.map(([, took]) => took))];
    check(`${id}, every letter is noticed and read, switch ${state}`, times.length === 20 && most < 150,
      `${delay.toFixed(0)} ms after it, at most ${most.toFixed(0)}, a read takes ${took.toFixed(1)} ms, ${reads.length} reads for 20 letters`);
  }
}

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
