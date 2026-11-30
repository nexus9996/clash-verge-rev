import { HighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { EditorView } from '@codemirror/view'
import { alpha, type Theme } from '@mui/material'

import { MOTION, RADIUS, SHADOW, SPACE } from '@/config/theme'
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
 * Paints every editor surface from the app palette and scale so the editor
 * reads as part of the dialog instead of a foreign widget, the way
 * `use-custom-theme` scopes CSS injection to the editor's own DOM.
 *
 * Rules that also exist in CodeMirror's base theme are written with
 * `&.cm-editor` or an extra element class: those base rules are injected
 * before this theme, so equal specificity would be decided by document order.
 */
export const createEditorTheme = (theme: Theme, fontFamily: string) => {
  const { palette } = theme
  const dark = palette.mode === 'dark'
  const accent = palette.primary.main
  const divider = palette.divider
  const uiFont = Array.isArray(theme.typography.fontFamily)
    ? theme.typography.fontFamily.join(', ')
    : (theme.typography.fontFamily ?? 'sans-serif')
  const controlTransition = `color ${MOTION.fast} ${MOTION.standard}, background-color ${MOTION.fast} ${MOTION.standard}, border-color ${MOTION.fast} ${MOTION.standard}`

  return [
    EditorView.theme(
      {
        '&': {
          height: '100%',
          fontSize: '14px',
          color: palette.text.primary,
          backgroundColor: palette.background.paper,
        },
        // The dialog already frames the editor; the base theme's dotted focus
        // ring would draw a second one inside it.
        '&.cm-focused': { outline: 'none' },
        '&.cm-editor .cm-scroller': {
          fontFamily,
          lineHeight: '1.65',
        },
        '&.cm-editor .cm-content': {
          caretColor: accent,
          padding: `${SPACE.sm}px 0 ${SPACE.lg}px`,
        },
        '&.cm-editor .cm-line': {
          padding: `0 ${SPACE.md}px 0 ${SPACE.xs}px`,
        },
        '&.cm-editor .cm-cursor, &.cm-editor .cm-dropCursor': {
          borderLeftColor: accent,
          borderLeftWidth: '2px',
        },
        // Selection is drawn by a layer whose rule in the base theme is more
        // specific than a plain theme class, so it is matched here.
        '&.cm-editor.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground':
          { backgroundColor: alpha(accent, 0.22) },
        '&.cm-editor > .cm-scroller > .cm-selectionLayer .cm-selectionBackground':
          { backgroundColor: alpha(accent, 0.12) },
        '.cm-line.cm-activeLine': {
          backgroundColor: alpha(accent, dark ? 0.06 : 0.05),
        },
        '&.cm-editor .cm-gutters': {
          backgroundColor: alpha(palette.text.primary, 0.02),
          color: alpha(palette.text.secondary, 0.85),
          border: 'none',
          borderRight: `1px solid ${divider}`,
        },
        '.cm-lineNumbers .cm-gutterElement': {
          padding: `0 ${SPACE.xs}px 0 ${SPACE.sm}px`,
          minWidth: `${SPACE.xxl}px`,
          fontVariantNumeric: 'tabular-nums',
        },
        '.cm-gutterElement.cm-activeLineGutter': {
          backgroundColor: 'transparent',
          color: accent,
          fontWeight: 600,
        },
        '.cm-foldGutter .cm-gutterElement': {
          color: alpha(palette.text.secondary, 0.7),
          transition: `color ${MOTION.fast} ${MOTION.standard}`,
        },
        '.cm-foldGutter .cm-gutterElement:hover': { color: accent },
        '&.cm-editor .cm-foldPlaceholder': {
          backgroundColor: alpha(accent, 0.12),
          border: 'none',
          borderRadius: `${RADIUS.pill}px`,
          color: palette.text.secondary,
          padding: '0 6px',
          margin: '0 2px',
        },
        '&.cm-editor .cm-tooltip': {
          backgroundColor: palette.background.paper,
          color: palette.text.primary,
          border: `1px solid ${divider}`,
          borderRadius: `${RADIUS.sm}px`,
          boxShadow: SHADOW.md,
          fontFamily: uiFont,
        },
        '.cm-tooltip-autocomplete > ul': {
          padding: `${SPACE.xxs}px 0`,
        },
        '.cm-tooltip-autocomplete > ul > li': {
          padding: `3px ${SPACE.xs}px`,
        },
        '.cm-tooltip-autocomplete > ul > li[aria-selected]': {
          backgroundColor: alpha(accent, 0.16),
          color: palette.text.primary,
        },
        '.cm-completionMatchedText': {
          textDecoration: 'none',
          color: accent,
          fontWeight: 600,
        },
        '.cm-completionDetail': {
          color: palette.text.secondary,
          fontStyle: 'normal',
        },
        '&.cm-editor .cm-panels': {
          backgroundColor: palette.background.paper,
          color: palette.text.primary,
          fontFamily: uiFont,
        },
        '.cm-panels.cm-panels-top': { borderBottom: `1px solid ${divider}` },
        '.cm-panels.cm-panels-bottom': { borderTop: `1px solid ${divider}` },
        '.cm-panel.cm-search': {
          padding: `${SPACE.xs}px ${SPACE.md}px`,
        },
        '.cm-panel.cm-search label': {
          color: palette.text.secondary,
          fontSize: '12px',
        },
        '.cm-panel.cm-search input[type=checkbox]': {
          accentColor: accent,
        },
        '.cm-panel.cm-search button[name=close]': {
          top: `${SPACE.xxs}px`,
          right: `${SPACE.xxs}px`,
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
          width: '22px',
          height: '22px',
          borderRadius: `${RADIUS.xs}px`,
          color: palette.text.secondary,
          fontSize: '16px',
          lineHeight: '1',
          cursor: 'pointer',
          transition: controlTransition,
        },
        '.cm-panel.cm-search button[name=close]:hover': {
          backgroundColor: alpha(palette.text.primary, 0.06),
          color: palette.text.primary,
        },
        '&.cm-editor .cm-textfield': {
          backgroundColor: 'transparent',
          color: palette.text.primary,
          border: `1px solid ${divider}`,
          borderRadius: `${RADIUS.xs}px`,
          padding: '3px 6px',
          fontFamily: uiFont,
          fontSize: '12px',
          outline: 'none',
          transition: controlTransition,
        },
        '.cm-textfield:focus': { borderColor: accent },
        '&.cm-editor .cm-button': {
          backgroundImage: 'none',
          backgroundColor: alpha(palette.text.primary, 0.05),
          border: `1px solid ${divider}`,
          borderRadius: `${RADIUS.xs}px`,
          color: palette.text.primary,
          fontFamily: uiFont,
          fontSize: '12px',
          padding: '3px 8px',
          cursor: 'pointer',
          transition: controlTransition,
        },
        '.cm-button:hover': { backgroundColor: alpha(accent, 0.12) },
        '.cm-searchMatch': {
          backgroundColor: alpha(palette.warning.main, 0.25),
          outline: `1px solid ${alpha(palette.warning.main, 0.45)}`,
          borderRadius: '2px',
        },
        '.cm-searchMatch.cm-searchMatch-selected': {
          backgroundColor: alpha(accent, 0.3),
          outlineColor: alpha(accent, 0.5),
        },
        '.cm-selectionMatch': { backgroundColor: alpha(accent, 0.1) },
        '.cm-matchingBracket': {
          backgroundColor: alpha(accent, 0.16),
          outline: `1px solid ${alpha(accent, 0.45)}`,
          borderRadius: '2px',
        },
        '.cm-placeholder': {
          color: palette.text.secondary,
          fontStyle: 'italic',
        },
      },
      { dark },
    ),
    syntaxHighlighting(dark ? darkHighlight : lightHighlight),
  ]
}
