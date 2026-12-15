import { useEffect, useRef, useState } from 'react'
import type { BaseConfig } from 'tauri-plugin-mihomo-api'

import { useAppRefreshers, useClashConfigData } from '@/hooks/data'
import { patchClashMode } from '@/services/cmds'
import { mutate } from '@/services/mutate'
import { setCacheData } from '@/services/query-client'
import { useRunState } from '@/store/app-store-context'

import { type ClashMode, resolveClashMode } from './clash-mode'
import { useClashMode, useRuntimeConfig } from './use-clash'

export const useClashModeController = () => {
  const { clashConfig, isClashConfigPending } = useClashConfigData()
  const { refreshClashConfig } = useAppRefreshers()
  const runningMode = useRunState()?.mode
  const live = resolveClashMode(clashConfig?.mode)
  const saved = useClashMode(!live)
  const runtime = useRuntimeConfig(!live)
  const [optimistic, setOptimistic] = useState<{ mode: ClashMode }>()

  // SWR may exhaust its retries before the core starts accepting requests.
  const retriedConfigRef = useRef(false)
  useEffect(() => {
    if (runningMode === 'NotRunning') {
      retriedConfigRef.current = false
      return
    }
    if (!runningMode || isClashConfigPending || retriedConfigRef.current) {
      return
    }
    if (resolveClashMode(clashConfig?.mode)) return

    retriedConfigRef.current = true
    void refreshClashConfig()
  }, [runningMode, isClashConfigPending, clashConfig?.mode, refreshClashConfig])

  const onChangeMode = async (mode: ClashMode) => {
    const intent = { mode }
    setOptimistic(intent)
    try {
      const result = await mutate(() => patchClashMode(mode), {
        id: 'patch-clash-mode',
        onFulfilled: () => {
          void setCacheData(['getClashMode'], mode)
          void setCacheData<BaseConfig>(['getClashConfig'], (old) =>
            old ? { ...old, mode } : old,
          )
        },
      })
      if (!result.ok) return
    } catch {
      // mutate already reported the failed command.
      return
    } finally {
      setOptimistic((current) => (current === intent ? undefined : current))
    }
    await Promise.allSettled([refreshClashConfig(), saved.refetch()])
  }

  return {
    currentMode:
      optimistic?.mode ??
      resolveClashMode(live, saved.data, runtime.data?.mode),
    isPending: isClashConfigPending || saved.isPending || runtime.isPending,
    onChangeMode,
  }
}
