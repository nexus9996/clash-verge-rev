import { HighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { EditorView } from '@codemirror/view'
import type { Theme } from '@mui/material'

import {
  SYNTAX_RULES_DARK,
  SYNTAX_RULES_LIGHT,
  type SyntaxColorRule,
} from '@/config/theme/syntax'

const defineHighlight = (rules: SyntaxColorRule[]) =>
  HighlightStyle.define(
    rules.map(({ tags, color, italic, bold, underline }) => ({
      tag: tags,
      // Emphasis and strong carry style only; CodeMirror falls back to the
      // inherited foreground when no color is given.
      ...(color ? { color } : {}),
      ...(italic ? { fontStyle: 'italic' } : {}),
      ...(bold ? { fontWeight: 'bold' } : {}),
      ...(underline ? { textDecoration: 'underline' } : {}),
    })),
  )

const darkHighlight = defineHighlight(SYNTAX_RULES_DARK)
const lightHighlight = defineHighlight(SYNTAX_RULES_LIGHT)

/**
 * Paints every editor surface from the app palette so the editor reads as part
 * of the dialog instead of a foreign widget, the way `use-custom-theme` scopes
 * CSS injection to the Monaco view it replaces.
 */
export const createEditorTheme = (theme: Theme, fontFamily: string) => {
  const { palette } = theme
  const dark = palette.mode === 'dark'

  return [
    EditorView.theme(
      {
        '&': {
          height: '100%',
          fontSize: '14px',
          color: palette.text.primary,
          backgroundColor: palette.background.paper,
        },
        '.cm-scroller': { fontFamily, lineHeight: '1.6' },
        '.cm-content': {
          caretColor: palette.primary.main,
          padding: '33px 0',
        },
        '.cm-line': { padding: '0 8px 0 6px' },
        '&.cm-focused .cm-cursor': { borderLeftColor: palette.primary.main },
        '&.cm-focused .cm-selectionBackground, .cm-selectionBackground': {
          backgroundColor: palette.primary.main + '33',
        },
        '.cm-activeLine': { backgroundColor: palette.text.primary + '0A' },
        '.cm-gutters': {
          backgroundColor: palette.background.paper,
          color: palette.text.secondary,
          border: 'none',
        },
        '.cm-activeLineGutter': {
          backgroundColor: 'transparent',
          color: palette.text.primary,
        },
        '.cm-foldPlaceholder': {
          backgroundColor: 'transparent',
          border: 'none',
          color: palette.text.secondary,
        },
        '.cm-tooltip': {
          backgroundColor: palette.background.paper,
          color: palette.text.primary,
          border: '1px solid ' + palette.divider,
        },
        '.cm-tooltip-autocomplete > ul > li[aria-selected]': {
          backgroundColor: palette.primary.main + '33',
          color: palette.text.primary,
        },
        '.cm-panels': {
          backgroundColor: palette.background.paper,
          color: palette.text.primary,
        },
        '.cm-panels.cm-panels-top': {
          borderBottom: '1px solid ' + palette.divider,
        },
        '.cm-searchMatch': {
          backgroundColor: palette.warning.main + '44',
          outline: '1px solid ' + palette.warning.main + '66',
        },
        '.cm-searchMatch.cm-searchMatch-selected': {
          backgroundColor: palette.primary.main + '55',
        },
        '.cm-matchingBracket': {
          backgroundColor: palette.primary.main + '33',
          outline: '1px solid ' + palette.primary.main + '66',
        },
        '.cm-selectionMatch': { backgroundColor: palette.text.primary + '14' },
        '.cm-placeholder': { color: palette.text.secondary },
      },
      { dark },
    ),
    syntaxHighlighting(dark ? darkHighlight : lightHighlight),
  ]
}
