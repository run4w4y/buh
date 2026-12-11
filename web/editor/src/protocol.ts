export type EditorLanguage = 'dsl' | 'json' | 'yaml' | 'plain'

export type EditorDocKind = 'bundle' | 'rule-set'

export interface EditorIdeConfig {
  readonly kind: EditorDocKind
  readonly canonical_id?: string | null
  readonly target_capabilities?: unknown
}

export interface EditorQuickFix {
  readonly title: string
  readonly from: number
  readonly to: number
  readonly replacement: string
}

export interface DiagnosticNote {
  readonly line: number
  readonly column: number
  readonly label: string
}

export interface EditorDiagnostic {
  readonly line: number
  readonly column: number
  readonly end_line?: number | null
  readonly end_column?: number | null
  readonly from?: number | null
  readonly to?: number | null
  readonly is_warning?: boolean
  readonly message: string
  readonly help?: string | null
  readonly secondary?: DiagnosticNote | null
  readonly fixes?: readonly EditorQuickFix[]
}

export interface MountConfig {
  readonly language?: EditorLanguage
  readonly value?: string
  readonly read_only?: boolean
  readonly placeholder?: string
  readonly aria_label?: string
  readonly external_history?: boolean
  readonly worker_url?: string | null
  readonly ide?: EditorIdeConfig | null
  readonly diagnostics?: readonly EditorDiagnostic[]
}

export interface SyncCommand {
  readonly type: 'sync'
  readonly value: string
  readonly ack_rev?: number | null
  readonly ide?: EditorIdeConfig | null
  readonly diagnostics?: readonly EditorDiagnostic[]
}

export interface ApplyFixCommand {
  readonly type: 'apply_fix'
  readonly from: number
  readonly to: number
  readonly replacement: string
}

export interface FormatCommand {
  readonly type: 'format'
}

export interface OpenSearchCommand {
  readonly type: 'open_search'
}

export interface RevealLineCommand {
  readonly type: 'reveal_line'
  readonly start_line?: number
  readonly end_line?: number
}

export interface DestroyCommand {
  readonly type: 'destroy'
}

export type EditorCommand =
  | SyncCommand
  | ApplyFixCommand
  | FormatCommand
  | OpenSearchCommand
  | RevealLineCommand
  | DestroyCommand

export type EditorEvent =
  | {
      readonly type: 'change'
      readonly value: string
      readonly rev: number
    }
  | {
      readonly type: 'analysis'
      readonly diagnostics: readonly EditorDiagnostic[]
      readonly rule_count: number
      readonly include_count: number
      readonly matcher_count: number
      readonly error_count: number
      readonly warning_count: number
    }
  | { readonly type: 'undo' }
  | { readonly type: 'redo' }

export interface MountedEditor {
  readonly handle: (msg: EditorCommand | null | undefined) => void
  readonly destroy: () => void
}

export interface WorkerTextChange {
  readonly from: number
  readonly to: number
  readonly insert: string
}

export interface WorkerTextEdit {
  readonly from: number
  readonly to: number
  readonly insert: string
}

export interface WorkerAnalysisResult {
  readonly doc_id: number
  readonly rev: number
  readonly diagnostics: readonly EditorDiagnostic[]
  readonly rule_count: number
  readonly include_count: number
  readonly matcher_count: number
  readonly error_count: number
  readonly warning_count: number
}

export interface WorkerHover {
  readonly from: number
  readonly to: number
  readonly markdown: string
}

export interface WorkerCompletion {
  readonly label: string
  readonly kind: string
  readonly detail: string
  readonly insert_text: string
  readonly from: number
  readonly to: number
  readonly additional_edits?: readonly WorkerTextEdit[]
}

export interface WorkerFormatResult {
  readonly changed: boolean
  readonly text: string
}

export interface WorkerOpenDocPayload {
  readonly doc_id: number
  readonly kind: EditorDocKind
  readonly canonical_id: string | null
  readonly target_capabilities: unknown
  readonly text: string
  readonly rev: number
}

export interface WorkerDocConfigPayload {
  readonly doc_id: number
  readonly kind: EditorDocKind
  readonly canonical_id: string | null
  readonly target_capabilities: unknown
}

export type WorkerRpcPayload = WorkerHover | readonly WorkerCompletion[] | WorkerFormatResult | null

export type WorkerRequest =
  | { readonly type: 'set_context'; readonly json: string }
  | { readonly type: 'open_doc'; readonly json: string }
  | { readonly type: 'update_doc_config'; readonly json: string }
  | {
      readonly type: 'apply_changes'
      readonly doc_id: number
      readonly rev: number
      readonly changes: readonly WorkerTextChange[]
    }
  | {
      readonly type: 'replace_doc'
      readonly doc_id: number
      readonly rev: number
      readonly text: string
    }
  | { readonly type: 'close_doc'; readonly doc_id: number }
  | {
      readonly type: 'hover'
      readonly id: number
      readonly doc_id: number
      readonly offset: number
    }
  | {
      readonly type: 'complete'
      readonly id: number
      readonly doc_id: number
      readonly offset: number
    }
  | { readonly type: 'format'; readonly id: number; readonly doc_id: number }

export type WorkerResponse =
  | { readonly type: 'analysis'; readonly result: WorkerAnalysisResult }
  | { readonly type: 'analysis_batch'; readonly results: readonly WorkerAnalysisResult[] }
  | { readonly type: 'reply'; readonly id: number; readonly payload: WorkerRpcPayload }
  | { readonly type: 'error'; readonly message: string }

export interface DslWorkerInstance {
  set_context_json: (json: string) => WorkerAnalysisResult[]
  open_doc_json: (json: string) => WorkerAnalysisResult
  update_doc_config_json: (json: string) => WorkerAnalysisResult | null | undefined
  apply_changes: (
    docId: number,
    rev: number,
    changes: readonly WorkerTextChange[],
  ) => WorkerAnalysisResult | null | undefined
  replace_doc: (docId: number, rev: number, text: string) => WorkerAnalysisResult | null | undefined
  close_doc: (docId: number) => void
  hover: (docId: number, utf16Offset: number) => WorkerHover | null | undefined
  complete: (docId: number, utf16Offset: number) => WorkerCompletion[]
  format: (docId: number) => WorkerFormatResult | null | undefined
}
