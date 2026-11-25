// @vitest-environment jsdom
import { ThemeProvider, createTheme } from '@mui/material'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, test } from 'vitest'

import { CodeMirrorEditor, type CodeMirrorHandle } from '.'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root

// jsdom implements no layout, but CodeMirror measures text to place the cursor.
// A zero-sized rectangle is enough for the editor to function in this test.
beforeEach(() => {
  Range.prototype.getClientRects = () =>
    ({ length: 0, item: () => null }) as unknown as DOMRectList
  Range.prototype.getBoundingClientRect = () => new DOMRect(0, 0, 0, 0)

  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
})

const render = (element: React.ReactElement) => {
  act(() =>
    root.render(<ThemeProvider theme={createTheme()}>{element}</ThemeProvider>),
  )
}

const mountEditor = (props: {
  value: string
  language: 'yaml' | 'javascript' | 'css'
  readOnly?: boolean
}) => {
  let handle: CodeMirrorHandle | null = null
  render(
    <CodeMirrorEditor
      {...props}
      onMount={(next) => {
        handle = next
      }}
    />,
  )
  return () => handle
}

test('renders an editor for the requested language', () => {
  mountEditor({ value: 'rules: []', language: 'yaml' })

  expect(document.querySelector('.cm-editor')).not.toBeNull()
  expect(document.querySelector('.cm-line')).not.toBeNull()
})

test('replaces the document when the value prop changes', () => {
  const handle = mountEditor({ value: 'a: 1', language: 'yaml' })
  expect(handle()!.getValue()).toBe('a: 1')

  render(<CodeMirrorEditor value="b: 2" language="yaml" />)
  expect(handle()!.getValue()).toBe('b: 2')
})

test('inserts pasted text at the cursor and reports it through onChange', () => {
  let latest = ''
  let handle: CodeMirrorHandle | null = null
  render(
    <CodeMirrorEditor
      value="key:"
      language="yaml"
      onChange={(next) => {
        latest = next
      }}
      onMount={(next) => {
        handle = next
      }}
    />,
  )

  // A fresh document puts the cursor at offset 0, so the insert lands first.
  act(() => handle!.insertText('value: '))

  expect(handle!.getValue()).toBe('value: key:')
  expect(latest).toBe('value: key:')
})

test('a read-only editor keeps its document', () => {
  const handle = mountEditor({
    value: 'locked',
    language: 'yaml',
    readOnly: true,
  })

  expect(document.querySelector('.cm-editor')).not.toBeNull()
  expect(handle()!.getValue()).toBe('locked')
})

test('reports a YAML parse error as a lint marker', async () => {
  mountEditor({ value: 'a: 1\n  b: [', language: 'yaml' })

  // The linter debounces, so wait for it to publish diagnostics.
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 400))
  })

  expect(document.querySelector('.cm-lint-marker-error')).not.toBeNull()
})
