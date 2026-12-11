import type { DslWorkerInstance, WorkerRequest, WorkerResponse } from './protocol.ts'

const isWorkerRequest = (data: unknown): data is WorkerRequest =>
  typeof data === 'object' &&
  data !== null &&
  'type' in data &&
  typeof (data as { type: unknown }).type === 'string'

const requestRpcId = (data: WorkerRequest): number | null => ('id' in data ? data.id : null)

const errorMessage = (err: unknown): string => (err instanceof Error ? err.message : String(err))

export const createWorkerMessageHandler = (
  loadWorker: () => Promise<DslWorkerInstance>,
  postMessage: (message: WorkerResponse) => void,
): ((data: unknown) => Promise<void>) => {
  let queue = Promise.resolve()

  const processMessage = async (data: WorkerRequest): Promise<void> => {
    let worker: DslWorkerInstance

    try {
      worker = await loadWorker()
    } catch (err) {
      const rpcId = requestRpcId(data)
      if (rpcId !== null) {
        postMessage({ type: 'reply', id: rpcId, payload: null })
      }
      postMessage({ type: 'error', message: errorMessage(err) })
      return
    }

    try {
      switch (data.type) {
        case 'set_context': {
          const results = worker.set_context_json(data.json)
          postMessage({ type: 'analysis_batch', results })
          break
        }
        case 'open_doc': {
          const result = worker.open_doc_json(data.json)
          postMessage({ type: 'analysis', result })
          break
        }
        case 'update_doc_config': {
          const result = worker.update_doc_config_json(data.json)
          if (result) {
            postMessage({ type: 'analysis', result })
          }
          break
        }
        case 'apply_changes': {
          const result = worker.apply_changes(data.doc_id, data.rev, data.changes)
          if (result) {
            postMessage({ type: 'analysis', result })
          }
          break
        }
        case 'replace_doc': {
          const result = worker.replace_doc(data.doc_id, data.rev, data.text)
          if (result) {
            postMessage({ type: 'analysis', result })
          }
          break
        }
        case 'close_doc': {
          worker.close_doc(data.doc_id)
          break
        }
        case 'hover': {
          const payload = worker.hover(data.doc_id, data.offset) ?? null
          postMessage({ type: 'reply', id: data.id, payload })
          break
        }
        case 'complete': {
          const payload = worker.complete(data.doc_id, data.offset)
          postMessage({ type: 'reply', id: data.id, payload })
          break
        }
        case 'format': {
          const payload = worker.format(data.doc_id) ?? null
          postMessage({ type: 'reply', id: data.id, payload })
          break
        }
      }
    } catch (err) {
      const rpcId = requestRpcId(data)
      if (rpcId !== null) {
        postMessage({ type: 'reply', id: rpcId, payload: null })
      }
      postMessage({ type: 'error', message: errorMessage(err) })
    }
  }

  return (data: unknown): Promise<void> => {
    if (!isWorkerRequest(data)) {
      return queue
    }

    queue = queue.then(() => processMessage(data))
    return queue
  }
}
