import { expect, test } from 'vitest'

import { DEFAULT_DNS_CONFIG } from './dns-config'

const LOOPBACK_LOGIN_HOSTS = [
  'localhost.ptlogin2.qq.com',
  'localhost.weixin.qq.com',
]

test('the default fake-ip filter keeps loopback login hosts off fake DNS', () => {
  const filter = DEFAULT_DNS_CONFIG['fake-ip-filter']

  for (const host of LOOPBACK_LOGIN_HOSTS) {
    expect(filter).toContain(host)
  }
  expect(new Set(filter).size).toBe(filter.length)
})
