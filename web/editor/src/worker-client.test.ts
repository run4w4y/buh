import { describe, expect, it, vi } from 'vitest'

import type { WorkerAnalysisResult, WorkerRequest, WorkerResponse } from './protocol.ts'
import { DslWorkerClient, type WorkerPort } from './worker-client.ts'

class FakeWorker implements WorkerPort {
  private messageHandler: ((data: unknown) => void) | null = null
  private errorHandler: ((message: string) => void) | null = null
  readonly posted: WorkerRequest[] = []
  terminated = false
  readonly url: string

  constructor(url: string) {
    this.url = url
  }

  onMessage(handler: (data: unknown) => void): void {
    this.messageHandler = handler
  }

  onError(handler: (message: string) => void): void {
    this.errorHandler = handler
  }

  postMessage(message: WorkerRequest): void {
    this.posted.push(message)
  }

  terminate(): void {
    this.terminated = true
  }

  emit(response: WorkerResponse): void {
    this.messageHandler?.(response)
  }

  fail(message: string): void {
    this.errorHandler?.(message)
  }
}

const sampleAnalysis = (docId: number, rev: number): WorkerAnalysisResult => ({
  doc_id: docId,
  rev,
  diagnostics: [],
  rule_count: 1,
  include_count: 0,
  matcher_count: 1,
  error_count: 0,
  warning_count: 0,
})

describe('DslWorkerClient', () => {
  it('replays cached context on worker spawn and routes analysis_batch to document listeners', () => {
    const workers: FakeWorker[] = []
    const client = new DslWorkerClient((url) => {
      const w = new FakeWorker(url)
      workers.push(w)
      return w
    })

    client.setContext('/worker.js', '{"bundles":[]}')
    expect(workers).toHaveLength(0)

    const doc1 = client.allocDocId()
    const doc2 = client.allocDocId()
    const seen1: WorkerAnalysisResult[] = []
    const seen2: WorkerAnalysisResult[] = []

    client.openDoc('/worker.js', doc1, { kind: 'bundle' }, '* => direct', 0, (res) => {
      seen1.push(res)
    })
    client.openDoc('/worker.js', doc2, { kind: 'rule-set' }, 'domain:example.com', 0, (res) => {
      seen2.push(res)
    })

    expect(workers).toHaveLength(1)
    const worker = workers[0]!
    expect(worker.posted[0]).toEqual({ type: 'set_context', json: '{"bundles":[]}' })
    expect(worker.posted[1]?.type).toBe('open_doc')
    expect(worker.posted[2]?.type).toBe('open_doc')

    worker.emit({
      type: 'analysis_batch',
      results: [sampleAnalysis(doc1, 0), sampleAnalysis(doc2, 0)],
    })

    expect(seen1).toEqual([sampleAnalysis(doc1, 0)])
    expect(seen2).toEqual([sampleAnalysis(doc2, 0)])
  })

  it('correlates concurrent RPC replies and settles pending calls to null on worker error', async () => {
    const workers: FakeWorker[] = []
    const client = new DslWorkerClient((url) => {
      const w = new FakeWorker(url)
      workers.push(w)
      return w
    })

    const docId = client.allocDocId()
    client.openDoc('/worker.js', docId, { kind: 'bundle' }, '* => proxy', 0, () => {})
    const worker = workers[0]!

    const hoverPromise = client.hover(docId, 2)
    const formatPromise = client.format(docId)

    const hoverReq = worker.posted.find((m) => m.type === 'hover')
    const formatReq = worker.posted.find((m) => m.type === 'format')
    expect(hoverReq?.type).toBe('hover')
    expect(formatReq?.type).toBe('format')

    if (hoverReq?.type === 'hover') {
      worker.emit({
        type: 'reply',
        id: hoverReq.id,
        payload: { from: 0, to: 1, markdown: '**wildcard**' },
      })
    }

    expect(await hoverPromise).toEqual({ from: 0, to: 1, markdown: '**wildcard**' })

    const errSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    try {
      worker.fail('wasm trap')
      expect(await formatPromise).toBeNull()
    } finally {
      errSpy.mockRestore()
    }
  })

  it('terminates the previous worker when workerUrl changes', () => {
    const workers: FakeWorker[] = []
    const client = new DslWorkerClient((url) => {
      const w = new FakeWorker(url)
      workers.push(w)
      return w
    })

    const docId = client.allocDocId()
    client.openDoc('/worker-v1.js', docId, { kind: 'bundle' }, '', 0, () => {})
    client.openDoc('/worker-v2.js', docId, { kind: 'bundle' }, '', 1, () => {})

    expect(workers).toHaveLength(2)
    expect(workers[0]?.terminated).toBe(true)
    expect(workers[1]?.terminated).toBe(false)
  })
})
