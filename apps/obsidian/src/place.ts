import { getFrontMatterInfo } from 'obsidian';

/** How much text around the cursor is remembered, to find the place again after the note changes. */
const CONTEXT_LENGTH = 64;

/** A spot in a note, with the text around it. */
export type Place = ReturnType<typeof placeAt>;

export function placeAt(path: string, content: string, offset: number) {
  return {
    path,
    offset,
    before: content.slice(Math.max(0, offset - CONTEXT_LENGTH), offset),
    after: content.slice(offset, offset + CONTEXT_LENGTH),
    time: Date.now(),
  };
}

/** Finds a remembered place in a note that may have changed. Falls back to the end of the note. */
export function findPlace(content: string, { offset, before, after }: Place) {
  const start = offset - before.length;
  const both = nearest(content, before + after, start);
  if (both >= 0) return both + before.length;

  const behind = before ? nearest(content, before, start) : -1;
  if (behind >= 0) return behind + before.length;

  const ahead = after ? nearest(content, after, offset) : -1;
  return ahead >= 0 ? ahead : content.length;
}

function nearest(content: string, part: string, offset: number) {
  const next = content.indexOf(part, offset);
  const previous = content.lastIndexOf(part, offset);
  if (next < 0 || previous < 0) return Math.max(next, previous);
  return offset - previous <= next - offset ? previous : next;
}

/** Text to insert at an offset. It stays out of the note's properties, where it would break them. */
export function insertion(content: string, offset: number, text: string) {
  const { contentStart } = getFrontMatterInfo(content);
  if (!contentStart || offset > contentStart) return { at: offset, text };
  const needsNewLine = content[contentStart - 1] !== '\n';
  return { at: contentStart, text: needsNewLine ? `\n${text}` : text };
}

/** Text to add at the end of a note, after a blank line. */
export function ending(content: string, text: string) {
  const gap = !content || content.endsWith('\n\n') ? '' : content.endsWith('\n') ? '\n' : '\n\n';
  return { at: content.length, text: `${gap}${text}\n` };
}
