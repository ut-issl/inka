import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'

import { expect, type Request, test } from '@playwright/test'

/**
 * The application opened directly in a browser, reading a branch on GitHub:
 * the `aocs` fixture served as the tree of one commit by a stand-in for
 * GitHub's API, and the application's settings served by the test. What the
 * page asks for is watched: it reads from GitHub's API and fetches its own
 * static files, and carries the argument nowhere else.
 */

const ISSUER = 'https://issuer.inka-project.org'
const GITHUB = 'https://api.github.com'

/** Every file of the `aocs` fixture, by its path relative to it. */
function fixture(): Map<string, Buffer> {
  const root = join(import.meta.dirname, '../../tests/fixtures/aocs')
  const files = new Map<string, Buffer>()
  const walk = (dir: string) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name)
      if (statSync(path).isDirectory()) walk(path)
      else files.set(relative(root, path).split('\\').join('/'), readFileSync(path))
    }
  }
  walk(root)
  return files
}

test('a branch opened directly is shown as `inka serve` shows a checkout, read from GitHub alone', async ({
  page,
  baseURL,
}) => {
  // Arrange: the settings that make the page the application opened
  // directly, with no review app yet, so no one logs in; and GitHub's API
  // for owner/repo, whose `main` holds the fixture.
  const origin = new URL(baseURL ?? 'http://localhost').origin
  await page.route('**/app-config.json', (route) =>
    route.fulfill({ json: { issuer: ISSUER, github_client_id: '', origin: 'https://app.inka-project.org' } }),
  )
  const files = fixture()
  const blobs = [...files.keys()]
  await page.route(`${GITHUB}/**`, (route) => {
    const url = new URL(route.request().url())
    const path = url.pathname
    const json = (body: unknown) =>
      route.fulfill({ json: body, headers: { 'Access-Control-Allow-Origin': '*' } })
    if (path === '/repos/owner/repo/git/matching-refs/heads/main') {
      return json([{ ref: 'refs/heads/main', object: { sha: 'tip' } }])
    }
    if (path === '/repos/owner/repo/git/commits/tip') {
      return json({ sha: 'tip', tree: { sha: 'tree' }, parents: [] })
    }
    if (path === '/repos/owner/repo/git/trees/tree') {
      return json({
        tree: blobs.map((name, index) => ({ path: name, mode: '100644', type: 'blob', sha: `b${index}` })),
        truncated: false,
      })
    }
    const blob = /^\/repos\/owner\/repo\/git\/blobs\/b(\d+)$/.exec(path)
    if (blob !== null) {
      const content = files.get(blobs[Number(blob[1])] ?? '')
      if (content !== undefined) return json({ content: content.toString('base64'), encoding: 'base64' })
    }
    return route.fulfill({ status: 404, json: { message: 'Not Found' } })
  })
  // Nothing else answers: the issuer and every other place are refused, and
  // watched.
  await page.route(`${ISSUER}/**`, (route) => route.abort())
  const asked: Request[] = []
  page.on('request', (request) => asked.push(request))

  // Act
  await page.goto('/owner/repo/tree/main')

  // Assert: the page of the fixture, as under `inka serve`, read-only.
  await expect(page.getByText(/^established \d+\/17$/)).toBeVisible()
  await expect(page.getByRole('navigation', { name: 'Review queue' })).toBeVisible()
  await expect(page.getByRole('button', { name: /accept/i })).toHaveCount(0)
  // And what was asked: GitHub's API, and this origin's own files, none of
  // them under `/api/` — no request of the issuer, and nothing anywhere
  // else.
  for (const request of asked) {
    const url = new URL(request.url())
    if (url.origin === GITHUB) {
      expect(url.pathname.startsWith('/repos/owner/repo/')).toBe(true)
      expect(request.method()).toBe('GET')
      continue
    }
    expect(url.origin, request.url()).toBe(origin)
    expect(url.pathname.startsWith('/api/'), request.url()).toBe(false)
    expect(request.method()).toBe('GET')
  }
  expect(asked.some((request) => request.url().startsWith(`${GITHUB}/repos/owner/repo/git/blobs/`))).toBe(true)
})

test('a branch that cannot be read is said to be so', async ({ page }) => {
  await page.route('**/app-config.json', (route) =>
    route.fulfill({ json: { issuer: ISSUER, github_client_id: '', origin: 'https://app.inka-project.org' } }),
  )
  await page.route(`${GITHUB}/**`, (route) => route.fulfill({ status: 404, json: { message: 'Not Found' } }))
  await page.route(`${ISSUER}/**`, (route) => route.abort())

  await page.goto('/owner/private/tree/main')

  await expect(page.getByRole('alert')).toContainText('cannot be read: it is not there, or this account cannot read it')
})
