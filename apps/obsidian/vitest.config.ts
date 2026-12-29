import { defineConfig } from 'vitest/config';

// The obsidian package only holds types, so tests run against a small fake.
export default defineConfig({
  resolve: { alias: { obsidian: new URL('./test/obsidian.ts', import.meta.url).pathname } },
});
