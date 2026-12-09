import { describe, expect, it } from 'vitest'

import { resolveDoubleClickAction } from './window-drag'

describe('window double-click policy', () => {
  it('follows the injected macOS system preference', () => {
    expect(resolveDoubleClickAction('minimize')).toBe('minimize')
    expect(resolveDoubleClickAction('none')).toBe('none')
  })

  it('falls back to the maximize toggle', () => {
    expect(resolveDoubleClickAction('toggleMaximize')).toBe('toggleMaximize')
    expect(resolveDoubleClickAction(undefined)).toBe('toggleMaximize')
    expect(resolveDoubleClickAction('something-else')).toBe('toggleMaximize')
    expect(resolveDoubleClickAction(null)).toBe('toggleMaximize')
  })
})
