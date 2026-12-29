/**
 * Starts the `inka serve` the tests of terms, figures and tables run
 * against: the built bundle, served by `inka` itself under the policy it
 * sets, on a throwaway copy of `e2e/fixtures/items` that records decisions.
 *
 * As for the hostile-text tests, no dev server stands in front of this one.
 * The image of a figure is shown by the page under the content security
 * policy of `inka serve`, which a dev server does not set: what is tested is
 * that an installed `inka` shows it. The bundle is built into a directory of
 * its own, so the build never touches the one `inka` embeds while another
 * server is compiling.
 */

import { execFileSync, spawn } from 'node:child_process'
import { cpSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const [port, approver] = process.argv.slice(2)
const web = fileURLToPath(new URL('..', import.meta.url))
const fixture = fileURLToPath(new URL('./fixtures/items', import.meta.url))
const scratch = mkdtempSync(join(tmpdir(), 'inka-e2e-items-'))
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
