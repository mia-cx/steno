import { Notice, Plugin, PluginSettingTab, type ObsidianProtocolData, type SettingDefinitionItem } from 'obsidian';
import { addToDailyNote, createMemo, insert, openNote } from './notes';
import { findPlace, insertion, placeAt, type Place } from './place';

const DEFAULT_SETTINGS = { folder: 'Memos' };

// Both live in this device's own storage, because Steno sends a Memo to the device it was spoken on.
const SAVED_IDS = 'steno-saved-ids';
const PLACE = 'steno-place';

const SAVED_IDS_LIMIT = 500;
/** After this long, a Memo at the cursor is a new one and not the one that the button started. */
const PLACE_LIFETIME_MS = 60 * 60 * 1000;

export default class StenoPlugin extends Plugin {
  settings = DEFAULT_SETTINGS;
  /** Links are handled one by one, so the same link twice in a row can't add its text twice. */
  private queue = Promise.resolve();

  async onload() {
    const saved: Partial<typeof DEFAULT_SETTINGS> | null = await this.loadData();
    this.settings = { ...DEFAULT_SETTINGS, ...saved };
    this.addSettingTab(new StenoSettingTab(this.app, this));

    const start = () => this.startMemo();
    this.addRibbonIcon('mic', 'Record a Memo', start);
    this.addCommand({ id: 'record-memo', name: 'Record a Memo', icon: 'mic', callback: start });

    this.registerObsidianProtocolHandler('steno', (link) => {
      this.queue = this.queue.then(() => this.receive(link));
    });
  }

  private startMemo() {
    const note = openNote(this.app);
    const place = note && placeAt(note.file.path, note.editor.getValue(), cursorOffset(note));
    this.app.saveLocalStorage(PLACE, place);
    window.open('steno://memo?to=cursor');
  }

  private async receive(link: ObsidianProtocolData) {
    const { id, to, text } = link;
    if (!id || !text) {
      new Notice('This link has no Memo in it.');
      return;
    }

    const savedIds: string[] = this.app.loadLocalStorage(SAVED_IDS) ?? [];
    if (!savedIds.includes(id)) {
      try {
        const file = await this.save(to, text.replace(/\r\n?/g, '\n'));
        this.app.saveLocalStorage(SAVED_IDS, [...savedIds, id].slice(-SAVED_IDS_LIMIT));
        new Notice(`Memo added to ${file.basename}.`);
      } catch (error) {
        console.error('Steno: could not save a Memo', error);
        new Notice('Could not add the Memo. It is still in Steno.');
        return;
      }
    }

    // Any website can open an obsidian:// link, so the answer only ever goes to Steno.
    const answer = link['x-success'];
    if (answer?.startsWith('steno://')) window.open(answer);
  }

  private async save(to: string | undefined, text: string) {
    if (to === 'daily') return addToDailyNote(this.app, text);
    const file = to === 'cursor' ? await this.addAtCursor(text) : null;
    return file ?? createMemo(this.app, this.settings.folder, text);
  }

  /** Uses the place where the Memo was started, or else the cursor. Returns null when there is neither. */
  private async addAtCursor(text: string) {
    const place: Place | null = this.app.loadLocalStorage(PLACE);
    if (place && Date.now() - place.time < PLACE_LIFETIME_MS) {
      const file = this.app.vault.getFileByPath(place.path);
      if (file) await insert(this.app, file, (content) => insertion(content, findPlace(content, place), text));
      this.app.saveLocalStorage(PLACE, null);
      return file;
    }

    const note = openNote(this.app);
    if (note) await insert(this.app, note.file, (content) => insertion(content, cursorOffset(note), text));
    return note?.file ?? null;
  }
}

/** The end of the selection, so that a Memo never replaces selected text. */
function cursorOffset({ editor }: NonNullable<ReturnType<typeof openNote>>) {
  return editor.posToOffset(editor.getCursor('to'));
}

class StenoSettingTab extends PluginSettingTab {
  getSettingDefinitions(): SettingDefinitionItem[] {
    return [{ name: 'Folder for new Memos', control: { type: 'folder', key: 'folder', includeRoot: true } }];
  }
}
