import { getCurrentWindow } from '@tauri-apps/api/window'
import { type PointerEvent, useCallback, useEffect } from 'react'
import { useTranslation } from 'react-i18next'

import getSystem from '@/utils/get-system'
import { startWindowDragging } from '@/utils/window-drag'

const OS = getSystem()

const RESIZE_HANDLES = [
  { direction: 'North', position: 'north' },
  { direction: 'NorthEast', position: 'north-east' },
  { direction: 'East', position: 'east' },
  { direction: 'SouthEast', position: 'south-east' },
  { direction: 'South', position: 'south' },
  { direction: 'SouthWest', position: 'south-west' },
  { direction: 'West', position: 'west' },
  { direction: 'NorthWest', position: 'north-west' },
] as const

export const WindowResizeHandles = ({ maximized }: { maximized: boolean }) => {
  const startResizeDragging = useCallback(
    (event: PointerEvent<HTMLDivElement>) => {
      if (event.button !== 0) return

      event.preventDefault()
      const direction = event.currentTarget.dataset.resizeDirection
      const handle = RESIZE_HANDLES.find((item) => item.direction === direction)

      if (handle) {
        void getCurrentWindow()
          .startResizeDragging(handle.direction)
          .catch((error) =>
            console.warn('[WindowResizeHandles] 调整窗口大小失败:', error),
          )
      }
    },
    [],
  )

  if (OS !== 'linux' || maximized) return null

  return (
    <div className="window-resize-handles" aria-hidden="true">
      {RESIZE_HANDLES.map(({ direction, position }) => (
        <div
          key={direction}
          className={`window-resize-handle window-resize-handle--${position}`}
          data-resize-direction={direction}
          onPointerDown={startResizeDragging}
        />
      ))}
    </div>
  )
}

type CaptionAction = 'minimize' | 'maximize' | 'close'

// Windows and the common Linux desktop layout share the same order; the size and
// hover treatment differ per platform in the stylesheet.
const CAPTION_ACTIONS: CaptionAction[] = ['minimize', 'maximize', 'close']

const CaptionIcon = ({
  action,
  maximized,
}: {
  action: CaptionAction
  maximized: boolean
}) => {
  if (action === 'minimize') {
    return (
      <svg viewBox="0 0 10 10" aria-hidden="true">
        <path d="M2 5h6" />
      </svg>
    )
  }

  if (action === 'close') {
    return (
      <svg viewBox="0 0 10 10" aria-hidden="true">
        <path d="M2 2l6 6M8 2l-6 6" />
      </svg>
    )
  }

  if (maximized) {
    return (
      <svg viewBox="0 0 10 10" aria-hidden="true">
        <path d="M3.5 1.5h5v5" />
        <rect x="1.5" y="3.5" width="5" height="5" />
      </svg>
    )
  }

  return (
    <svg viewBox="0 0 10 10" aria-hidden="true">
      <rect x="2" y="2" width="6" height="6" />
    </svg>
  )
}

export const WindowControls = ({
  maximized,
  setMaximized,
}: {
  maximized: boolean
  setMaximized: (value: boolean) => void
}) => {
  const { t } = useTranslation()

  const close = useCallback(async () => {
    // Delay one frame so the UI can clear :hover before the window hides.
    await new Promise((resolve) => setTimeout(resolve, 20))
    await getCurrentWindow().close()
  }, [])

  const minimize = useCallback(async () => {
    // Delay one frame so the UI can clear :hover before the window hides.
    await new Promise((resolve) => setTimeout(resolve, 10))
    await getCurrentWindow().minimize()
  }, [])

  const toggleMaximize = useCallback(async () => {
    const currentWindow = getCurrentWindow()
    if (await currentWindow.isMaximized()) {
      await currentWindow.unmaximize()
      setMaximized(false)
    } else {
      await currentWindow.maximize()
      setMaximized(true)
    }
  }, [setMaximized])

  useEffect(() => {
    getCurrentWindow().setMinimizable(true)
  }, [])

  const handlers: Record<CaptionAction, () => void> = {
    minimize: () => void minimize(),
    maximize: () => void toggleMaximize(),
    close: () => void close(),
  }

  const labels: Record<CaptionAction, string> = {
    minimize: t('shared.window.minimize'),
    maximize: t('shared.window.maximize'),
    close: t('shared.actions.close'),
  }

  return (
    <div className="caption-controls" onMouseDown={startWindowDragging}>
      {CAPTION_ACTIONS.map((action) => (
        <button
          key={action}
          type="button"
          className={`caption-button caption-button--${action}`}
          aria-label={labels[action]}
          title={labels[action]}
          onClick={handlers[action]}
        >
          <CaptionIcon action={action} maximized={maximized} />
        </button>
      ))}
    </div>
  )
}
