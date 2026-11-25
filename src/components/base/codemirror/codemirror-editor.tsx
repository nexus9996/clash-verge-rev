import { EditorView } from '@codemirror/view'
import { useTheme } from '@mui/material'
import { useEffect, useLayoutEffect, useRef } from 'react'

import { EDITOR_FONT_FAMILY } from '@/utils/font-family'

import {
  createEditorHandle,
  createEditorState,
  type CodeMirrorHandle,
  type CodeMirrorSetup,
  reconfigureReadOnly,
  reconfigureTheme,
} from './codemirror-handle'
import type { EditorLanguage } from './codemirror-setup'

export type { CodeMirrorHandle }

export interface CodeMirrorEditorProps {
  value: string
  language: EditorLanguage
  readOnly?: boolean
  height?: string
  className?: string
  onChange?: (value: string) => void
  onMount?: (handle: CodeMirrorHandle) => void
}

/**
 * CodeMirror owns the DOM it renders into, so the container stays a bare div
 * that React never puts children in. The view is created once; later prop
 * changes arrive through the doc swap and the compartments below.
 */
export const CodeMirrorEditor = ({
  value,
  language,
  readOnly = false,
  height = '100%',
  className,
  onChange,
  onMount,
}: CodeMirrorEditorProps) => {
  const theme = useTheme()
  const containerRef = useRef<HTMLDivElement | null>(null)
  const viewRef = useRef<EditorView | null>(null)
  const onChangeRef = useRef(onChange)
  const onMountRef = useRef(onMount)
  const initialRef = useRef({ value, language, readOnly, theme })

  onChangeRef.current = onChange
  onMountRef.current = onMount

  useLayoutEffect(() => {
    const container = containerRef.current
    if (!container) return

    const initial = initialRef.current
    const setup: CodeMirrorSetup = {
      language: initial.language,
      readOnly: initial.readOnly,
      onChange: (next) => onChangeRef.current?.(next),
      theme: initial.theme,
      fontFamily: EDITOR_FONT_FAMILY,
    }

    const view = new EditorView({
      state: createEditorState(initial.value, setup),
      parent: container,
    })

    viewRef.current = view
    onMountRef.current?.(createEditorHandle(view))

    return () => {
      view.destroy()
      viewRef.current = null
    }
  }, [])

  useEffect(() => {
    const view = viewRef.current
    if (!view) return
    const current = view.state.doc.toString()
    if (current === value) return

    // Swapping the whole document resets undo history, which is what a value
    // pushed in from outside (a reload, a reset) should do.
    view.dispatch({
      changes: { from: 0, to: current.length, insert: value },
      selection: {
        anchor: Math.min(view.state.selection.main.anchor, value.length),
      },
    })
  }, [value])

  useEffect(() => {
    const view = viewRef.current
    if (!view) return
    view.dispatch({
      effects: reconfigureTheme({ theme, fontFamily: EDITOR_FONT_FAMILY }),
    })
  }, [theme])

  useEffect(() => {
    const view = viewRef.current
    if (!view) return
    view.dispatch({ effects: reconfigureReadOnly(readOnly) })
  }, [readOnly])

  return (
    <div
      ref={containerRef}
      className={className}
      style={{ height, width: '100%', overflow: 'hidden' }}
    />
  )
}
