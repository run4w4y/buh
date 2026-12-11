import {
  HighlightStyle,
  StreamLanguage,
  syntaxHighlighting,
  type StreamParser,
} from '@codemirror/language'
import type { Extension } from '@codemirror/state'
import { Tag } from '@lezer/highlight'

type BuhPhase =
  | 'start'
  | 'normal'
  | 'after_use'
  | 'after_use_target'
  | 'after_as'
  | 'after_arrow'
  | 'after_at'
  | 'before_colon'
  | 'after_colon'
  | 'after_comma'
  | 'after_value'

interface BuhStreamState {
  phase: BuhPhase
  inString: boolean
  afterStringPhase: BuhPhase
}

const buhTags = {
  comment: Tag.define(),
  keyword: Tag.define(),
  value: Tag.define(),
  escape: Tag.define(),
  option: Tag.define(),
  operator: Tag.define(),
  actionProxy: Tag.define(),
  actionDirect: Tag.define(),
  actionReject: Tag.define(),
  punctuation: Tag.define(),
  invalid: Tag.define(),
}

const buhParser: StreamParser<BuhStreamState> = {
  startState: () => ({
    phase: 'start',
    inString: false,
    afterStringPhase: 'normal',
  }),

  token: (stream, state) => {
    if (stream.sol()) {
      state.phase = 'start'
      state.inString = false
      state.afterStringPhase = 'normal'
    }

    if (state.inString) {
      if (stream.peek() === '\\') {
        stream.next()
        if (!stream.eol()) {
          stream.next()
          return 'escape'
        }
        state.inString = false
        return 'invalid'
      }

      if (stream.peek() === '"') {
        stream.next()
        state.inString = false
        state.phase = state.afterStringPhase
        return 'value'
      }

      stream.match(/^[^"\\]+/)
      return 'value'
    }

    if (stream.eatSpace()) {
      return null
    }

    if (stream.peek() === '#') {
      stream.skipToEnd()
      return 'comment'
    }

    if (stream.peek() === '"') {
      stream.next()
      state.inString = true
      state.afterStringPhase = state.phase === 'after_use' ? 'after_use_target' : 'after_value'
      return 'value'
    }

    // Action position right after `=>`
    if (state.phase === 'after_arrow') {
      if (stream.match(/^[A-Za-z0-9_-]+/)) {
        const word = stream.current().toLowerCase()
        state.phase = 'normal'
        if (word === 'proxy') return 'actionProxy'
        if (word === 'direct') return 'actionDirect'
        if (word === 'reject') return 'actionReject'
        return 'invalid'
      }
      state.phase = 'normal'
    }

    // `use <target> [as <alias>]`
    if (state.phase === 'start' && stream.match(/^use(?=\s|$)/)) {
      state.phase = 'after_use'
      return 'keyword'
    }

    if (state.phase === 'after_use') {
      if (stream.match(/^[^\s#]+/)) {
        state.phase = 'after_use_target'
        return 'value'
      }
      state.phase = 'normal'
    }

    if (state.phase === 'after_use_target') {
      if (stream.match(/^as(?=\s|$)/)) {
        state.phase = 'after_as'
        return 'keyword'
      }
      state.phase = 'normal'
    }

    if (state.phase === 'after_as') {
      if (stream.match(/^[A-Za-z0-9_.-]+/)) {
        state.phase = 'normal'
        return 'option'
      }
      state.phase = 'normal'
    }

    // Operators
    if (stream.match('=>')) {
      state.phase = 'after_arrow'
      return 'operator'
    }

    if (stream.match('&&') || stream.match('||')) {
      state.phase = 'normal'
      return 'operator'
    }

    if (stream.peek() === '!') {
      stream.next()
      state.phase = 'normal'
      return 'operator'
    }

    // Parentheses
    if (stream.peek() === '(' || stream.peek() === ')') {
      stream.next()
      state.phase = 'normal'
      return 'punctuation'
    }

    // `@set` reference
    if (stream.peek() === '@') {
      stream.next()
      state.phase = 'after_at'
      return 'punctuation'
    }

    if (state.phase === 'after_at') {
      if (stream.match(/^[A-Za-z0-9_.-]+/)) {
        state.phase = 'after_value'
        return 'value'
      }
      state.phase = 'normal'
    }

    // Predicate value immediately after `:` (supports IPv6 CIDRs containing `:`)
    if (state.phase === 'after_colon') {
      if (stream.match(/^(?:[^\s#,()!&|=]|&(?!&)|\|(?!\|)|=(?!>))+/)) {
        state.phase = 'after_value'
        return 'value'
      }
      state.phase = 'normal'
    }

    // Trailing comma option (`,no-resolve`)
    if (stream.peek() === ',') {
      stream.next()
      state.phase = 'after_comma'
      return 'punctuation'
    }

    if (state.phase === 'after_comma') {
      if (stream.match(/^[A-Za-z0-9_-]+/)) {
        state.phase = 'after_value'
        return 'option'
      }
      state.phase = 'normal'
    }

    // Wildcard `*`
    if (stream.peek() === '*') {
      stream.next()
      state.phase = 'normal'
      return 'keyword'
    }

    // Predicate kind `kind:`
    if (stream.match(/^[A-Za-z_][A-Za-z0-9_-]*(?=:)/)) {
      state.phase = 'before_colon'
      return 'keyword'
    }

    if (stream.peek() === ':') {
      stream.next()
      state.phase = 'after_colon'
      return 'punctuation'
    }

    // Fallback atom
    if (stream.match(/^[A-Za-z0-9_.-]+/)) {
      state.phase = 'normal'
      return 'value'
    }

    stream.next()
    state.phase = 'normal'
    return 'invalid'
  },

  tokenTable: buhTags,
}

export const buhStream = StreamLanguage.define(buhParser)

const buhHighlight = syntaxHighlighting(
  HighlightStyle.define([
    { tag: buhTags.comment, class: 'syntax-comment' },
    { tag: buhTags.keyword, class: 'syntax-keyword' },
    { tag: buhTags.value, class: 'syntax-value' },
    { tag: buhTags.escape, class: 'syntax-escape' },
    { tag: buhTags.option, class: 'syntax-option' },
    { tag: buhTags.operator, class: 'syntax-operator' },
    { tag: buhTags.actionProxy, class: 'syntax-action-proxy' },
    { tag: buhTags.actionDirect, class: 'syntax-action-direct' },
    { tag: buhTags.actionReject, class: 'syntax-action-reject' },
    { tag: buhTags.punctuation, class: 'syntax-punctuation' },
    { tag: buhTags.invalid, class: 'syntax-error' },
  ]),
)

export const buhLanguage = (): Extension[] => [buhStream, buhHighlight]
