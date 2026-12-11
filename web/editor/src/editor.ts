import {
  autocompletion,
  closeBrackets,
  closeBracketsKeymap,
  completionKeymap,
  type Completion,
} from '@codemirror/autocomplete'
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { json } from '@codemirror/lang-json'
import { yaml } from '@codemirror/lang-yaml'
import {
  HighlightStyle,
  bracketMatching,
  indentOnInput,
  syntaxHighlighting,
} from '@codemirror/language'
import { lintGutter, setDiagnostics, type Action, type Diagnostic } from '@codemirror/lint'
import {
  highlightSelectionMatches,
  openSearchPanel,
  search,
  searchKeymap,
} from '@codemirror/search'
import {
  Annotation,
  EditorState,
  type ChangeSpec,
  type Extension,
  type Text,
} from '@codemirror/state'
import {
  EditorView,
  drawSelection,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  hoverTooltip,
  keymap,
  lineNumbers,
  placeholder as placeholderExt,
} from '@codemirror/view'
import { tags } from '@lezer/highlight'
import MarkdownIt from 'markdown-it'

import { buhLanguage } from './buh-lang.ts'
import type {
  EditorDiagnostic,
  EditorEvent,
  EditorLanguage,
  MountConfig,
  MountedEditor,
  SyncCommand,
  WorkerTextChange,
} from './protocol.ts'
import { getDslWorkerClient } from './worker-client.ts'

export const isSafeLinkUrl = (url: string): boolean => {
  const trimmed = url.trim().toLowerCase()
  return trimmed.startsWith('https://') || trimmed.startsWith('http://')
}

export const createMarkdownRenderer = (): InstanceType<typeof MarkdownIt> => {
  const md = new MarkdownIt({
    html: false,
    breaks: false,
    linkify: false,
    typographer: false,
  })

  md.validateLink = isSafeLinkUrl

  const defaultLinkOpen =
    md.renderer.rules.link_open ??
    ((tokens, idx, options, _env, self) => self.renderToken(tokens, idx, options))

  md.renderer.rules.link_open = (tokens, idx, options, env, self) => {
    const token = tokens[idx]
    if (token) {
      token.attrSet('target', '_blank')
      token.attrSet('rel', 'noopener noreferrer')
    }
    return defaultLinkOpen(tokens, idx, options, env, self)
  }

  return md
}

const markdown = createMarkdownRenderer()

const externalSync = Annotation.define<boolean>()

const structuredHighlight = syntaxHighlighting(
  HighlightStyle.define([
    { tag: tags.propertyName, class: 'syntax-keyword' },
    { tag: tags.string, class: 'syntax-value' },
    { tag: tags.number, class: 'syntax-option' },
    { tag: [tags.bool, tags.null], class: 'syntax-action-direct' },
    {
      tag: [tags.brace, tags.squareBracket, tags.punctuation, tags.separator],
      class: 'syntax-punctuation',
    },
    { tag: tags.comment, class: 'syntax-comment' },
  ]),
)

const buhTheme = EditorView.theme({
  '&': {
    height: '100%',
    backgroundColor: 'transparent',
    color: 'var(--foreground)',
    fontFamily: 'var(--font-mono, ui-monospace, SFMono-Regular, Menlo, monospace)',
    fontSize: '0.75rem',
    lineHeight: '1.25rem',
  },
  '&.cm-focused': {
    outline: 'none',
  },
  '.cm-scroller': {
    overflow: 'auto',
    fontFamily: 'inherit',
    lineHeight: 'inherit',
  },
  '.cm-content': {
    padding: '0.625rem 0.75rem',
    caretColor: 'var(--foreground)',
  },
  '.cm-line': {
    padding: '0',
  },
  '.cm-gutters': {
    backgroundColor: 'color-mix(in oklab, var(--muted) 45%, transparent)',
    color: 'var(--muted-foreground)',
    borderRight: '1px solid var(--border)',
    fontSize: '11px',
    fontVariantNumeric: 'tabular-nums',
    userSelect: 'none',
  },
  '.cm-lineNumbers .cm-gutterElement': {
    padding: '0 0.5rem 0 0.625rem',
    minWidth: '2.25rem',
  },
  '.cm-activeLine': {
    backgroundColor: 'color-mix(in oklab, var(--muted) 28%, transparent)',
  },
  '.cm-activeLineGutter': {
    backgroundColor: 'color-mix(in oklab, var(--muted) 55%, transparent)',
    color: 'var(--foreground)',
  },
  '.cm-selectionBackground, &.cm-focused .cm-selectionBackground, ::selection': {
    backgroundColor: 'color-mix(in oklab, var(--primary) 26%, transparent) !important',
  },
  '.cm-selectionMatch': {
    backgroundColor: 'color-mix(in oklab, var(--primary) 16%, transparent)',
    borderRadius: '2px',
  },
  '.cm-searchMatch': {
    backgroundColor: 'color-mix(in oklab, var(--warning) 28%, transparent)',
    outline: '1px solid color-mix(in oklab, var(--warning) 55%, transparent)',
    borderRadius: '2px',
  },
  '.cm-searchMatch.cm-searchMatch-selected': {
    backgroundColor: 'color-mix(in oklab, var(--primary) 38%, transparent)',
    outline: '1px solid var(--primary)',
  },
  '.cm-panels': {
    backgroundColor: 'var(--card)',
    color: 'var(--foreground)',
    borderColor: 'var(--border)',
    fontFamily: 'var(--font-sans)',
    fontSize: '0.75rem',
  },
  '.cm-panels.cm-panels-top': {
    borderBottom: '1px solid var(--border)',
  },
  '.cm-panel.cm-search': {
    padding: '0.45rem 0.65rem',
    display: 'flex',
    flexWrap: 'wrap',
    alignItems: 'center',
    gap: '0.35rem',
  },
  '.cm-panel.cm-search input, .cm-panel.cm-search button': {
    fontSize: '0.75rem',
    lineHeight: '1.2',
  },
  '.cm-panel.cm-search .cm-textfield': {
    backgroundColor: 'var(--background)',
    color: 'var(--foreground)',
    border: '1px solid var(--border)',
    borderRadius: '0.375rem',
    padding: '0.25rem 0.5rem',
    outline: 'none',
  },
  '.cm-panel.cm-search .cm-textfield:focus': {
    borderColor: 'var(--primary)',
  },
  '.cm-panel.cm-search .cm-button': {
    backgroundImage: 'none',
    backgroundColor: 'var(--secondary)',
    color: 'var(--foreground)',
    border: '1px solid var(--border)',
    borderRadius: '0.375rem',
    padding: '0.25rem 0.5rem',
    cursor: 'pointer',
  },
  '.cm-panel.cm-search .cm-button:hover': {
    borderColor: 'var(--primary)',
  },
  '.cm-panel.cm-search label': {
    display: 'inline-flex',
    alignItems: 'center',
    gap: '0.25rem',
    color: 'var(--muted-foreground)',
    fontSize: '11px',
  },
  '.cm-panel.cm-search [name=close]': {
    backgroundColor: 'transparent',
    border: 'none',
    color: 'var(--muted-foreground)',
    cursor: 'pointer',
    marginLeft: 'auto',
  },
  '.cm-cursor, .cm-dropCursor': {
    borderLeftColor: 'var(--foreground)',
  },
  '.cm-placeholder': {
    color: 'color-mix(in oklab, var(--muted-foreground) 70%, transparent)',
  },
  '.cm-tooltip': {
    backgroundColor: 'var(--popover, var(--card))',
    color: 'var(--popover-foreground, var(--foreground))',
    border: '1px solid var(--border)',
    borderRadius: '0.5rem',
    boxShadow: '0 10px 25px -5px rgb(0 0 0 / 0.25)',
    fontSize: '0.75rem',
    overflow: 'hidden',
  },
  '.cm-tooltip-autocomplete > ul > li': {
    padding: '0.25rem 0.5rem',
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: '0.75rem',
  },
  '.cm-tooltip-autocomplete > ul > li[aria-selected]': {
    backgroundColor: 'color-mix(in oklab, var(--primary) 20%, transparent)',
    color: 'var(--foreground)',
  },
  '.cm-completionDetail': {
    color: 'var(--muted-foreground)',
    fontStyle: 'normal',
    fontSize: '11px',
  },
  '.cm-diagnostic': {
    padding: '0.375rem 0.5rem',
    borderLeftWidth: '3px',
  },
  '.cm-diagnostic-error': {
    borderLeftColor: 'var(--destructive)',
  },
  '.cm-diagnostic-warning': {
    borderLeftColor: 'var(--warning)',
  },
  '.cm-diagnosticAction': {
    marginTop: '0.25rem',
    marginRight: '0.25rem',
    padding: '0.125rem 0.45rem',
    borderRadius: '0.375rem',
    border: '1px solid var(--border)',
    backgroundColor: 'var(--secondary)',
    color: 'var(--foreground)',
    fontSize: '11px',
    cursor: 'pointer',
  },
  '.cm-diagnosticAction:hover': {
    backgroundColor: 'color-mix(in oklab, var(--primary) 18%, transparent)',
    borderColor: 'var(--primary)',
  },
  '.cm-lintRange-error': {
    backgroundImage: 'none',
    textDecoration: 'wavy underline var(--syntax-error, var(--destructive))',
    textUnderlineOffset: '2px',
  },
  '.cm-lintRange-warning': {
    backgroundImage: 'none',
    textDecoration: 'wavy underline var(--warning)',
    textUnderlineOffset: '2px',
  },
  '.cm-buh-hover': {
    padding: '0.55rem 0.75rem',
    maxWidth: '28rem',
    maxHeight: '20rem',
    overflowY: 'auto',
    fontFamily: 'var(--font-sans)',
    fontSize: '0.75rem',
    lineHeight: '1.45',
    color: 'var(--foreground)',
  },
  '.cm-buh-hover > :first-child': {
    marginTop: '0',
  },
  '.cm-buh-hover > :last-child': {
    marginBottom: '0',
  },
  '.cm-buh-hover h1, .cm-buh-hover h2, .cm-buh-hover h3, .cm-buh-hover h4': {
    fontSize: '0.8rem',
    fontWeight: '600',
    lineHeight: '1.35',
    margin: '0 0 0.35rem 0',
    color: 'var(--foreground)',
  },
  '.cm-buh-hover p': {
    margin: '0.35rem 0',
    color: 'var(--muted-foreground)',
  },
  '.cm-buh-hover strong': {
    fontWeight: '600',
    color: 'var(--foreground)',
  },
  '.cm-buh-hover em': {
    fontStyle: 'italic',
  },
  '.cm-buh-hover ul, .cm-buh-hover ol': {
    margin: '0.35rem 0',
    paddingLeft: '1.1rem',
    color: 'var(--muted-foreground)',
  },
  '.cm-buh-hover ul': {
    listStyleType: 'disc',
  },
  '.cm-buh-hover ol': {
    listStyleType: 'decimal',
  },
  '.cm-buh-hover li': {
    margin: '0.15rem 0',
  },
  '.cm-buh-hover code': {
    fontFamily: 'var(--font-mono)',
    fontSize: '0.7rem',
    padding: '0.08rem 0.3rem',
    borderRadius: '0.25rem',
    backgroundColor: 'var(--secondary)',
    color: 'var(--foreground)',
  },
  '.cm-buh-hover pre': {
    margin: '0.45rem 0 0 0',
    padding: '0.4rem 0.55rem',
    borderRadius: '0.375rem',
    border: '1px solid var(--border)',
    backgroundColor: 'var(--surface-code, var(--secondary))',
    overflowX: 'auto',
  },
  '.cm-buh-hover pre code': {
    padding: '0',
    backgroundColor: 'transparent',
    fontSize: '0.7rem',
    lineHeight: '1.4',
  },
  '.cm-buh-hover a': {
    color: 'var(--primary)',
    textDecoration: 'underline',
    textUnderlineOffset: '2px',
    wordBreak: 'break-all',
  },
  '.cm-buh-hover hr': {
    border: 'none',
    borderTop: '1px solid var(--border)',
    margin: '0.45rem 0',
  },
  '.cm-buh-hover blockquote': {
    margin: '0.35rem 0',
    paddingLeft: '0.55rem',
    borderLeft: '2px solid var(--destructive)',
    color: 'var(--destructive)',
  },
  '.cm-buh-hover blockquote p': {
    color: 'inherit',
  },
  '.cm-buh-hover table': {
    borderCollapse: 'collapse',
    margin: '0.35rem 0',
    width: '100%',
  },
  '.cm-buh-hover th, .cm-buh-hover td': {
    border: '1px solid var(--border)',
    padding: '0.2rem 0.4rem',
    textAlign: 'left',
  },
  '.cm-buh-diag-msg code, .cm-buh-diag-help code': {
    fontFamily: 'var(--font-mono)',
    fontSize: '0.7rem',
    padding: '0.05rem 0.25rem',
    borderRadius: '0.25rem',
    backgroundColor: 'var(--secondary)',
    color: 'var(--foreground)',
  },
  '.cm-buh-diag-help': {
    color: 'var(--muted-foreground)',
    marginTop: '0.15rem',
    fontSize: '11px',
  },
})

export const resolveDiagnosticRange = (
  doc: Text,
  diag: EditorDiagnostic,
): { readonly from: number; readonly to: number } => {
  if (typeof diag.from === 'number' && typeof diag.to === 'number') {
    const from = Math.max(0, Math.min(diag.from, doc.length))
    const to = Math.max(from, Math.min(diag.to, doc.length))
    return { from, to }
  }

  const lineNo = Math.max(1, Math.min(diag.line || 1, doc.lines))
  const line = doc.line(lineNo)
  const col = Math.max(1, diag.column || 1)
  const from = Math.min(line.from + col - 1, line.to)

  if (diag.end_line != null) {
    const lastLine = doc.line(Math.max(lineNo, Math.min(diag.end_line, doc.lines)))
    return { from, to: lastLine.to }
  }

  const endCol = diag.end_column ? Math.max(col, diag.end_column) : col + 1
  const to = Math.min(line.from + endCol - 1, line.to)

  return { from, to: Math.max(from, to) }
}

export const toCmDiagnostics = (
  doc: Text,
  rawDiags: readonly EditorDiagnostic[] | null | undefined,
): Diagnostic[] =>
  (rawDiags ?? []).map((diag) => {
    const { from, to } = resolveDiagnosticRange(doc, diag)
    const actions: Action[] = (diag.fixes ?? []).map((fix) => ({
      name: fix.title,
      apply: (view) => {
        const safeFrom = Math.max(0, Math.min(fix.from, view.state.doc.length))
        const safeTo = Math.max(safeFrom, Math.min(fix.to, view.state.doc.length))
        view.dispatch({
          changes: { from: safeFrom, to: safeTo, insert: fix.replacement },
        })
        view.focus()
      },
    }))

    return {
      from,
      to,
      severity: diag.is_warning ? 'warning' : 'error',
      message: diag.message,
      renderMessage: () => {
        const wrapper = document.createElement('div')
        const msg = document.createElement('div')
        msg.className = 'cm-buh-diag-msg'
        msg.innerHTML = markdown.renderInline(diag.message || '')
        wrapper.appendChild(msg)

        if (diag.help) {
          const help = document.createElement('div')
          help.className = 'cm-buh-diag-help'
          help.innerHTML = `help: ${markdown.renderInline(diag.help)}`
          wrapper.appendChild(help)
        }

        if (diag.secondary) {
          const note = document.createElement('div')
          note.className = 'cm-buh-diag-help'
          note.textContent = `line ${diag.secondary.line}:${diag.secondary.column} — ${diag.secondary.label}`
          wrapper.appendChild(note)
        }

        return wrapper
      },
      ...(actions.length > 0 ? { actions } : {}),
    }
  })

const languageExtensions = (language: EditorLanguage | undefined): Extension[] => {
  switch (language) {
    case 'json':
      return [json(), structuredHighlight]
    case 'yaml':
      return [yaml(), structuredHighlight]
    case 'plain':
      return []
    case 'dsl':
    default:
      return buhLanguage()
  }
}

export const setWorkerContext = (workerUrl: string, contextJson: string): void => {
  getDslWorkerClient().setContext(workerUrl, contextJson)
}

export const mountEditor = (
  container: HTMLElement,
  config: MountConfig,
  send: (event: EditorEvent) => void,
): MountedEditor => {
  const isReadOnly = Boolean(config.read_only)
  const workerUrl = config.worker_url ?? null
  const ideConfig = config.ide ?? null
  const useWorker =
    !isReadOnly && (config.language ?? 'dsl') === 'dsl' && workerUrl !== null && ideConfig !== null

  const workerClient = useWorker ? getDslWorkerClient() : null
  const docId = workerClient ? workerClient.allocDocId() : null
  let localRev = 0

  const extensions: Extension[] = [
    lineNumbers(),
    highlightActiveLineGutter(),
    highlightSpecialChars(),
    drawSelection(),
    highlightActiveLine(),
    search({ top: true }),
    highlightSelectionMatches(),
    buhTheme,
    ...languageExtensions(config.language),
    EditorView.contentAttributes.of({
      'aria-label': config.aria_label || 'Code editor',
      'aria-multiline': 'true',
      spellcheck: 'false',
      autocorrect: 'off',
      autocapitalize: 'off',
    }),
  ]

  if (isReadOnly) {
    extensions.push(
      EditorState.readOnly.of(true),
      EditorView.editable.of(false),
      keymap.of([...searchKeymap, ...defaultKeymap]),
    )
  } else {
    extensions.push(
      indentOnInput(),
      bracketMatching(),
      closeBrackets(),
      lintGutter(),
      keymap.of([
        ...searchKeymap,
        ...(config.external_history
          ? [
              {
                key: 'Mod-z',
                run: () => {
                  send({ type: 'undo' })
                  return true
                },
                preventDefault: true,
              },
              {
                key: 'Mod-Shift-z',
                mac: 'Mod-Shift-z',
                run: () => {
                  send({ type: 'redo' })
                  return true
                },
                preventDefault: true,
              },
              {
                key: 'Mod-y',
                run: () => {
                  send({ type: 'redo' })
                  return true
                },
                preventDefault: true,
              },
            ]
          : historyKeymap),
        ...closeBracketsKeymap,
        ...completionKeymap,
        ...defaultKeymap,
        indentWithTab,
      ]),
      EditorView.updateListener.of((update) => {
        if (!update.docChanged) {
          return
        }

        if (update.transactions.some((tr) => tr.annotation(externalSync))) {
          return
        }

        localRev += 1

        if (workerClient && docId !== null) {
          const changes: WorkerTextChange[] = []
          update.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => {
            changes.push({
              from: fromA,
              to: toA,
              insert: inserted.toString(),
            })
          })
          workerClient.applyChanges(docId, localRev, changes)
        }

        send({ type: 'change', value: update.state.doc.toString(), rev: localRev })
      }),
    )

    if (!config.external_history) {
      extensions.push(history())
    }

    if (config.placeholder) {
      extensions.push(placeholderExt(config.placeholder))
    }

    if (workerClient && docId !== null) {
      extensions.push(
        hoverTooltip(async (_view, pos) => {
          const info = await workerClient.hover(docId, pos)
          if (!info || !info.markdown) {
            return null
          }

          return {
            pos: info.from,
            end: info.to,
            above: true,
            create: () => {
              const dom = document.createElement('div')
              dom.className = 'cm-buh-hover'
              dom.innerHTML = markdown.render(info.markdown)
              return { dom }
            },
          }
        }),
        autocompletion({
          override: [
            async (context) => {
              const before = context.matchBefore(/[\w@:,-]*$/)
              const triggerChar =
                context.pos > 0 ? context.state.sliceDoc(context.pos - 1, context.pos) : ''
              const isTrigger =
                context.explicit ||
                triggerChar === ':' ||
                triggerChar === ',' ||
                triggerChar === '>' ||
                triggerChar === '@' ||
                (before !== null && before.from < before.to)

              if (!isTrigger) {
                return null
              }

              const items = await workerClient.complete(docId, context.pos)
              const first = items?.[0]
              if (!items || !first) {
                return null
              }

              return {
                from: first.from,
                to: first.to,
                options: items.map((item): Completion => {
                  const extra = item.additional_edits
                  const apply: Completion['apply'] =
                    Array.isArray(extra) && extra.length > 0
                      ? (view, _completion, applyFrom, applyTo) => {
                          const docLen = view.state.doc.length
                          const changes: ChangeSpec[] = []
                          let deltaBefore = 0

                          for (const edit of extra) {
                            const ef = Math.max(0, Math.min(edit.from, docLen))
                            const et = Math.max(ef, Math.min(edit.to, docLen))
                            changes.push({ from: ef, to: et, insert: edit.insert })
                            if (et <= applyFrom) {
                              deltaBefore += edit.insert.length - (et - ef)
                            }
                          }

                          changes.push({
                            from: applyFrom,
                            to: applyTo,
                            insert: item.insert_text,
                          })

                          const anchor = applyFrom + deltaBefore + item.insert_text.length
                          view.dispatch({
                            changes,
                            selection: { anchor },
                          })
                        }
                      : item.insert_text

                  return {
                    label: item.label,
                    type: item.kind,
                    detail: item.detail,
                    apply,
                  }
                }),
              }
            },
          ],
        }),
      )
    }
  }

  container.textContent = ''

  const view = new EditorView({
    state: EditorState.create({
      doc: config.value || '',
      extensions,
    }),
    parent: container,
  })

  // The worker owns syntax/semantic lints and quick fixes. The studio supplies
  // client compatibility findings. Neither update should erase the other source.
  let supplied: { doc: Text; diagnostics: readonly EditorDiagnostic[] } = {
    doc: view.state.doc,
    diagnostics: config.diagnostics ?? [],
  }
  let analyzed: { doc: Text; diagnostics: readonly EditorDiagnostic[] } | null = null

  const renderDiagnostics = () => {
    const doc = view.state.doc
    const diagnostics = [
      ...(analyzed?.doc === doc ? analyzed.diagnostics : []),
      ...(supplied.doc === doc ? supplied.diagnostics : []),
    ]
    view.dispatch(setDiagnostics(view.state, toCmDiagnostics(doc, diagnostics)))
  }

  if (!isReadOnly && supplied.diagnostics.length > 0) {
    renderDiagnostics()
  }

  if (workerClient && docId !== null && workerUrl !== null && ideConfig !== null) {
    workerClient.openDoc(workerUrl, docId, ideConfig, config.value || '', localRev, (analysis) => {
      if (analysis.rev < localRev) {
        return
      }

      analyzed = { doc: view.state.doc, diagnostics: analysis.diagnostics ?? [] }
      renderDiagnostics()
      send({
        type: 'analysis',
        diagnostics: analysis.diagnostics ?? [],
        rule_count: analysis.rule_count || 0,
        include_count: analysis.include_count || 0,
        matcher_count: analysis.matcher_count || 0,
        error_count: analysis.error_count || 0,
        warning_count: analysis.warning_count || 0,
      })
    })
  }

  const applySync = (payload: SyncCommand) => {
    if (typeof payload.ack_rev === 'number' && payload.ack_rev < localRev) {
      return
    }

    const current = view.state.doc.toString()
    let replaced = false

    if (payload.ack_rev == null && typeof payload.value === 'string' && payload.value !== current) {
      const sel = view.state.selection.main
      const anchor = Math.min(sel.anchor, payload.value.length)
      const head = Math.min(sel.head, payload.value.length)

      view.dispatch({
        changes: { from: 0, to: current.length, insert: payload.value },
        selection: { anchor, head },
        annotations: externalSync.of(true),
      })
      replaced = true
    }

    if (workerClient && docId !== null) {
      if (replaced) {
        workerClient.replaceDoc(docId, localRev, payload.value)
      }
      if (payload.ide) {
        workerClient.updateDocConfig(docId, payload.ide)
      }
    }

    if (
      !isReadOnly &&
      Array.isArray(payload.diagnostics) &&
      payload.value === view.state.doc.toString()
    ) {
      const hadSupplied = supplied.diagnostics.length > 0
      supplied = { doc: view.state.doc, diagnostics: payload.diagnostics }
      if (hadSupplied || supplied.diagnostics.length > 0) {
        renderDiagnostics()
      }
    }
  }

  return {
    handle: (msg) => {
      if (!msg || typeof msg !== 'object') {
        return
      }

      if (msg.type === 'sync') {
        applySync(msg)
      } else if (msg.type === 'apply_fix' && !isReadOnly) {
        const safeFrom = Math.max(0, Math.min(msg.from, view.state.doc.length))
        const safeTo = Math.max(safeFrom, Math.min(msg.to, view.state.doc.length))
        view.dispatch({
          changes: { from: safeFrom, to: safeTo, insert: msg.replacement },
        })
        view.focus()
      } else if (msg.type === 'format' && !isReadOnly && workerClient && docId !== null) {
        void workerClient.format(docId).then((res) => {
          if (!res || !res.changed || typeof res.text !== 'string') {
            return
          }
          const current = view.state.doc.toString()
          if (res.text === current) {
            return
          }
          view.dispatch({
            changes: { from: 0, to: current.length, insert: res.text },
          })
        })
      } else if (msg.type === 'open_search') {
        openSearchPanel(view)
        view.focus()
      } else if (msg.type === 'reveal_line') {
        const startNo = Math.max(1, Math.min(msg.start_line || 1, view.state.doc.lines))
        const endNo = Math.max(startNo, Math.min(msg.end_line || startNo, view.state.doc.lines))
        const startLine = view.state.doc.line(startNo)
        const endLine = view.state.doc.line(endNo)
        view.dispatch({
          selection: { anchor: startLine.from, head: endLine.to },
          effects: EditorView.scrollIntoView(startLine.from, { y: 'center' }),
        })
        view.focus()
      } else if (msg.type === 'destroy') {
        if (workerClient && docId !== null) {
          workerClient.closeDoc(docId)
        }
        view.destroy()
      }
    },
    destroy: () => {
      if (workerClient && docId !== null) {
        workerClient.closeDoc(docId)
      }
      view.destroy()
    },
  }
}
