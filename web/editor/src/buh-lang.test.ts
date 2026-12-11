import { describe, expect, it } from 'vitest'

import { buhStream } from './buh-lang.ts'

const tokenize = (source: string): Array<{ readonly text: string; readonly token: string }> => {
  const tree = buhStream.parser.parse(source)
  const out: Array<{ readonly text: string; readonly token: string }> = []

  tree.iterate({
    enter: (node) => {
      if (node.name !== 'Document' && node.from < node.to) {
        out.push({
          text: source.slice(node.from, node.to),
          token: node.name,
        })
      }
    },
  })

  return out
}

describe('buhStream', () => {
  it('tokenizes use directives with alias and comments', () => {
    const tokens = tokenize('use geosite-ads as ads # block list')
    expect(tokens).toEqual([
      { text: 'use', token: 'keyword' },
      { text: 'geosite-ads', token: 'value' },
      { text: 'as', token: 'keyword' },
      { text: 'ads', token: 'option' },
      { text: '# block list', token: 'comment' },
    ])
  })

  it('tokenizes compound rules, IPv6 CIDRs, comma options, and actions', () => {
    const tokens = tokenize(
      '(ip-cidr:2001:db8::/32,no-resolve || @ads) && !domain:example.com => reject',
    )
    expect(tokens).toEqual([
      { text: '(', token: 'punctuation' },
      { text: 'ip-cidr', token: 'keyword' },
      { text: ':', token: 'punctuation' },
      { text: '2001:db8::/32', token: 'value' },
      { text: ',', token: 'punctuation' },
      { text: 'no-resolve', token: 'option' },
      { text: '||', token: 'operator' },
      { text: '@', token: 'punctuation' },
      { text: 'ads', token: 'value' },
      { text: ')', token: 'punctuation' },
      { text: '&&', token: 'operator' },
      { text: '!', token: 'operator' },
      { text: 'domain', token: 'keyword' },
      { text: ':', token: 'punctuation' },
      { text: 'example.com', token: 'value' },
      { text: '=>', token: 'operator' },
      { text: 'reject', token: 'actionReject' },
    ])
  })

  it('distinguishes valid actions from invalid ones and handles wildcard', () => {
    expect(tokenize('* => proxy').at(-1)).toEqual({ text: 'proxy', token: 'actionProxy' })
    expect(tokenize('* => direct').at(-1)).toEqual({ text: 'direct', token: 'actionDirect' })
    expect(tokenize('* => bogus').at(-1)).toEqual({ text: 'bogus', token: 'invalid' })
  })

  it('tokenizes quoted strings and escapes', () => {
    const tokens = tokenize('process-name:"my \\"app\\"" => direct')
    expect(tokens).toEqual([
      { text: 'process-name', token: 'keyword' },
      { text: ':', token: 'punctuation' },
      { text: '"my ', token: 'value' },
      { text: '\\"', token: 'escape' },
      { text: 'app', token: 'value' },
      { text: '\\"', token: 'escape' },
      { text: '"', token: 'value' },
      { text: '=>', token: 'operator' },
      { text: 'direct', token: 'actionDirect' },
    ])
  })
})
