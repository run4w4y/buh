import type { DslWorkerInstance } from './protocol.ts'

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module

export class DslWorker implements DslWorkerInstance {
  constructor()
  free(): void
  set_context_json: DslWorkerInstance['set_context_json']
  open_doc_json: DslWorkerInstance['open_doc_json']
  update_doc_config_json: DslWorkerInstance['update_doc_config_json']
  apply_changes: DslWorkerInstance['apply_changes']
  replace_doc: DslWorkerInstance['replace_doc']
  close_doc: DslWorkerInstance['close_doc']
  hover: DslWorkerInstance['hover']
  complete: DslWorkerInstance['complete']
  format: DslWorkerInstance['format']
}

export default function init(
  moduleOrPath?:
    | { module_or_path: InitInput | Promise<InitInput> }
    | InitInput
    | Promise<InitInput>,
): Promise<unknown>
