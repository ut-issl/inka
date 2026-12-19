/**
 * Starts the `inka serve` the tests of the policy page run against: one that
 * records unsigned, on a throwaway copy of `e2e/fixtures/policy`, so that
 * nothing a test decides is ever written into the repository. The fixture is
 * of format 3 and has a policy no one has accepted.
 */

import { spawn } from 'node:child_process'
import { cpSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const [port, approver] = process.argv.slice(2)
const fixture = fileURLToPath(new URL('./fixtures/policy', import.meta.url))
const project = mkdtempSync(join(tmpdir(), 'inka-e2e-policy-'))
cpSync(fixture, project, { recursive: true })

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
