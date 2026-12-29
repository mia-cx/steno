/** The part of Obsidian's API that the plugin uses, kept in memory. */
import moment from 'moment';

export { moment };

export class TFile {
  constructor(readonly path: string) {}
  get basename() {
    return this.path.replace(/^.*\//, '').replace(/\.md$/, '');
  }
}

export class TFolder {
  constructor(readonly path: string) {}
}

export class Vault {
  readonly configDir = '.obsidian';
  private files = new Map<string, { file: TFile; content: string }>();
  private folders = new Map([['/', new TFolder('/')]]);

  /** The daily note settings live here, outside the notes. */
  readonly config = new Map<string, string>();
  readonly adapter = {
    exists: async (path: string) => this.config.has(path),
    read: async (path: string) => this.config.get(path) ?? '',
  };

  get notes() {
    return Object.fromEntries([...this.files].map(([path, { content }]) => [path, content]));
  }
  getFileByPath(path: string) {
    return this.files.get(path)?.file ?? null;
  }
  getFolderByPath(path: string) {
    return this.folders.get(path) ?? null;
  }
  getAbstractFileByPath(path: string) {
    return this.getFileByPath(path) ?? this.getFolderByPath(path);
  }
  async createFolder(path: string) {
    if (this.folders.has(path)) throw new Error('Folder already exists.');
    path.split('/').forEach((_, index, parts) => {
      const parent = parts.slice(0, index + 1).join('/');
      this.folders.set(parent, new TFolder(parent));
    });
  }
  async create(path: string, content: string) {
    if (this.files.has(path)) throw new Error('File already exists.');
    const folder = path.split('/').slice(0, -1).join('/');
    if (folder && !this.folders.has(folder)) throw new Error('Folder does not exist.');
    const file = new TFile(path);
    this.files.set(path, { file, content });
    return file;
  }
  async read(file: TFile) {
    return this.files.get(file.path)?.content ?? '';
  }
  async process(file: TFile, change: (content: string) => string) {
    const content = change(await this.read(file));
    this.files.set(file.path, { file, content });
    return content;
  }
  delete(path: string) {
    this.files.delete(path);
  }
}

type Position = { line: number; ch: number };

class Editor {
  private cursor = 0;
  constructor(private content: string) {}

  getValue() {
    return this.content;
  }
  getCursor() {
    return this.offsetToPos(this.cursor);
  }
  setCursor(position: Position) {
    this.cursor = this.posToOffset(position);
  }
  offsetToPos(offset: number) {
    const lines = this.content.slice(0, offset).split('\n');
    return { line: lines.length - 1, ch: lines[lines.length - 1]?.length ?? 0 };
  }
  posToOffset({ line, ch }: Position) {
    return this.content.split('\n').slice(0, line).join('\n').length + (line ? 1 : 0) + ch;
  }
  getRange(from: Position, to: Position) {
    return this.content.slice(this.posToOffset(from), this.posToOffset(to));
  }
  replaceRange(text: string, from: Position, to = from) {
    const [start, end] = [this.posToOffset(from), this.posToOffset(to)];
    this.content = this.content.slice(0, start) + text + this.content.slice(end);
    if (this.cursor > start) this.cursor += text.length - (end - start);
  }
}

export class MarkdownView {
  mode: 'source' | 'preview' = 'source';
  constructor(
    private vault: Vault,
    readonly file: TFile,
    readonly editor: Editor,
  ) {}
  getMode() {
    return this.mode;
  }
  async save() {
    await this.vault.process(this.file, () => this.editor.getValue());
  }
}

export class App {
  readonly vault = new Vault();
  readonly fileManager = { getNewFileParent: () => new TFolder('/') };
  readonly workspace = {
    getMostRecentLeaf: () => (this.view ? { view: this.view } : null),
    getLeavesOfType: () => (this.view ? [{ view: this.view }] : []),
  };
  private view: MarkdownView | null = null;
  private storage = new Map<string, string>();

  /** Opens a note with the cursor where `|` is in its content. */
  async open(path: string, content: string) {
    const cursor = content.indexOf('|');
    const text = content.replace('|', '');
    const file = this.vault.getFileByPath(path) ?? (await this.vault.create(path, text));
    const editor = new Editor(text);
    editor.setCursor(editor.offsetToPos(cursor));
    this.view = new MarkdownView(this.vault, file, editor);
    return this.view;
  }
  close() {
    this.view = null;
  }
  loadLocalStorage(key: string): unknown {
    return JSON.parse(this.storage.get(key) ?? 'null');
  }
  saveLocalStorage(key: string, value: unknown) {
    this.storage.set(key, JSON.stringify(value));
  }
}

type Link = Record<string, string>;

export class Plugin {
  readonly commands: { id: string; callback: () => void }[] = [];
  private handleLink: (link: Link) => void = () => {};
  constructor(readonly app: App) {}

  async loadData(): Promise<unknown> {
    return null;
  }
  addSettingTab() {}
  addRibbonIcon() {}
  addCommand(command: { id: string; callback: () => void }) {
    this.commands.push(command);
  }
  registerObsidianProtocolHandler(_action: string, handler: (link: Link) => void) {
    this.handleLink = handler;
  }
  /** Opens an `obsidian://` link, decoded the way Obsidian does it. */
  openLink(url: string) {
    const [action = '', query = ''] = url.replace('obsidian://', '').split('?');
    const pairs = query.split('&').map((pair) => pair.split('=').map(decodeURIComponent));
    this.handleLink({ action, ...Object.fromEntries(pairs) });
  }
}

export class PluginSettingTab {}

export class Notice {
  static shown: string[] = [];
  constructor(message: string) {
    Notice.shown.push(message);
  }
}

export function normalizePath(path: string) {
  return path.replace(/[\\/]+/g, '/').replace(/^\/|\/$/g, '') || '/';
}

export function getFrontMatterInfo(content: string) {
  return { contentStart: /^---\n[^]*?\n---(\n|$)/.exec(content)?.[0].length ?? 0 };
}
