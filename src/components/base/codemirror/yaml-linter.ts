import { linter, type Diagnostic } from '@codemirror/lint'
import type { EditorView } from '@codemirror/view'
import { load, YAMLException } from 'js-yaml'

/**
 * Surfaces the parse error the config loader would hit, so a profile that
 * cannot be applied is visible while it is edited instead of only on reload.
 */
const yamlLintSource = (view: EditorView): readonly Diagnostic[] => {
  const doc = view.state.doc.toString()
  try {
    load(doc)
    return []
  } catch (error) {
    if (!(error instanceof YAMLException)) return []
    const position = error.mark?.position
    const from =
      typeof position === 'number' ? Math.min(position, doc.length) : 0
    return [
      {
        from,
        to: Math.min(from + 1, doc.length),
        severity: 'error',
        message: error.reason || error.message,
      },
    ]
  }
}

export const yamlLinter = linter(yamlLintSource, { delay: 300 })
