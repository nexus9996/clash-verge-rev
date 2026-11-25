import {
  autocompletion,
  closeBrackets,
  closeBracketsKeymap,
  completionKeymap,
} from '@codemirror/autocomplete'
import {
  defaultKeymap,
  history,
  historyKeymap,
  indentWithTab,
} from '@codemirror/commands'
import { css } from '@codemirror/lang-css'
import { javascript } from '@codemirror/lang-javascript'
import { yaml } from '@codemirror/lang-yaml'
import {
  bracketMatching,
  foldGutter,
  foldKeymap,
  indentOnInput,
  type LanguageSupport,
} from '@codemirror/language'
import { lintGutter, lintKeymap } from '@codemirror/lint'
import { highlightSelectionMatches, searchKeymap } from '@codemirror/search'
import { EditorState, type Extension } from '@codemirror/state'
import {
  crosshairCursor,
  drawSelection,
  dropCursor,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  rectangularSelection,
} from '@codemirror/view'

import { yamlCompletion } from './yaml-completion'
import { yamlLinter } from './yaml-linter'

export type EditorLanguage = 'yaml' | 'javascript' | 'css'

const languageSupport = (language: EditorLanguage): Extension => {
  if (language === 'javascript') return javascript({ jsx: true })
  if (language === 'css') return css()
  return [yaml() as LanguageSupport, yamlLinter, yamlCompletion]
}

export interface EditorSetupOptions {
  language: EditorLanguage
  readOnly: boolean
  onChange: (value: string) => void
}

/**
 * Assembled from the individual packages rather than the `basicSetup` bundle:
 * this app needs history, search, folding and lint markers, but bracket closing
 * and completions stay scoped to the languages that actually provide them.
 */
export const createEditorExtensions = ({
  language,
  readOnly,
  onChange,
}: EditorSetupOptions): Extension[] => [
  lineNumbers(),
  highlightActiveLineGutter(),
  highlightSpecialChars(),
  history(),
  foldGutter(),
  drawSelection(),
  dropCursor(),
  EditorState.allowMultipleSelections.of(true),
  indentOnInput(),
  bracketMatching(),
  closeBrackets(),
  autocompletion(),
  rectangularSelection(),
  crosshairCursor(),
  highlightActiveLine(),
  highlightSelectionMatches(),
  lintGutter(),
  languageSupport(language),
  keymap.of([
    ...closeBracketsKeymap,
    ...defaultKeymap,
    ...searchKeymap,
    ...historyKeymap,
    ...foldKeymap,
    ...completionKeymap,
    ...lintKeymap,
    indentWithTab,
  ]),
  EditorState.readOnly.of(readOnly),
  EditorView.contentAttributes.of({
    spellcheck: 'false',
    autocapitalize: 'off',
  }),
  EditorView.updateListener.of((update) => {
    if (update.docChanged) onChange(update.state.doc.toString())
  }),
]
