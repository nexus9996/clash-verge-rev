import { getCurrentWindow } from '@tauri-apps/api/window'
import { useEffect, useState } from 'react'

import debounce from '@/utils/debounce'

export const useWindowMaximized = (enabled: boolean) => {
  const [maximized, setMaximized] = useState(false)
  const [fullscreen, setFullscreen] = useState(false)

  useEffect(() => {
    if (!enabled) return

    const currentWindow = getCurrentWindow()
    let isUnmounted = false

    const syncWindowState = async () => {
      if (isUnmounted) return
      try {
        const [nextMaximized, nextFullscreen] = await Promise.all([
          currentWindow.isMaximized(),
          currentWindow.isFullscreen(),
        ])
        if (isUnmounted) return
        setMaximized(nextMaximized)
        setFullscreen(nextFullscreen)
      } catch (error) {
        console.warn('[useWindowMaximized] 读取窗口状态失败:', error)
      }
    }

    void syncWindowState()

    const unlistenPromise = currentWindow.onResized(
      debounce(syncWindowState, 300),
    )

    return () => {
      isUnmounted = true
      unlistenPromise
        .then((unlisten) => unlisten())
        .catch((err) =>
          console.warn('[useWindowMaximized] 清理监听器失败:', err),
        )
    }
  }, [enabled])

  // The custom frame is hidden in fullscreen, so the state is only read while it is shown.
  return { maximized, fullscreen, setMaximized }
}
