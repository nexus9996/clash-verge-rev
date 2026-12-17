import {
  CloseFullscreenRounded,
  ContentPasteRounded,
  OpenInFullRounded,
  RestartAltRounded,
} from '@mui/icons-material'
import {
  Box,
  Button,
  ButtonGroup,
  Dialog,
  DialogActions,
  DialogContent,
  DialogTitle,
  IconButton,
} from '@mui/material'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { useLockFn } from 'ahooks'
import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { BaseLoadingOverlay } from '@/components/base'
import {
  CodeMirrorEditor,
  type CodeMirrorHandle,
} from '@/components/base/codemirror'
import { showNotice } from '@/services/notice-service'
import debounce from '@/utils/debounce'

const appWindow = getCurrentWebviewWindow()

export interface EditorViewerProps {
  open: boolean
  title?: string | ReactNode
  description?: ReactNode
  value: string
  language: 'yaml' | 'javascript' | 'css'
  path: string
  readOnly?: boolean
  loading?: boolean
  dirty?: boolean
  saveDisabled?: boolean
  onChange?: (value: string) => void
  onSave?: () => void | Promise<void>
  onResetToDefault?: () => void
  onClose: () => void
}

export const EditorViewer = ({
  open,
  title,
  description,
  value,
  language,
  readOnly = false,
  loading = false,
  dirty,
  saveDisabled = false,
  onChange,
  onSave,
  onResetToDefault,
  onClose,
}: EditorViewerProps) => {
  const { t } = useTranslation()
  const [isMaximized, setIsMaximized] = useState(false)
  const handleRef = useRef<CodeMirrorHandle | null>(null)

  const resolvedTitle = title ?? t('profiles.components.menu.editFile')
  const disableSave = loading || saveDisabled || dirty === false

  const syncMaximizedState = useCallback(async () => {
    try {
      setIsMaximized(await appWindow.isMaximized())
    } catch {
      setIsMaximized(false)
    }
  }, [])

  const handleSave = useLockFn(async () => {
    try {
      if (!readOnly) {
        await onSave?.()
      }
      onClose()
    } catch (error) {
      showNotice.error(error)
    }
  })

  const handleClose = () => {
    try {
      onClose()
    } catch (error) {
      showNotice.error(error)
    }
  }

  const handlePaste = useLockFn(async () => {
    try {
      if (readOnly || loading || !handleRef.current) return

      const text = await navigator.clipboard.readText()
      if (!text) return

      handleRef.current.insertText(text)
      handleRef.current.focus()
    } catch (error) {
      showNotice.error(error)
    }
  })

  const handleToggleMaximize = useLockFn(async () => {
    try {
      await appWindow.toggleMaximize()
      await syncMaximizedState()
      handleRef.current?.layout()
    } catch (error) {
      showNotice.error(error)
    }
  })

  useEffect(() => {
    if (!open) return
    void syncMaximizedState()
  }, [open, syncMaximizedState])

  useEffect(() => {
    if (!open) return

    const onResized = debounce(() => {
      void syncMaximizedState()
      try {
        handleRef.current?.layout()
      } catch {
        // Ignore transient layout errors during window transitions.
      }
    }, 100)

    const unlistenResized = appWindow.onResized(onResized).catch(console.warn)

    return () => {
      unlistenResized.then((unlisten) => unlisten?.()).catch(console.warn)
    }
  }, [open, syncMaximizedState])

  return (
    <Dialog
      open={open}
      onClose={handleClose}
      maxWidth="xl"
      fullWidth
      disableEnforceFocus
    >
      <DialogTitle>{resolvedTitle}</DialogTitle>

      <DialogContent
        sx={{
          width: 'auto',
          height: 'calc(100vh - 185px)',
          display: 'flex',
          flexDirection: 'column',
          overflow: 'hidden',
        }}
      >
        {description}
        <Box
          sx={{
            position: 'relative',
            flex: '1 1 auto',
            minHeight: 0,
            border: 1,
            borderColor: 'divider',
            borderRadius: 1,
            bgcolor: 'background.paper',
            overflow: 'hidden',
          }}
        >
          <BaseLoadingOverlay isLoading={loading} />
          {!loading && (
            <CodeMirrorEditor
              value={value}
              language={language}
              readOnly={readOnly}
              onChange={(nextValue) => onChange?.(nextValue)}
              onMount={(handle) => {
                handleRef.current = handle
              }}
            />
          )}
        </Box>

        <ButtonGroup
          variant="contained"
          sx={{ position: 'absolute', left: '14px', bottom: '8px' }}
        >
          <IconButton
            size="medium"
            color="inherit"
            sx={{ display: readOnly ? 'none' : '' }}
            title={t('profiles.page.importForm.actions.paste')}
            disabled={loading}
            onClick={() => {
              void handlePaste()
            }}
          >
            <ContentPasteRounded fontSize="inherit" />
          </IconButton>
          <IconButton
            size="medium"
            color="inherit"
            title={t(
              isMaximized ? 'shared.window.minimize' : 'shared.window.maximize',
            )}
            onClick={() => {
              void handleToggleMaximize()
            }}
          >
            {isMaximized ? <CloseFullscreenRounded /> : <OpenInFullRounded />}
          </IconButton>
        </ButtonGroup>
      </DialogContent>

      <DialogActions>
        {!readOnly && onResetToDefault && (
          <Button
            onClick={onResetToDefault}
            variant="outlined"
            color="warning"
            startIcon={<RestartAltRounded />}
            disabled={loading}
          >
            {t('shared.actions.resetToDefault')}
          </Button>
        )}
        <Button onClick={handleClose} variant="outlined">
          {t(readOnly ? 'shared.actions.close' : 'shared.actions.cancel')}
        </Button>
        {!readOnly && (
          <Button
            onClick={() => {
              void handleSave()
            }}
            variant="contained"
            disabled={disableSave}
          >
            {t('shared.actions.save')}
          </Button>
        )}
      </DialogActions>
    </Dialog>
  )
}
