// A branch on GitHub read through the API, the API played by a stub that
// serves a fixture project of the repository as the tree of one commit.

import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'

import { beforeAll, describe, expect, test } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import aocsPage from '../../fixtures/aocs.page.json'
import dogfoodPage from '../../fixtures/dogfood.page.json'
import type { Core } from '../model/core'
import { ReadError } from '../model/project'
import { BranchSource } from './branchSource'
import { GITHUB_API, openedBy, readBranch, type Requesting } from './github'

function repositoryRoot(): string {
  let dir = process.cwd()
  while (!existsSync(join(dir, 'crate/inka-core-wasm'))) {
    const above = dirname(dir)
    if (above === dir) throw new Error('the tests run inside the repository')
    dir = above
  }
  return dir
}

const repository = repositoryRoot()

let core: Core
beforeAll(() => {
  wasm.initSync({
    module: readFileSync(join(repository, 'crate/inka-core-wasm/pkg-test/inka_core_wasm_bg.wasm')),
  })
  core = wasm as unknown as Core
})

/** Every file under `dir`, by its path relative to it. */
function filesUnder(dir: string): Map<string, Uint8Array> {
  const files = new Map<string, Uint8Array>()
  const walk = (at: string) => {
    for (const name of readdirSync(at)) {
      const path = join(at, name)
      if (statSync(path).isDirectory()) walk(path)
      else files.set(relative(dir, path).split('\\').join('/'), new Uint8Array(readFileSync(path)))
    }
  }
  walk(dir)
  return files
}

interface Stubbed {
  request: Requesting
  asked: string[]
}

/**
 * GitHub's API for `owner/repo`, whose branch `branch` is at a commit whose
 * tree holds `files` under `dir`, beside a file outside the project.
 */
function github(files: Map<string, Uint8Array>, options: { branch?: string; dir?: string } = {}): Stubbed {
  const branch = options.branch ?? 'main'
  const prefix = options.dir === undefined ? '' : `${options.dir}/`
  const blobs = new Map<string, Uint8Array>()
  const tree = [...files].map(([path, bytes]) => {
    const sha = `blob-${blobs.size}`
    blobs.set(sha, bytes)
    return { path: `${prefix}${path}`, mode: '100644', type: 'blob', sha }
  })
  tree.push({ path: 'README.md', mode: '100644', type: 'blob', sha: 'blob-readme' })
  blobs.set('blob-readme', new TextEncoder().encode('# not the project\n'))
  const asked: string[] = []
  const base = `${GITHUB_API}/repos/owner/repo`
  const answer = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
  const request: Requesting = (url) => {
    asked.push(url)
    if (url.startsWith(`${base}/git/matching-refs/heads/`)) {
      const first = decodeURIComponent(url.slice(`${base}/git/matching-refs/heads/`.length))
      const refs = branch.startsWith(first) ? [{ ref: `refs/heads/${branch}`, object: { sha: 'tip' } }] : []
      return Promise.resolve(answer(refs))
    }
    if (url === `${base}/git/commits/tip`) {
      return Promise.resolve(answer({ sha: 'tip', tree: { sha: 'tree' }, parents: [{ sha: 'parent' }] }))
    }
    if (url === `${base}/git/trees/tree?recursive=1`) return Promise.resolve(answer({ tree, truncated: false }))
    if (url.startsWith(`${base}/git/blobs/`)) {
      const bytes = blobs.get(url.slice(`${base}/git/blobs/`.length))
      if (bytes === undefined) return Promise.resolve(answer({ message: 'Not Found' }, 404))
      return Promise.resolve(answer({ content: Buffer.from(bytes).toString('base64'), encoding: 'base64' }))
    }
    if (url === `${base}/pulls/7`) {
      return Promise.resolve(answer({ head: { sha: 'tip', ref: branch, repo: { full_name: 'fork/repo' } } }))
    }
    return Promise.resolve(answer({ message: 'Not Found' }, 404))
  }
  return { request, asked }
}

const fixture = (name: string) => filesUnder(join(repository, 'tests/fixtures', name))

describe('what the URL opens', () => {
  test('a branch, with the rest of the path not yet told apart from it', () => {
    expect(openedBy('/ut-issl/inka/tree/feat/x/projects/a')).toEqual({
      kind: 'tree',
      owner: 'ut-issl',
      repo: 'inka',
      rest: 'feat/x/projects/a',
    })
  })

  test('a pull request', () => {
    expect(openedBy('/ut-issl/inka/pull/42')).toEqual({ kind: 'pull', owner: 'ut-issl', repo: 'inka', number: 42 })
  })

  test('nothing for the root, a repository alone or a malformed path', () => {
    for (const path of ['/', '/ut-issl/inka', '/ut-issl/inka/tree', '/ut-issl/inka/pull/x', '/a b/c/tree/main']) {
      expect(openedBy(path)).toBeNull()
    }
  })
})

describe('a branch read through the API', () => {
  test.each([
    ['aocs', aocsPage],
    ['dogfood', dogfoodPage],
  ])('gives the page `inka serve` sends for a checkout of the %s fixture', async (name, served) => {
    // Arrange
    const { request } = github(fixture(name))

    // Act
    const read = await readBranch(openedBy('/owner/repo/tree/main') as never, core, request)
    const page = JSON.parse(core.page(read.files)) as unknown

    // Assert: the page, and the very files the core wants of the tree.
    expect(page).toEqual(served)
    expect([...read.files.keys()]).toEqual(core.wantedFiles(fixture(name).get('inka.toml'), [...fixture(name).keys()]))
    expect(read.files.has('README.md')).toBe(false)
    expect(read.state).toBe('tip')
  })

  test('tells a branch whose name holds `/` from the project directory after it', async () => {
    // Arrange
    const { request } = github(fixture('aocs'), { branch: 'review/aocs', dir: 'projects/aocs' })

    // Act
    const read = await readBranch(openedBy('/owner/repo/tree/review/aocs/projects/aocs') as never, core, request)

    // Assert
    expect(read.branch).toMatchObject({ branch: 'review/aocs', dir: 'projects/aocs' })
    expect(read.files.has('inka.toml')).toBe(true)
  })

  test('reads a pull request at its head commit, and says when its branch is in a fork', async () => {
    // Arrange
    const { request } = github(fixture('aocs'), { branch: 'feature' })

    // Act
    const read = await readBranch(openedBy('/owner/repo/pull/7') as never, core, request)

    // Assert
    expect(read.branch).toMatchObject({ branch: 'feature', pull: 7, headRepo: 'fork/repo' })
    expect(read.tip.commit).toBe('tip')
  })

  test('says a branch that is not there, or cannot be read, is so', async () => {
    const { request } = github(fixture('aocs'))
    await expect(readBranch(openedBy('/owner/repo/tree/gone') as never, core, request)).rejects.toThrow(
      /no branch `gone`.*cannot read it/,
    )
    await expect(readBranch(openedBy('/other/repo/tree/main') as never, core, request)).rejects.toThrow(ReadError)
    await expect(readBranch(openedBy('/other/repo/tree/main') as never, core, request)).rejects.toThrow(
      /cannot be read: it is not there, or this account cannot read it/,
    )
  })

  test('says a directory without inka.toml has none', async () => {
    const { request } = github(fixture('aocs'), { dir: 'elsewhere' })
    await expect(readBranch(openedBy('/owner/repo/tree/main') as never, core, request)).rejects.toThrow(
      /no inka.toml at the root of the repository/,
    )
  })

  test('reads a tip once: the next reading asks only for the branch', async () => {
    // Arrange
    const { request, asked } = github(fixture('aocs'))
    const source = new BranchSource(openedBy('/owner/repo/tree/main') as never, () => Promise.resolve(core), request)
    const first = await source.read()
    const before = asked.length

    // Act
    const second = await source.read()

    // Assert
    expect(second).toBe(first)
    expect(asked.slice(before)).toEqual([`${GITHUB_API}/repos/owner/repo/git/matching-refs/heads/main`])
  })

  test('asks nothing but GitHub, and records nothing', async () => {
    const { request, asked } = github(fixture('aocs'))
    const source = new BranchSource(openedBy('/owner/repo/tree/main') as never, () => Promise.resolve(core), request)
    await source.read()
    expect(asked.every((url) => url.startsWith(`${GITHUB_API}/repos/owner/repo/`))).toBe(true)
    expect(await source.session()).toEqual({ reviewer: null })
  })
})
