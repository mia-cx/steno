import { MarkdownView, moment, normalizePath, type App, type TFile, type View } from 'obsidian';
import { ending } from './place';

// Obsidian's types don't let you call `moment()` itself.
const now = () => moment.unix(Date.now() / 1000);

/** The note on screen with a cursor in it. A note in reading view has none. */
export function openNote(app: App) {
  const view = app.workspace.getMostRecentLeaf()?.view;
  return isEditing(view) && view.file ? { file: view.file, editor: view.editor } : null;
}

function isEditing(view: View | undefined): view is MarkdownView {
  return view instanceof MarkdownView && view.getMode() === 'source';
}

/**
 * Inserts text and resolves once it's on disk. An open note is changed through its editor,
 * so typing that isn't saved yet and the undo history survive.
 */
export async function insert(app: App, file: TFile, where: (content: string) => { at: number; text: string }) {
  const view = app.workspace
    .getLeavesOfType('markdown')
    .map((leaf) => leaf.view)
    .filter(isEditing)
    .find((view) => view.file === file);

  if (!view) {
    await app.vault.process(file, (content) => {
      const { at, text } = where(content);
      return content.slice(0, at) + text + content.slice(at);
    });
    return;
  }

  const { editor } = view;
  const { at, text } = where(editor.getValue());
  const cursorIsHere = editor.posToOffset(editor.getCursor('to')) === at;
  const start = editor.offsetToPos(at);
  editor.replaceRange(text, start);
  const end = editor.offsetToPos(at + text.length);
  if (cursorIsHere) editor.setCursor(end);
  try {
    await view.save();
  } catch (error) {
    // Steno still has this Memo and can send it again, so its text must not stay behind here.
    if (editor.getRange(start, end) === text) editor.replaceRange('', start, end);
    throw error;
  }
}

export async function createMemo(app: App, folder: string, text: string) {
  const name = normalizePath(`${folder}/${now().format('YYYY-MM-DD HH.mm.ss')}`);
  let path = `${name}.md`;
  for (let copy = 2; app.vault.getAbstractFileByPath(path); copy++) path = `${name} ${copy}.md`;
  return createNote(app, path, `${text}\n`);
}

/** Adds text to today's daily note, and makes that note first when it doesn't exist. */
export async function addToDailyNote(app: App, text: string) {
  const { folder, format, template } = await dailyNoteSettings(app);
  const title = now().format(format || 'YYYY-MM-DD').trim();
  const parent = folder || app.fileManager.getNewFileParent('').path;
  const path = normalizePath(`${parent}/${title}.md`);
  const file = app.vault.getFileByPath(path) ?? (await createNote(app, path, await fillTemplate(app, template, title)));
  await insert(app, file, (content) => ending(content, text));
  return file;
}

/** Obsidian has no API for these settings, so this reads the file that its Daily notes plugin keeps. */
async function dailyNoteSettings(app: App): Promise<{ folder?: string; format?: string; template?: string }> {
  const path = normalizePath(`${app.vault.configDir}/daily-notes.json`);
  return (await app.vault.adapter.exists(path)) ? JSON.parse(await app.vault.adapter.read(path)) : {};
}

/** Fills in a daily note template the way Obsidian does. */
async function fillTemplate(app: App, template: string | undefined, title: string) {
  if (!template) return '';
  const path = normalizePath(template);
  const file = app.vault.getFileByPath(path) ?? app.vault.getFileByPath(`${path}.md`);
  if (!file) return '';
  const content = await app.vault.read(file);
  return content
    .replace(/{{title}}/gi, () => title)
    .replace(/{{(date|time)(?::(.*?))?}}/gi, (_, kind: string, format?: string) =>
      now().format(format || (kind.toLowerCase() === 'date' ? 'YYYY-MM-DD' : 'HH:mm')),
    );
}

async function createNote(app: App, path: string, content: string) {
  const folder = path.split('/').slice(0, -1).join('/');
  if (folder && !app.vault.getFolderByPath(folder)) await app.vault.createFolder(folder);
  return app.vault.create(path, content);
}
