import { defineConfig } from 'vitest/config'

// Textile adds the textile module when it runs the bot, so tests run against a small fake.
export default defineConfig({
  resolve: { alias: { textile: new URL('./test/textile.ts', import.meta.url).pathname } },
})
