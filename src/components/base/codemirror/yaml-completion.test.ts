import { CompletionContext } from '@codemirror/autocomplete'
import { yaml } from '@codemirror/lang-yaml'
import { EditorState } from '@codemirror/state'
import { expect, test } from 'vitest'

import { yamlCompletionsFor } from './yaml-completion'

const complete = (doc: string, explicit = false) => {
  // The source resolves scope from the YAML syntax tree, so the state has to
  // carry the language the editor will install.
  const state = EditorState.create({ doc, extensions: [yaml()] })
  return yamlCompletionsFor(new CompletionContext(state, doc.length, explicit))
}

const labels = (result: ReturnType<typeof complete>) =>
  result ? result.options.map((option) => option.label) : []

test('offers document keys at the root', () => {
  const result = complete('po', true)

  expect(labels(result)).toContain('port')
  expect(labels(result)).toContain('proxy-groups')
  expect(labels(result)).not.toContain('server')
})

test('offers proxy fields and proxy types inside a proxy entry', () => {
  expect(labels(complete('proxies:\n  - name: a\n    se', true))).toContain(
    'server',
  )

  expect(labels(complete('proxies:\n  - name: a\n    type: ', true))).toEqual(
    expect.arrayContaining(['ss', 'vmess', 'trojan', 'hysteria2']),
  )
})

test('offers group fields and group types inside a proxy group', () => {
  expect(
    labels(complete('proxy-groups:\n  - name: g\n    ty', true)),
  ).toContain('type')

  expect(
    labels(complete('proxy-groups:\n  - name: g\n    type: ', true)),
  ).toEqual(expect.arrayContaining(['select', 'url-test', 'fallback']))
})

test('offers rule types and policies inside rules', () => {
  expect(labels(complete('rules:\n  - DOM'))).toEqual(
    expect.arrayContaining(['DOMAIN', 'DOMAIN-SUFFIX', 'GEOIP', 'MATCH']),
  )

  expect(labels(complete('rules:\n  - DOMAIN,x.com,RE'))).toEqual(
    expect.arrayContaining(['REJECT', 'REJECT-DROP']),
  )
})

test('offers nothing for sections it has no schema for', () => {
  expect(complete('tun:\n  ena', true)).toBeNull()
})

test('scopes the replacement range to the typed identifier', () => {
  const result = complete('po', true)
  expect(result?.from).toBe(0)
})
