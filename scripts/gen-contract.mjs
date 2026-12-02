import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

const ROOT = path.resolve(import.meta.dirname, '..')
const BINDINGS = path.join(ROOT, 'src/services/bindings.ts')
const TAURI_DIR = path.join(ROOT, 'src-tauri')
const SIDECAR_DIR = path.join(TAURI_DIR, 'sidecar')
const PLATFORM_CONF = { darwin: 'macos', linux: 'linux', win32: 'windows' }
const args = process.argv.slice(2)
if (args.length > 1 || (args.length === 1 && args[0] !== '--check')) {
  console.error('usage: gen-contract.mjs [--check]')
  process.exit(2)
}
const check = args[0] === '--check'
const temporary = check
  ? fs.mkdtempSync(path.join(os.tmpdir(), 'verge-contract-'))
  : null
const output = temporary ? path.join(temporary, 'bindings.ts') : BINDINGS

/**
 * `tauri-build` fails when an `externalBin` has no file for the host triple.
 * Provision empty placeholders for anything missing and remove them afterwards.
 * CI does the same before running this gate.
 */
function provisionMissingSidecars() {
  const host = execFileSync('rustc', ['-vV'], { encoding: 'utf8' }).match(
    /^host: (\S+)$/m,
  )?.[1]
  if (!host) throw new Error('could not read the host triple from rustc -vV')
  const exe = process.platform === 'win32' ? '.exe' : ''
  const created = []
  const confs = ['tauri.conf.json']
  const platformConf = PLATFORM_CONF[process.platform]
  if (platformConf) confs.push(`tauri.${platformConf}.conf.json`)

  for (const conf of confs) {
    const confPath = path.join(TAURI_DIR, conf)
    if (!fs.existsSync(confPath)) continue
    const bins = JSON.parse(fs.readFileSync(confPath, 'utf8'))?.bundle
      ?.externalBin
    if (!Array.isArray(bins)) continue
    for (const bin of bins) {
      const target = path.join(
        TAURI_DIR,
        bin.replace(/^\.\//, '').replace(/^\//, ''),
      )
      const withTriple = `${target}-${host}${exe}`
      if (fs.existsSync(withTriple)) continue
      fs.mkdirSync(path.dirname(withTriple), { recursive: true })
      fs.writeFileSync(withTriple, '')
      created.push(withTriple)
    }
  }
  return created
}

const placeholders = provisionMissingSidecars()
try {
  execFileSync(
    'cargo',
    [
      'run',
      '-p',
      'clash-verge',
      '--example',
      'frontend-contract',
      '--locked',
      '-q',
      ...(check ? ['--', output] : []),
    ],
    { cwd: ROOT, stdio: 'inherit' },
  )
  const formatted = execFileSync(
    process.execPath,
    ['fmt', '--no-script', '--stdin-filepath', BINDINGS],
    { cwd: ROOT, input: fs.readFileSync(output) },
  )
  if (check) {
    if (!formatted.equals(fs.readFileSync(BINDINGS))) {
      console.error(
        'IPC bindings are out of date. Run bun run gen:contract and commit the generated file.',
      )
      process.exitCode = 1
    }
  } else {
    fs.writeFileSync(BINDINGS, formatted)
  }
} finally {
  if (temporary) fs.rmSync(temporary, { recursive: true, force: true })
  for (const placeholder of placeholders) {
    fs.rmSync(placeholder, { force: true })
  }
}
