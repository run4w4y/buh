import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vite'

const root = fileURLToPath(new URL('.', import.meta.url))

export default defineConfig({
  root,
  publicDir: false,
  build: {
    target: 'es2022',
    outDir: resolve(root, 'dist'),
    emptyOutDir: true,
    minify: true,
    lib: {
      entry: resolve(root, 'src/floating.ts'),
      formats: ['es'],
      fileName: () => 'floating.bundle.js',
    },
    rolldownOptions: {
      output: {
        codeSplitting: false,
        minify: true,
      },
    },
  },
})
