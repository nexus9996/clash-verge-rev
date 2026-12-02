export type ProxyEmptyStateReason =
  | 'no-subscriptions'
  | 'inactive-subscription'
  | 'core-unavailable'
  | 'no-proxy-info'

type ProfileSummary = {
  current?: string | null
  items?: Array<{
    uid?: string | null
    type?: string | null
  }> | null
}

interface ProxyListStateInput {
  mode: string
  isProfilesPending: boolean
  isProxyViewPending: boolean
  isRunningModePending: boolean
}

const isSubscriptionProfile = (item: { type?: string | null }): boolean =>
  item.type === 'remote' || item.type === 'local'

/** Decides only pre-render states; the built list owns whether it has renderable content. */
export type ProxyListState =
  | { kind: 'direct' }
  | { kind: 'loading' }
  | { kind: 'render' }

export const resolveProxyListState = ({
  mode,
  isProfilesPending,
  isProxyViewPending,
  isRunningModePending,
}: ProxyListStateInput): ProxyListState => {
  if (mode === 'direct') return { kind: 'direct' }

  if (isProfilesPending || isProxyViewPending || isRunningModePending) {
    return { kind: 'loading' }
  }

  return { kind: 'render' }
}

/** Explains an empty list only after the renderer observes it. */
export const resolveEmptyListReason = ({
  runningMode,
  isProxyViewError,
  profiles,
}: {
  runningMode?: string
  isProxyViewError: boolean
  profiles?: ProfileSummary
}): ProxyEmptyStateReason => {
  if (runningMode === 'NotRunning' || isProxyViewError) {
    return 'core-unavailable'
  }

  if (profiles) {
    const subscriptions = (profiles.items ?? []).filter(isSubscriptionProfile)
    if (subscriptions.length === 0) return 'no-subscriptions'
    if (!subscriptions.some((item) => item.uid === profiles.current)) {
      return 'inactive-subscription'
    }
  }

  return 'no-proxy-info'
}
