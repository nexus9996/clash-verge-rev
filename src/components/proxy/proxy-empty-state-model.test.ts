import { expect, test } from 'vitest'

import {
  resolveEmptyListReason,
  resolveProxyListState,
} from './proxy-empty-state-model'

const settled = {
  mode: 'rule',
  isProfilesPending: false,
  isProxyViewPending: false,
  isRunningModePending: false,
}

test('a settled view renders even when no GUI subscription is active', () => {
  expect(resolveProxyListState(settled)).toEqual({ kind: 'render' })
})

test('the observed empty list still names the missing subscription', () => {
  expect(
    resolveEmptyListReason({
      runningMode: 'Service',
      isProxyViewError: false,
      profiles: { current: null, items: [] },
    }),
  ).toBe('no-subscriptions')
})

test('a stopped core outranks the subscription reason', () => {
  expect(
    resolveEmptyListReason({
      runningMode: 'NotRunning',
      isProxyViewError: false,
      profiles: { current: null, items: [] },
    }),
  ).toBe('core-unavailable')
})

test('a running core with no renderable group reports missing proxy info', () => {
  expect(
    resolveEmptyListReason({
      runningMode: 'Service',
      isProxyViewError: false,
      profiles: {
        current: 'abc',
        items: [{ uid: 'abc', type: 'remote' }],
      },
    }),
  ).toBe('no-proxy-info')
})
