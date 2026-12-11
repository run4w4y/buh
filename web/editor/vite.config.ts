import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vite'

const root = fileURLToPath(new URL('.', import.meta.url))

export default defineConfig(({ mode }) => {
  const isWorker = mode === 'worker'

  return {
    root,
    publicDir: false,
    build: {
      target: 'es2022',
      outDir: resolve(root, 'dist'),
      emptyOutDir: !isWorker,
      minify: true,
      lib: {
        entry: resolve(root, isWorker ? 'src/worker.ts' : 'src/editor.ts'),
        formats: ['es'],
        fileName: () => (isWorker ? 'worker.js' : 'cm6.bundle.js'),
      },
      rolldownOptions: {
        external: isWorker ? ['./dsl_wasm_worker.js'] : [],
        output: {
          codeSplitting: false,
          minify: true,
        },
      },
    },
  }
})
