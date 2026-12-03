/**
 * Starts the `inka serve` the hostile-text tests run against: the built
 * bundle, served by `inka` itself under the policy it sets, on a throwaway
 * copy of `e2e/fixtures/hostile` that records decisions.
 *
 * Unlike the other servers of the suite, no dev server stands in front of
 * this one. What is tested is what an installed `inka` hands a browser — the
 * bundle and the content security policy together — and a dev server serves
 * neither. The bundle is built into a directory of its own, so the build
 * never touches the one `inka` embeds while another server is compiling.
 */

import { execFileSync, spawn } from 'node:child_process'
import { cpSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const [port, approver] = process.argv.slice(2)
const web = fileURLToPath(new URL('..', import.meta.url))
const fixture = fileURLToPath(new URL('./fixtures/hostile', import.meta.url))
const scratch = mkdtempSync(join(tmpdir(), 'inka-e2e-hostile-'))
const project = join(scratch, 'project')
const bundle = join(scratch, 'bundle')
cpSync(fixture, project, { recursive: true })

const remove = () => rmSync(scratch, { recursive: true, force: true })

try {
  execFileSync('npx', ['vite', 'build', '--outDir', bundle, '--emptyOutDir', '--logLevel', 'error'], {
    cwd: web,
    stdio: 'inherit',
  })
} catch (error) {
  remove()
  throw error
}

const server = spawn(
  'cargo',
  ['run', '--locked', '-p', 'inka-cli', '--', 'serve', project, '--port', port, '--as', approver, '--assets', bundle],
  { stdio: 'inherit' },
)

const stop = () => {
  server.kill()
  remove()
}
process.on('SIGTERM', stop)
process.on('SIGINT', stop)
server.on('exit', (code) => {
  remove()
  process.exit(code ?? 0)
})
