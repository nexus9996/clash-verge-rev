import { Compartment, EditorState } from '@codemirror/state'
import { EditorView } from '@codemirror/view'

import type { EditorLanguage } from './codemirror-setup'
import { createEditorExtensions } from './codemirror-setup'
import { createEditorTheme } from './codemirror-theme'

export interface CodeMirrorHandle {
  /** The live view, for commands and lifecycle work the props do not cover. */
  view: EditorView
  focus: () => void
  /** Replaces the selection, or inserts at the cursor when there is none. */
  insertText: (text: string) => void
  layout: () => void
  getValue: () => string
}

export interface CodeMirrorSetup {
  language: EditorLanguage
  readOnly: boolean
  onChange: (value: string) => void
  theme: import('@mui/material').Theme
  fontFamily: string
}

export const createEditorHandle = (view: EditorView): CodeMirrorHandle => ({
  view,
  focus: () => view.focus(),
  insertText: (text: string) => {
    view.dispatch(view.state.replaceSelection(text), {
      scrollIntoView: true,
      userEvent: 'input.paste',
    })
  },
  layout: () => view.requestMeasure(),
  getValue: () => view.state.doc.toString(),
})

const themeCompartment = new Compartment()
const readOnlyCompartment = new Compartment()

export const createEditorState = (doc: string, setup: CodeMirrorSetup) =>
  EditorState.create({
    doc,
    extensions: [
      createEditorExtensions(setup),
      themeCompartment.of(createEditorTheme(setup.theme, setup.fontFamily)),
      readOnlyCompartment.of(EditorState.readOnly.of(setup.readOnly)),
    ],
  })

export const reconfigureTheme = (
  setup: Pick<CodeMirrorSetup, 'theme' | 'fontFamily'>,
) =>
  themeCompartment.reconfigure(createEditorTheme(setup.theme, setup.fontFamily))

export const reconfigureReadOnly = (readOnly: boolean) =>
  readOnlyCompartment.reconfigure(EditorState.readOnly.of(readOnly))
