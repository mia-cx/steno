import type { App as ObsidianApp, PluginManifest } from 'obsidian';
import { beforeEach, expect, test, vi } from 'vitest';
import StenoPlugin from '../src/main';
import { App, Notice, type Plugin } from './obsidian';

const opened = vi.fn();

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'], now: new Date(2026, 11, 29, 14, 5, 33) });
  vi.stubGlobal('window', { open: opened });
  opened.mockClear();
  Notice.shown = [];
});

async function setup() {
  const app = new App();
  const plugin = new StenoPlugin(app as unknown as ObsidianApp, {} as PluginManifest);
  await plugin.onload();
  const { openLink, commands } = plugin as unknown as Plugin;
  return {
    app,
    notes: () => app.vault.notes,
    /** Starts a Memo and returns the id that Steno gets. */
    record: () => {
      commands.find(({ id }) => id === 'record-memo')?.callback();
      return new URL(opened.mock.lastCall?.[0]).searchParams.get('id') ?? '';
    },
    /** Opens links without waiting in between, then waits until all of them are handled. */
    send: async (...links: Record<string, string>[]) => {
      for (const link of links) {
        const query = Object.entries(link).map(([key, value]) => `${key}=${encodeURIComponent(value)}`);
        openLink.call(plugin, `obsidian://steno?${query.join('&')}`);
      }
      await new Promise((done) => setTimeout(done));
    },
  };
}

test('a Memo lands at the cursor, and the cursor moves behind it', async () => {
  const { app, notes, send } = await setup();
  const { editor } = await app.open('Note.md', 'Hello | world');
  await send({ id: '1', to: 'cursor', text: 'big' }, { id: '2', to: 'cursor', text: 'wide' });
  expect(notes()).toEqual({ 'Note.md': 'Hello big wide world' });
  expect(editor.getCursor()).toEqual({ line: 0, ch: 14 });
});

test.each([
  ['Word|', 'Word memo'],
  ['Done.|Next', 'Done. memo Next'],
  ['One |2', 'One memo 2'],
  ['Line\n|, end', 'Line\nmemo, end'],
  ['(|)', '(memo)'],
  ['\u201c|\u201d', '\u201cmemo\u201d'],
  ['Say "|"', 'Say "memo"'],
  ['"Said"|', '"Said" memo'],
  ['👩‍💻|é', '👩‍💻 memo é'],
])('a Memo gets the spaces it needs at the cursor in %j', async (before, after) => {
  const { app, notes, send } = await setup();
  await app.open('Note.md', before);
  await send({ id: '1', to: 'cursor', text: 'memo' });
  expect(notes()).toEqual({ 'Note.md': after });
});

test('a Memo at the cursor never lands in the properties', async () => {
  const { app, notes, send } = await setup();
  await app.open('Note.md', '|---\ntag: a\n---');
  await send({ id: '1', to: 'cursor', text: 'Text' });
  expect(notes()).toEqual({ 'Note.md': '---\ntag: a\n---\nText' });
});

test.each(['no open note', 'reading view'])('without a cursor (%s) a Memo becomes a new note', async (reason) => {
  const { app, notes, send } = await setup();
  if (reason === 'reading view') (await app.open('Note.md', 'Read| me')).mode = 'preview';
  await send({ id: '1', to: 'cursor', text: 'Text' });
  expect(notes()).toMatchObject({ 'Memos/2026-12-29 14.05.33.md': 'Text\n' });
});

test('new notes in the same second get their own names, in a folder that is made when missing', async () => {
  const { notes, send } = await setup();
  await send({ id: '1', to: 'new', text: 'One' }, { id: '2', to: 'new', text: 'Two' });
  expect(notes()).toEqual({
    'Memos/2026-12-29 14.05.33.md': 'One\n',
    'Memos/2026-12-29 14.05.33 2.md': 'Two\n',
  });
});

test("the daily note follows Obsidian's folder, name and template, and is made when missing", async () => {
  const { app, notes, send } = await setup();
  app.vault.config.set('.obsidian/daily-notes.json', '{"folder":"Log/Days","format":"DD-MM-YYYY","template":"Day"}');
  await app.vault.create('Day.md', '# {{title}} at {{time}}, {{date:YYYY}}\n');
  await send({ id: '1', to: 'daily', text: 'One' }, { id: '2', to: 'daily', text: 'Two' });
  expect(notes()['Log/Days/29-12-2026.md']).toBe('# 29-12-2026 at 14:05, 2026\n\nOne\n\nTwo\n');
});

test('a Memo for an open daily note keeps typing that is not saved yet', async () => {
  const { app, notes, send } = await setup();
  await app.vault.create('2026-12-29.md', 'Old');
  await app.open('2026-12-29.md', 'Old and typed|');
  await send({ id: '1', to: 'daily', text: 'Text' });
  expect(notes()).toEqual({ '2026-12-29.md': 'Old and typed\n\nText\n' });
});

test('the same link twice adds the text once and answers Steno both times', async () => {
  const { app, notes, send } = await setup();
  await app.open('Note.md', '|');
  const link = { id: '1', to: 'cursor', text: 'Once', 'x-success': 'steno://saved?id=1' };
  await send(link, link);
  expect(notes()).toEqual({ 'Note.md': 'Once' });
  expect(opened.mock.calls).toEqual([['steno://saved?id=1'], ['steno://saved?id=1']]);
});

test('a Memo that could not be saved is not answered, and can be sent again', async () => {
  const { app, notes, send } = await setup();
  vi.spyOn(console, 'error').mockImplementationOnce(() => {});
  vi.spyOn(app.vault, 'create').mockRejectedValueOnce(new Error('Disk full'));
  const link = { id: '1', to: 'new', text: 'Text', 'x-success': 'steno://saved?id=1' };
  await send(link);
  expect(opened).not.toHaveBeenCalled();
  expect(Notice.shown).toEqual(['Could not add the Memo. It is still in Steno.']);
  await send(link);
  expect(Object.values(notes())).toEqual(['Text\n']);
  expect(opened).toHaveBeenCalledOnce();
});

test('a Memo for an open note that could not be saved is added once when it is sent again', async () => {
  const { app, notes, send } = await setup();
  const view = await app.open('Note.md', 'Hello |.');
  vi.spyOn(console, 'error').mockImplementationOnce(() => {});
  vi.spyOn(view, 'save').mockRejectedValueOnce(new Error('Disk full'));
  const link = { id: '1', to: 'cursor', text: 'there' };
  await send(link);
  await send(link);
  expect(notes()).toEqual({ 'Note.md': 'Hello there.' });
});

test('an answer only opens Steno', async () => {
  const { send } = await setup();
  await send({ id: '1', to: 'new', text: 'Text', 'x-success': 'javascript:alert(1)' });
  expect(opened).not.toHaveBeenCalled();
});

test('each Memo returns to the note where it was started, and any other goes to the cursor', async () => {
  const { app, notes, record, send } = await setup();
  await app.open('One.md', 'One: |.');
  const one = record();
  expect(opened.mock.calls).toEqual([[expect.stringMatching(`^steno://memo\\?id=${one}&to=cursor&key=[0-9a-f]{32}$`)]]);
  await app.open('Two.md', 'Two: |.');
  const two = record();
  await app.open('Now.md', 'Now: |.');
  await send(
    { id: 'elsewhere', to: 'cursor', text: 'c' },
    { id: two, to: 'cursor', text: 'b' },
    { id: one, to: 'cursor', text: 'a' },
  );
  expect(notes()).toEqual({ 'One.md': 'One: a.', 'Two.md': 'Two: b.', 'Now.md': 'Now: c.' });
});

test.each([
  ['text was added above', 'New line\nOne. Two.', 'New line\nOne. [memo] Two.'],
  ['the text behind it changed', 'One. Three.', 'One. [memo] Three.'],
  ['the text before it changed', 'Uno. Two.', 'Uno. [memo] Two.'],
  ['everything changed', 'Else', 'Else [memo]'],
])('a Memo finds its place in a closed note when %s', async (_, changed, expected) => {
  const { app, notes, record, send } = await setup();
  await app.open('Note.md', 'One. |Two.');
  const id = record();
  app.close();
  const file = app.vault.getFileByPath('Note.md');
  if (file) await app.vault.process(file, () => changed);
  await send({ id, to: 'cursor', text: '[memo]' });
  expect(notes()).toEqual({ 'Note.md': expected });
});

test('a Memo becomes a new note when the note where it started is gone', async () => {
  const { app, notes, record, send } = await setup();
  await app.open('Note.md', '|');
  const id = record();
  app.vault.delete('Note.md');
  await app.open('Other.md', 'Other|');
  await send({ id, to: 'cursor', text: 'Text' });
  expect(notes()).toEqual({ 'Other.md': 'Other', 'Memos/2026-12-29 14.05.33.md': 'Text\n' });
});

test('line breaks, emoji and 20,000 characters arrive whole', async () => {
  const { app, notes, send } = await setup();
  await app.open('Note.md', '👩‍💻|👩‍💻');
  const text = '50% & a+b = é 👩‍💻\n\n'.repeat(1000);
  expect(text).toHaveLength(21_000);
  await send({ id: '1', to: 'cursor', text: text.replaceAll('\n', '\r\n') }, { id: '2', to: 'daily', text });
  expect(notes()).toEqual({ 'Note.md': `👩‍💻 ${text}👩‍💻`, '2026-12-29.md': `${text}\n` });
});

test('a link without a Memo changes nothing', async () => {
  const { notes, send } = await setup();
  await send({ to: 'new', text: 'No id' }, { id: '1', to: 'new' });
  expect(notes()).toEqual({});
  expect(Notice.shown).toEqual(['This link has no Memo in it.', 'This link has no Memo in it.']);
});

test('every Memo brings the same key, each vault has its own, and only the link to record has one', async () => {
  const [mine, other] = [await setup(), await setup()];
  const keyOf = (vault: typeof mine) => {
    vault.record();
    return new URL(opened.mock.lastCall?.[0]).searchParams.get('key');
  };
  const key = keyOf(mine);
  expect(keyOf(mine)).toBe(key);
  expect(keyOf(other)).not.toBe(key);

  await mine.send({ id: '1', to: 'new', text: 'Text', 'x-success': 'steno://delivered?id=1' });
  expect(opened.mock.lastCall).toEqual(['steno://delivered?id=1']);
  expect(JSON.stringify(mine.notes())).not.toContain(key);
});
