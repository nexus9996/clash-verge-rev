import { useEffect, useRef } from 'react'
import useSWR, {
  type SWRConfiguration,
  type SWRResponse,
  mutate as swrMutate,
} from 'swr'

type QueryKey = string | readonly unknown[]
type QueryDataUpdater<T> =
  | T
  | undefined
  | ((current: T | undefined) => T | undefined)

type QueryOptions<T> = {
  queryKey: QueryKey
  queryFn: () => Promise<T> | T
  enabled?: boolean
  initialData?: T | (() => T | undefined)
  placeholderData?: T | (() => T | undefined)
  staleTime?: number
  retry?: number | false
  retryDelay?: number | ((attempt: number) => number)
  refetchInterval?: number | false
  refetchIntervalInBackground?: boolean
  revalidateOnMount?: boolean
  refetchOnWindowFocus?: boolean
  refetchOnReconnect?: boolean
}

type QueryResult<T> = SWRResponse<T> & {
  isFetching: boolean
  isPending: boolean
  refetch: () => Promise<{ data: T | undefined }>
}

const DEFAULT_ERROR_RETRY_COUNT = 3

/**
 * SWR merges per-hook config over the global config, so an explicit
 * `undefined` would override the shared retry budget and retry forever.
 * Resolve the caller's intent against the fallback before passing it on.
 */
export const resolveErrorRetryCount = (
  retry: number | false | undefined,
  fallback: number,
) => {
  if (retry === undefined) return fallback
  return retry === false ? 0 : retry
}

const resolveDedupingInterval = (
  staleTime: number | undefined,
  fallback: number,
) => staleTime ?? fallback

export const swrConfig: SWRConfiguration = {
  dedupingInterval: 2000,
  errorRetryCount: DEFAULT_ERROR_RETRY_COUNT,
  errorRetryInterval: 5000,
  revalidateOnFocus: false,
}

export const setCacheData = <T>(
  queryKey: QueryKey,
  updaterOrData: QueryDataUpdater<T>,
) =>
  swrMutate<T>(queryKey, updaterOrData, {
    populateCache: true,
    revalidate: false,
  })

export const revalidateQuery = (queryKey: QueryKey) => swrMutate(queryKey)

export const revalidateQueries = (queryKeys: readonly QueryKey[]) =>
  Promise.all(queryKeys.map(revalidateQuery))

export const removeCacheData = (queryKey: QueryKey) =>
  setCacheData(queryKey, undefined)

export const fetchCacheData = async <T>(
  queryKey: QueryKey,
  queryFn: () => Promise<T> | T,
) => {
  const data = await queryFn()
  await setCacheData(queryKey, data)
  return data
}

export function useQuery<T>(options: QueryOptions<T>): QueryResult<T> {
  const {
    queryKey,
    queryFn,
    enabled = true,
    initialData,
    placeholderData,
    retry,
    retryDelay,
    refetchInterval,
    refetchIntervalInBackground,
    revalidateOnMount,
    refetchOnWindowFocus,
    refetchOnReconnect,
    staleTime,
  } = options

  const queryKeyId =
    typeof queryKey === 'string' ? queryKey : JSON.stringify(queryKey)
  const fallbackCacheRef = useRef<{
    queryKeyId: string
    data: T | undefined
  } | null>(null)
  const fallbackDataSource = initialData ?? placeholderData
  let fallbackData: T | undefined
  if (typeof fallbackDataSource === 'function') {
    if (fallbackCacheRef.current?.queryKeyId !== queryKeyId) {
      fallbackCacheRef.current = {
        queryKeyId,
        data: (fallbackDataSource as () => T | undefined)(),
      }
    }
    fallbackData = fallbackCacheRef.current.data
  } else {
    fallbackCacheRef.current = null
    fallbackData = fallbackDataSource
  }
  const retryTimersRef = useRef<Set<ReturnType<typeof setTimeout>>>(new Set())
  useEffect(() => {
    const timers = retryTimersRef.current
    return () => {
      timers.forEach((timer) => clearTimeout(timer))
      timers.clear()
    }
  }, [queryKeyId])
  const errorRetryCount = resolveErrorRetryCount(
    retry,
    DEFAULT_ERROR_RETRY_COUNT,
  )
  const dedupingInterval = resolveDedupingInterval(
    staleTime,
    swrConfig.dedupingInterval ?? 2000,
  )
  const swr = useSWR<T>(enabled ? queryKey : null, queryFn, {
    dedupingInterval,
    errorRetryCount,
    errorRetryInterval:
      typeof retryDelay === 'number'
        ? retryDelay
        : swrConfig.errorRetryInterval,
    fallbackData,
    keepPreviousData: placeholderData !== undefined,
    onErrorRetry: (_error, _key, config, revalidate, { retryCount }) => {
      if (retryCount > errorRetryCount) return

      const interval =
        typeof retryDelay === 'function'
          ? retryDelay(Math.max(retryCount - 1, 0))
          : config.errorRetryInterval

      const timer = setTimeout(() => {
        retryTimersRef.current.delete(timer)
        revalidate({ retryCount, dedupe: true })
      }, interval)
      retryTimersRef.current.add(timer)
    },
    revalidateOnFocus: refetchOnWindowFocus,
    revalidateOnMount,
    revalidateOnReconnect: refetchOnReconnect ?? true,
    refreshInterval: refetchInterval || 0,
    refreshWhenHidden: refetchIntervalInBackground ?? false,
  })

  return {
    ...swr,
    isFetching: swr.isValidating,
    isPending: swr.isLoading,
    refetch: async () => ({ data: await swr.mutate() }),
  }
}
