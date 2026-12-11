import { describe, expect, it } from 'vitest'

import type {
  DslWorkerInstance,
  WorkerAnalysisResult,
  WorkerResponse,
  WorkerTextChange,
} from './protocol.ts'
import { createWorkerMessageHandler } from './worker-runtime.ts'

const makeAnalysis = (docId: number, rev: number): WorkerAnalysisResult => ({
  doc_id: docId,
  rev,
  diagnostics: [],
  rule_count: 1,
  include_count: 0,
  matcher_count: 1,
  error_count: 0,
  warning_count: 0,
})

const makeFakeDslWorker = (
  overrides: Partial<DslWorkerInstance> = {},
): DslWorkerInstance & { readonly calls: string[] } => {
  const calls: string[] = []
  return {
    calls,
    set_context_json: () => {
      calls.push('set_context')
      return [makeAnalysis(1, 0)]
    },
    open_doc_json: () => {
      calls.push('open_doc')
      return makeAnalysis(1, 0)
    },
    update_doc_config_json: () => {
      calls.push('update_doc_config')
      return makeAnalysis(1, 0)
    },
    apply_changes: (docId: number, rev: number, _changes: readonly WorkerTextChange[]) => {
      calls.push(`apply_changes:${docId}:${rev}`)
      return makeAnalysis(docId, rev)
    },
    replace_doc: (docId: number, rev: number) => {
      calls.push(`replace_doc:${docId}:${rev}`)
      return makeAnalysis(docId, rev)
    },
    close_doc: (docId: number) => {
      calls.push(`close_doc:${docId}`)
    },
    hover: () => {
      calls.push('hover')
      return { from: 0, to: 3, markdown: 'hover doc' }
    },
    complete: () => {
      calls.push('complete')
      return []
    },
    format: () => {
      calls.push('format')
      return { changed: true, text: '* => proxy\n' }
    },
    ...overrides,
  }
}

describe('createWorkerMessageHandler', () => {
  it('serializes incoming messages in FIFO order after async initialization', async () => {
    const fake = makeFakeDslWorker()
    let resolveReady!: (worker: DslWorkerInstance) => void
    const ready = new Promise<DslWorkerInstance>((resolve) => {
      resolveReady = resolve
    })

    const posted: WorkerResponse[] = []
    const handle = createWorkerMessageHandler(
      () => ready,
      (msg) => {
        posted.push(msg)
      },
    )

    const p1 = handle({ type: 'open_doc', json: '{}' })
    const p2 = handle({
      type: 'apply_changes',
      doc_id: 1,
      rev: 1,
      changes: [{ from: 0, to: 0, insert: 'a' }],
    })
    const p3 = handle({ type: 'format', id: 7, doc_id: 1 })

    resolveReady(fake)
    await Promise.all([p1, p2, p3])

    expect(fake.calls).toEqual(['open_doc', 'apply_changes:1:1', 'format'])
    expect(posted).toEqual([
      { type: 'analysis', result: makeAnalysis(1, 0) },
      { type: 'analysis', result: makeAnalysis(1, 1) },
      { type: 'reply', id: 7, payload: { changed: true, text: '* => proxy\n' } },
    ])
  })

  it('replies null and emits error when initialization fails', async () => {
    const posted: WorkerResponse[] = []
    const handle = createWorkerMessageHandler(
      () => Promise.reject(new Error('wasm load failed')),
      (msg) => {
        posted.push(msg)
      },
    )

    await handle({ type: 'hover', id: 3, doc_id: 1, offset: 0 })

    expect(posted).toEqual([
      { type: 'reply', id: 3, payload: null },
      { type: 'error', message: 'wasm load failed' },
    ])
  })

  it('replies null and emits error when a worker method throws', async () => {
    const fake = makeFakeDslWorker({
      complete: () => {
        throw new Error('panic in wasm')
      },
    })
    const posted: WorkerResponse[] = []
    const handle = createWorkerMessageHandler(
      () => Promise.resolve(fake),
      (msg) => {
        posted.push(msg)
      },
    )

    await handle({ type: 'complete', id: 9, doc_id: 1, offset: 4 })

    expect(posted).toEqual([
      { type: 'reply', id: 9, payload: null },
      { type: 'error', message: 'panic in wasm' },
    ])
  })
})
