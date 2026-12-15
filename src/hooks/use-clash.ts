import i18n from 'i18next'
import { useCallback } from 'react'
import { getVersion } from 'tauri-plugin-mihomo-api'

import {
  getClashInfo,
  getClashMode,
  getRuntimeConfig,
  patchClashConfig,
} from '@/services/cmds'
import { mutate } from '@/services/mutate'
import {
  revalidateQuery,
  setCacheData,
  useQuery,
} from '@/services/query-client'

type MutateClashUpdater =
  | ((old: IConfigData | undefined) => IConfigData | undefined)
  | IConfigData
  | undefined

const PORT_KEYS = [
  'port',
  'socks-port',
  'mixed-port',
  'redir-port',
  'tproxy-port',
] as const

type ClashInfoPatch = Partial<
  Pick<
    IConfigData,
    | 'port'
    | 'socks-port'
    | 'mixed-port'
    | 'redir-port'
    | 'tproxy-port'
    | 'external-controller'
    | 'secret'
  >
>

const hasClashInfoPayload = (patch: ClashInfoPatch) =>
  PORT_KEYS.some((key) => patch[key] != null) ||
  patch['external-controller'] != null ||
  patch.secret != null

const validatePortRange = (port: number) => {
  if (port < 1000) {
    throw new Error(
      i18n.t(($) => $.settings.modals.clashPort.messages.portTooLow),
    )
  }
  if (port > 65535) {
    throw new Error(
      i18n.t(($) => $.settings.modals.clashPort.messages.portTooHigh),
    )
  }
}

const validatePorts = (patch: ClashInfoPatch) => {
  PORT_KEYS.forEach((key) => {
    const port = patch[key]
    if (!port) return
    validatePortRange(port)
  })
}

export const useRuntimeConfig = (shouldFetch: boolean = true) => {
  return useQuery({
    queryKey: ['getRuntimeConfig'],
    queryFn: getRuntimeConfig,
    enabled: shouldFetch,
    // The runtime document carries the whole proxy map; a navigation burst must
    // not re-pull it. Writers refresh it explicitly through `mutateClash`.
    staleTime: 60_000,
  })
}

/** Core version string alone; consumers that only compare versions must not pull the runtime config. */
export const useClashVersion = () => {
  const { data } = useQuery({
    queryKey: ['getVersion'],
    queryFn: getVersion,
  })
  return data?.version
}

// Fault-tolerant fallback for the current proxy mode, read straight from the
// saved clash config on the backend (bypasses the strict BaseConfig path).
export const useClashMode = (shouldFetch: boolean = true) => {
  return useQuery({
    queryKey: ['getClashMode'],
    queryFn: getClashMode,
    enabled: shouldFetch,
  })
}

export const useClash = () => {
  const { data: clash } = useRuntimeConfig()

  const { data: versionData, refetch: mutateVersion } = useQuery({
    queryKey: ['getVersion'],
    queryFn: getVersion,
  })

  // Stable identity: consumers pass mutateClash into their own callbacks.
  // revalidateQuery hits the same cache key refetch would, without capturing
  // the per-render refetch closure.
  const mutateClash = useCallback(
    (updater?: MutateClashUpdater, revalidate?: boolean) => {
      if (updater === undefined) {
        return revalidateQuery(['getRuntimeConfig'])
      }
      void setCacheData<IConfigData>(['getRuntimeConfig'], updater)
      if (revalidate !== false) {
        return revalidateQuery(['getRuntimeConfig'])
      }
      return Promise.resolve()
    },
    [],
  )

  // `mutate` serializes writes with the same id, so concurrent patches queue
  // instead of being dropped by a lock.
  const patchClash = async (patch: Partial<IConfigData>) => {
    const result = await mutate(() => patchClashConfig(patch), {
      id: 'patch-clash-config',
      revalidate: [['getRuntimeConfig']],
      errorNotice: false,
    })
    if (!result.ok) {
      throw new Error(i18n.t(($) => $.shared.feedback.errors.operationFailed))
    }
  }

  const version = versionData?.meta
    ? `${versionData.version} Mihomo`
    : versionData?.version || '-'

  return {
    clash,
    version,
    coreVersion: versionData?.version,
    mutateClash,
    mutateVersion,
    patchClash,
  }
}

export const useClashInfo = () => {
  const { data: clashInfo, refetch: mutateInfo } = useQuery({
    queryKey: ['getClashInfo'],
    queryFn: getClashInfo,
  })

  const patchInfo = async (patch: ClashInfoPatch) => {
    if (!hasClashInfoPayload(patch)) return

    validatePorts(patch)

    const result = await mutate(() => patchClashConfig(patch), {
      id: 'patch-clash-info',
      revalidate: [['getClashInfo'], ['getClashConfig']],
      errorNotice: false,
    })
    if (!result.ok) {
      throw new Error(i18n.t(($) => $.shared.feedback.errors.operationFailed))
    }
  }

  const invalidateClashConfig = useCallback(
    () => revalidateQuery(['getClashConfig']),
    [],
  )

  return {
    clashInfo,
    mutateInfo,
    patchInfo,
    invalidateClashConfig,
  }
}
