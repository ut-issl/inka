/**
 * Starts the `inka serve` the tests of a review of format 2 run against: one
 * that records, on a throwaway copy of `e2e/fixtures/format-2` where `bob`
 * has placed a hold on the ground, so that nothing a test decides is ever
 * written into the repository.
 */

import { spawn, spawnSync } from 'node:child_process'
import { cpSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const [port, approver] = process.argv.slice(2)
const fixture = fileURLToPath(new URL('./fixtures/format-2', import.meta.url))
const project = mkdtempSync(join(tmpdir(), 'inka-e2e-format-2-'))
cpSync(fixture, project, { recursive: true })

const held = spawnSync(
  'cargo',
  ['run', '--locked', '-p', 'inka-cli', '--', 'review', '--path', project, '--as', 'bob', 'ground', '--hold', '--comment', 'the ground is not given'],
  { stdio: 'inherit' },
)
if (held.status !== 0) {
  rmSync(project, { recursive: true, force: true })
  process.exit(held.status ?? 1)
}

const server = spawn(
  'cargo',
  ['run', '--locked', '-p', 'inka-cli', '--', 'serve', project, '--port', port, '--as', approver],
  { stdio: 'inherit' },
)

const stop = () => {
  server.kill()
  rmSync(project, { recursive: true, force: true })
}
process.on('SIGTERM', stop)
process.on('SIGINT', stop)
server.on('exit', (code) => {
  rmSync(project, { recursive: true, force: true })
  process.exit(code ?? 0)
})
