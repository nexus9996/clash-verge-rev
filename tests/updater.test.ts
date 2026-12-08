import { describe, expect, it } from 'vitest'

import {
  isStableReleaseTag,
  parseAutobuildVersion,
  selectNewestPrerelease,
  selectReleaseAssets,
} from '../scripts/updater.mjs'

const release = (
  tag_name: string,
  overrides: Record<string, unknown> = {},
) => ({
  tag_name,
  prerelease: true,
  draft: false,
  ...overrides,
})

describe('selectNewestPrerelease', () => {
  it('picks the newest alpha by semver, not list order', () => {
    const selected = selectNewestPrerelease([
      release('v2.6.0-alpha.2'),
      release('v2.6.0-alpha.10'),
      release('v2.5.9-alpha.3'),
    ])

    expect(selected?.tag_name).toBe('v2.6.0-alpha.10')
  })

  it('selects alpha tags even when GitHub does not flag them prerelease', () => {
    const selected = selectNewestPrerelease([
      release('v2.6.0-rc.1'),
      release('v2.6.0-alpha.2', { prerelease: false }),
    ])

    expect(selected?.tag_name).toBe('v2.6.0-alpha.2')
  })

  it('prefers alpha releases over other prerelease channels', () => {
    const selected = selectNewestPrerelease([
      release('v2.6.0-rc.1'),
      release('v2.6.0-alpha.1'),
    ])

    expect(selected?.tag_name).toBe('v2.6.0-alpha.1')
  })

  it('falls back to the newest supported prerelease when no alpha exists', () => {
    const selected = selectNewestPrerelease([
      release('v2.6.0-beta.2'),
      release('v2.6.0-rc.1'),
      release('v2.5.9-beta.9'),
    ])

    expect(selected?.tag_name).toBe('v2.6.0-rc.1')
  })

  it('ignores stable tags, drafts and unsupported suffixes', () => {
    const selected = selectNewestPrerelease([
      release('v2.7.0', { prerelease: false }),
      release('v2.6.0-alpha.9', { draft: true }),
      release('v2.6.0-snapshot.4'),
      release('v2.6.0-alpha.1'),
    ])

    expect(selected?.tag_name).toBe('v2.6.0-alpha.1')
  })

  it('returns null when no publishable prerelease exists', () => {
    expect(selectNewestPrerelease([])).toBeNull()
    expect(
      selectNewestPrerelease([release('v2.7.0', { prerelease: false })]),
    ).toBeNull()
  })
})

describe('parseAutobuildVersion', () => {
  it('extracts the version the artifacts were built with', () => {
    expect(
      parseAutobuildVersion([
        { name: 'Clash.Verge_2.9.0-a.1_x64-setup.exe' },
        { name: 'Clash.Verge_2.9.0-a.1_aarch64.dmg' },
      ]),
    ).toBe('2.9.0-a.1')
  })

  it('skips assets that carry no version', () => {
    expect(
      parseAutobuildVersion([
        { name: 'latest.json' },
        { name: 'Clash.Verge_2.10.1_amd64.deb' },
      ]),
    ).toBe('2.10.1')
  })

  it('returns null when no asset names a version', () => {
    expect(parseAutobuildVersion([])).toBeNull()
    expect(
      parseAutobuildVersion([{ name: 'Clash.Verge_x64-setup.exe' }]),
    ).toBeNull()
  })

  it('does not read a digest or architecture as the version', () => {
    expect(
      parseAutobuildVersion([
        { name: 'Clash.Verge_2.9.0-a.1_x64-setup.exe.sig' },
        { name: 'checksums_a1b2c3d4' },
      ]),
    ).toBe('2.9.0-a.1')
  })

  it('keeps the build metadata an autobuild tag puts in the version', () => {
    expect(
      parseAutobuildVersion([
        { name: 'latest.json' },
        { name: 'Clash.Verge_2.6.0+autobuild.1208.6fcbad2_x64-setup.exe' },
      ]),
    ).toBe('2.6.0+autobuild.1208.6fcbad2')
  })
})

describe('selectReleaseAssets', () => {
  it('drops assets left over from an older build', () => {
    const names = selectReleaseAssets(
      [
        { name: 'Clash.Verge_2.6.0+autobuild.1208.abc_x64-setup.exe' },
        { name: 'Clash.Verge_2.5.9+autobuild.1026.old_amd64.deb' },
        { name: 'latest.json' },
      ],
      '2.6.0+autobuild.1208.abc',
    ).map((asset) => asset.name)

    expect(names).toEqual([
      'Clash.Verge_2.6.0+autobuild.1208.abc_x64-setup.exe',
    ])
  })

  it('returns every asset when the version is unknown', () => {
    const assets = [{ name: 'a_1.0.0_x' }, { name: 'b_2.0.0_y' }]
    expect(selectReleaseAssets(assets, null)).toEqual(assets)
    expect(selectReleaseAssets(undefined, null)).toEqual([])
  })

  it('keeps rpm assets, whose name separates the version with dashes', () => {
    const version = '2.6.0+autobuild.1208.640ebff'
    const names = selectReleaseAssets(
      [
        { name: `Clash.Verge-${version}-1.x86_64.rpm` },
        { name: `Clash.Verge-${version}-1.x86_64.rpm.sig` },
        { name: 'Clash.Verge-2.5.9+autobuild.1026.aaa-1.x86_64.rpm' },
      ],
      version,
    ).map((asset) => asset.name)

    expect(names).toEqual([
      `Clash.Verge-${version}-1.x86_64.rpm`,
      `Clash.Verge-${version}-1.x86_64.rpm.sig`,
    ])
  })
})

describe('isStableReleaseTag', () => {
  it('accepts semver release tags, with or without the v prefix', () => {
    expect(isStableReleaseTag('v2.6.0')).toBe(true)
    expect(isStableReleaseTag('2.6.0')).toBe(true)
  })

  it('rejects the updater channels own releases', () => {
    expect(isStableReleaseTag('updater')).toBe(false)
    expect(isStableReleaseTag('updater-alpha')).toBe(false)
    expect(isStableReleaseTag('autobuild')).toBe(false)
  })

  it('rejects prereleases and missing tags', () => {
    expect(isStableReleaseTag('v2.6.0-rc.1')).toBe(false)
    expect(isStableReleaseTag(null)).toBe(false)
  })
})
