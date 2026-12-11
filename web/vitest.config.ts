import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: {
    include: ['editor/src/**/*.test.ts', 'floating/src/**/*.test.ts'],
    exclude: ['**/node_modules/**', '**/dist/**'],
    environment: 'node',
  },
})
