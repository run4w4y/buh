import init, { DslWorker } from './dsl_wasm_worker.js'
import { createWorkerMessageHandler } from './worker-runtime.ts'

declare const self: DedicatedWorkerGlobalScope

const ready = init().then(() => new DslWorker())
const handleMessage = createWorkerMessageHandler(
  () => ready,
  (message) => {
    self.postMessage(message)
  },
)

self.onmessage = ({ data }: MessageEvent<unknown>) => {
  void handleMessage(data)
}
