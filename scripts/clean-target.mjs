// Reports the Cargo target directory size and compacts it with cargo-gc on request.

import { execFileSync } from 'node:child_process'
import { existsSync, readdirSync, statSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const APPLY = process.argv.slice(2).includes('--apply')
const TARGET_DIR = process.env.CARGO_TARGET_DIR
  ? resolve(process.env.CARGO_TARGET_DIR)
  : join(ROOT, 'target')
const PROFILES = ['debug', 'release']

const walkBytes = (dir) => {
  let total = 0
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name)
    try {
      total += entry.isDirectory() ? walkBytes(path) : statSync(path).size
    } catch {
      // A racing cache cleanup can remove entries mid-scan.
    }
  }
  return total
}

const dirBytes = (dir) => {
  try {
    const kilobytes = execFileSync('du', ['-sk', dir], {
      encoding: 'utf8',
    }).split('\t')[0]
    return Number(kilobytes) * 1024
  } catch {
    return walkBytes(dir)
  }
}

const format = (bytes) => `${(bytes / 1024 ** 3).toFixed(2)} GiB`

const hasCargo = (args) => {
  try {
    execFileSync('cargo', args, { stdio: 'ignore' })
    return true
  } catch {
    return false
  }
}

if (!existsSync(TARGET_DIR)) {
  console.log(`No Cargo target directory at ${TARGET_DIR}`)
  process.exit(0)
}

console.log(`target: ${TARGET_DIR} (${format(dirBytes(TARGET_DIR))})`)
for (const name of PROFILES.filter((profile) =>
  existsSync(join(TARGET_DIR, profile)),
)) {
  console.log(`  ${name}: ${format(dirBytes(join(TARGET_DIR, name)))}`)
}

if (!APPLY) {
  console.log('dry run; pass --apply to compact with cargo-gc or cargo-steward')
  process.exit(0)
}

if (hasCargo(['gc', '--version'])) {
  execFileSync('cargo', ['gc', '--unused'], { cwd: ROOT, stdio: 'inherit' })
} else if (hasCargo(['steward', '--version'])) {
  execFileSync('cargo', ['steward', 'gc', '--apply'], {
    cwd: ROOT,
    stdio: 'inherit',
  })
} else {
  console.error('cargo-gc or cargo-steward is required: cargo install cargo-gc')
  process.exit(2)
}

console.log(`after: ${format(dirBytes(TARGET_DIR))}`)
