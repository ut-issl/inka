// `npm run build:app` leaves the application whole in `app/public`: the
// settings that make the page the application opened directly, and the
// headers every answer carries, beside the bundle Vite built
// (`scripts/app-files.mjs`).

import { execFileSync, spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { afterEach, expect, test } from 'vitest'

// The tests run in web/.
const web = process.cwd()
const script = join(web, 'scripts/app-files.mjs')
const made: string[] = []
afterEach(() => {
  for (const dir of made.splice(0)) rmSync(dir, { recursive: true, force: true })
})

/** A directory like `app/`, after Vite built into its `public/`. */
function built(files: Record<string, string>, bundle = true): string {
  const app = mkdtempSync(join(tmpdir(), 'inka-app-'))
  made.push(app)
  mkdirSync(join(app, 'public'))
  if (bundle) writeFileSync(join(app, 'public/index.html'), '<!doctype html>')
  for (const [name, text] of Object.entries(files)) writeFileSync(join(app, name), text)
  return app
}

test('the settings and the headers are put beside the bundle', () => {
  const app = built({ '_headers': '/*\n  X-Content-Type-Options: nosniff\n', 'app-config.json': '{"issuer":"x"}' })
  execFileSync(process.execPath, [script, app])
  expect(readFileSync(join(app, 'public/_headers'), 'utf8')).toBe('/*\n  X-Content-Type-Options: nosniff\n')
  expect(readFileSync(join(app, 'public/app-config.json'), 'utf8')).toBe('{"issuer":"x"}')
  expect(existsSync(join(app, 'public/index.html'))).toBe(true)
})

test.each(['_headers', 'app-config.json'])('a build without %s fails, rather than serve the page without it', (missing) => {
  const files = { '_headers': 'h', 'app-config.json': '{}' } as Record<string, string>
  delete files[missing]
  const run = spawnSync(process.execPath, [script, built(files)], { encoding: 'utf8' })
  expect(run.status).not.toBe(0)
  expect(run.stderr).toContain(missing)
})

test('it fails where no bundle was built', () => {
  const run = spawnSync(process.execPath, [script, built({ '_headers': 'h', 'app-config.json': '{}' }, false)], {
    encoding: 'utf8',
  })
  expect(run.status).not.toBe(0)
})

test('the build of the application runs it after the bundle is built, and the repository holds both files', () => {
  const scripts = (JSON.parse(readFileSync(join(web, 'package.json'), 'utf8')) as { scripts: Record<string, string> })
    .scripts
  expect(scripts['build:app']).toMatch(/vite build .*--emptyOutDir && node scripts\/app-files\.mjs$/)
  // The ordinary build, which `inka serve` embeds, has neither.
  expect(scripts.build).not.toContain('app-files')
  expect(existsSync(join(web, '../app/_headers'))).toBe(true)
  expect(existsSync(join(web, '../app/app-config.json'))).toBe(true)
})
