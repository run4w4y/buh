import type {
  EditorIdeConfig,
  WorkerAnalysisResult,
  WorkerCompletion,
  WorkerDocConfigPayload,
  WorkerFormatResult,
  WorkerHover,
  WorkerOpenDocPayload,
  WorkerRequest,
  WorkerResponse,
  WorkerRpcPayload,
  WorkerTextChange,
} from './protocol.ts'

export interface WorkerPort {
  onMessage: (handler: (data: unknown) => void) => void
  onError: (handler: (message: string) => void) => void
  postMessage: (message: WorkerRequest) => void
  terminate: () => void
}

type AnalysisListener = (result: WorkerAnalysisResult) => void

type RpcResolver = (payload: WorkerRpcPayload) => void

type WorkerFactory = (url: string) => WorkerPort

const isWorkerResponse = (data: unknown): data is WorkerResponse =>
  typeof data === 'object' &&
  data !== null &&
  'type' in data &&
  typeof (data as { type: unknown }).type === 'string'

const defaultWorkerFactory: WorkerFactory = (url) => {
  const worker = new Worker(url, { type: 'module' })
  return {
    onMessage: (handler) => {
      worker.onmessage = ({ data }) => {
        handler(data)
      }
    },
    onError: (handler) => {
      worker.onerror = (evt) => {
        handler(evt.message || String(evt))
      }
    },
    postMessage: (message) => {
      worker.postMessage(message)
    },
    terminate: () => {
      worker.terminate()
    },
  }
}

export class DslWorkerClient {
  private worker: WorkerPort | null = null
  private workerUrl: string | null = null
  private nextDocId = 1
  private nextRpcId = 1
  private readonly pendingRpc = new Map<number, RpcResolver>()
  private readonly listeners = new Map<number, AnalysisListener>()
  private latestContextJson: string | null = null
  private readonly createWorker: WorkerFactory

  constructor(createWorker: WorkerFactory = defaultWorkerFactory) {
    this.createWorker = createWorker
  }

  private ensureWorker(workerUrl: string): WorkerPort | null {
    if (!workerUrl) {
      return null
    }

    if (this.worker && this.workerUrl === workerUrl) {
      return this.worker
    }

    if (this.worker) {
      this.worker.terminate()
      this.worker = null
    }

    this.workerUrl = workerUrl
    const worker = this.createWorker(workerUrl)

    worker.onMessage((data) => {
      if (!isWorkerResponse(data)) {
        return
      }

      if (data.type === 'analysis') {
        const cb = this.listeners.get(data.result.doc_id)
        cb?.(data.result)
      } else if (data.type === 'analysis_batch') {
        for (const result of data.results) {
          const cb = this.listeners.get(result.doc_id)
          cb?.(result)
        }
      } else if (data.type === 'reply') {
        const resolve = this.pendingRpc.get(data.id)
        if (resolve) {
          this.pendingRpc.delete(data.id)
          resolve(data.payload)
        }
      } else if (data.type === 'error') {
        console.error('[buh-dsl-worker]', data.message)
      }
    })

    worker.onError((message) => {
      console.error('[buh-dsl-worker] runtime error:', message)
      for (const resolve of this.pendingRpc.values()) {
        resolve(null)
      }
      this.pendingRpc.clear()
    })

    this.worker = worker

    if (this.latestContextJson) {
      worker.postMessage({ type: 'set_context', json: this.latestContextJson })
    }

    return worker
  }

  setContext(workerUrl: string, contextJson: string): void {
    this.latestContextJson = contextJson

    if (this.worker) {
      this.worker.postMessage({ type: 'set_context', json: contextJson })
    } else if (workerUrl) {
      this.workerUrl = workerUrl
    }
  }

  allocDocId(): number {
    return this.nextDocId++
  }

  openDoc(
    workerUrl: string,
    docId: number,
    ideConfig: EditorIdeConfig,
    text: string,
    rev: number,
    onAnalysis: AnalysisListener,
  ): void {
    this.listeners.set(docId, onAnalysis)
    const worker = this.ensureWorker(workerUrl)

    if (!worker) {
      return
    }

    const payload: WorkerOpenDocPayload = {
      doc_id: docId,
      kind: ideConfig.kind || 'bundle',
      canonical_id: ideConfig.canonical_id ?? null,
      target_capabilities: ideConfig.target_capabilities ?? null,
      text,
      rev,
    }

    worker.postMessage({ type: 'open_doc', json: JSON.stringify(payload) })
  }

  updateDocConfig(docId: number, ideConfig: EditorIdeConfig): void {
    if (!this.worker) {
      return
    }

    const payload: WorkerDocConfigPayload = {
      doc_id: docId,
      kind: ideConfig.kind || 'bundle',
      canonical_id: ideConfig.canonical_id ?? null,
      target_capabilities: ideConfig.target_capabilities ?? null,
    }

    this.worker.postMessage({
      type: 'update_doc_config',
      json: JSON.stringify(payload),
    })
  }

  applyChanges(docId: number, rev: number, changes: readonly WorkerTextChange[]): void {
    if (!this.worker) {
      return
    }

    this.worker.postMessage({ type: 'apply_changes', doc_id: docId, rev, changes })
  }

  replaceDoc(docId: number, rev: number, text: string): void {
    if (!this.worker) {
      return
    }

    this.worker.postMessage({ type: 'replace_doc', doc_id: docId, rev, text })
  }

  closeDoc(docId: number): void {
    this.listeners.delete(docId)

    if (this.worker) {
      this.worker.postMessage({ type: 'close_doc', doc_id: docId })
    }
  }

  private rpc<T extends WorkerRpcPayload>(
    buildRequest: (id: number) => WorkerRequest,
  ): Promise<T | null> {
    if (!this.worker) {
      return Promise.resolve(null)
    }

    const id = this.nextRpcId++
    const worker = this.worker

    return new Promise((resolve) => {
      this.pendingRpc.set(id, (payload) => {
        resolve(payload as T | null)
      })
      worker.postMessage(buildRequest(id))
    })
  }

  hover(docId: number, offset: number): Promise<WorkerHover | null> {
    return this.rpc<WorkerHover>((id) => ({ type: 'hover', id, doc_id: docId, offset }))
  }

  complete(docId: number, offset: number): Promise<readonly WorkerCompletion[] | null> {
    return this.rpc<readonly WorkerCompletion[]>((id) => ({
      type: 'complete',
      id,
      doc_id: docId,
      offset,
    }))
  }

  format(docId: number): Promise<WorkerFormatResult | null> {
    return this.rpc<WorkerFormatResult>((id) => ({ type: 'format', id, doc_id: docId }))
  }
}

declare global {
  interface Window {
    __buhDslWorkerClient?: DslWorkerClient
  }
}

export const getDslWorkerClient = (): DslWorkerClient => {
  if (!window.__buhDslWorkerClient) {
    window.__buhDslWorkerClient = new DslWorkerClient()
  }
  return window.__buhDslWorkerClient
}
