import { Text } from '@codemirror/state'
import { describe, expect, it } from 'vitest'

import {
  createMarkdownRenderer,
  isSafeLinkUrl,
  resolveDiagnosticRange,
  toCmDiagnostics,
} from './editor.ts'

describe('isSafeLinkUrl and markdown rendering', () => {
  it('allows only http and https URLs', () => {
    expect(isSafeLinkUrl('https://example.com/docs')).toBe(true)
    expect(isSafeLinkUrl('  HTTP://example.com  ')).toBe(true)
    expect(isSafeLinkUrl('javascript:alert(1)')).toBe(false)
    expect(isSafeLinkUrl('data:text/html,<script>alert(1)</script>')).toBe(false)
    expect(isSafeLinkUrl('/relative/path')).toBe(false)
  })

  it('adds target and rel attributes to links and escapes raw HTML', () => {
    const md = createMarkdownRenderer()
    const rendered = md.render('[docs](https://example.com) and <script>x</script>')
    expect(rendered).toContain('target="_blank"')
    expect(rendered).toContain('rel="noopener noreferrer"')
    expect(rendered).not.toContain('<script>')
    expect(rendered).toContain('&lt;script&gt;')
  })

  it('suppresses unsafe link schemes in rendered markdown', () => {
    const md = createMarkdownRenderer()
    const rendered = md.render('[click](javascript:alert(1))')
    expect(rendered).not.toContain('href=')
  })
})

describe('resolveDiagnosticRange', () => {
  const doc = Text.of(['use ads', 'domain:example.com => proxy', '* => direct'])

  it('prefers explicit UTF-16 offsets and clamps them to document bounds', () => {
    expect(
      resolveDiagnosticRange(doc, {
        line: 1,
        column: 1,
        from: -5,
        to: 999,
        message: 'clamped',
      }),
    ).toEqual({ from: 0, to: doc.length })
  })

  it('resolves 1-based line and column ranges when offsets are absent', () => {
    const line2 = doc.line(2)
    expect(
      resolveDiagnosticRange(doc, {
        line: 2,
        column: 8,
        end_column: 19,
        message: 'bad domain',
      }),
    ).toEqual({ from: line2.from + 7, to: line2.from + 18 })
  })

  it('extends through end_line when provided', () => {
    const line1 = doc.line(1)
    const line2 = doc.line(2)
    expect(
      resolveDiagnosticRange(doc, {
        line: 1,
        column: 1,
        end_line: 2,
        message: 'multi-line',
      }),
    ).toEqual({ from: line1.from, to: line2.to })
  })
})

describe('toCmDiagnostics', () => {
  it('maps severities and attaches quick-fix actions only when present', () => {
    const doc = Text.of(['* => bogus'])
    const diags = toCmDiagnostics(doc, [
      {
        line: 1,
        column: 6,
        from: 5,
        to: 10,
        is_warning: false,
        message: 'unknown action',
        fixes: [{ title: 'Use proxy', from: 5, to: 10, replacement: 'proxy' }],
      },
      {
        line: 1,
        column: 1,
        from: 0,
        to: 1,
        is_warning: true,
        message: 'shadowed',
      },
    ])

    expect(diags).toHaveLength(2)
    expect(diags[0]?.severity).toBe('error')
    expect(diags[0]?.actions?.map((a) => a.name)).toEqual(['Use proxy'])
    expect(diags[1]?.severity).toBe('warning')
    expect(diags[1]?.actions).toBeUndefined()
  })
})
