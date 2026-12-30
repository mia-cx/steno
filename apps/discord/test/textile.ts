import { vi } from 'vitest'

/** Textile's module, with somebody's Steno behind it that tests can turn off. */
export const agents = {
  deliver: vi.fn<(name: string, event: unknown) => Promise<'taken' | 'refused' | 'offline'>>(),
}
