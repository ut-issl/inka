// A branch on GitHub read through the API, the API played by a stub that
// serves a fixture project of the repository as the tree of one commit.

import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'

import { beforeAll, describe, expect, test, vi } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import aocsPage from '../../fixtures/aocs.page.json'
import dogfoodPage from '../../fixtures/dogfood.page.json'
import type { LocalContent } from '../generated/LocalContent'
import type { Core } from '../model/core'
import { ReadError } from '../model/project'
import { BranchSource, type Checked } from './branchSource'
import {
  anonymous,
  branchId,
  checkHistory,
  GITHUB_API,
  openedBy,
  projectId,
  readBranch,
  type Requesting,
} from './github'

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
function github(
  files: Map<string, Uint8Array>,
  options: { branch?: string; dir?: string; parent?: Map<string, Uint8Array> } = {},
): Stubbed {
  const branch = options.branch ?? 'main'
  const prefix = options.dir === undefined ? '' : `${options.dir}/`
  const blobs = new Map<string, Uint8Array>()
  const treeOf = (held: Map<string, Uint8Array>) => {
    const entries = [...held].map(([path, bytes]) => {
      const sha = `blob-${blobs.size}`
      blobs.set(sha, bytes)
      return { path: `${prefix}${path}`, mode: '100644', type: 'blob', sha }
    })
    entries.push({ path: 'README.md', mode: '100644', type: 'blob', sha: 'blob-readme' })
    return entries
  }
  const tree = treeOf(files)
  // The parent holds what the tip holds unless a test says otherwise.
  const parentTree = treeOf(options.parent ?? files)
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
    if (url === `${base}/git/commits/parent`) {
      return Promise.resolve(answer({ sha: 'parent', tree: { sha: 'parent-tree' }, parents: [] }))
    }
    if (url === `${base}/git/trees/parent-tree?recursive=1`) {
      return Promise.resolve(answer({ tree: parentTree, truncated: false }))
    }
    if (url.startsWith(`${base}/git/blobs/`)) {
      const bytes = blobs.get(url.slice(`${base}/git/blobs/`.length))
      if (bytes === undefined) return Promise.resolve(answer({ message: 'Not Found' }, 404))
      return Promise.resolve(answer({ content: Buffer.from(bytes).toString('base64'), encoding: 'base64' }))
    }
    if (url === base) return Promise.resolve(answer({ full_name: 'owner/repo' }))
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

  test('nothing for a malformed escape, and a valid escape is read', () => {
    expect(openedBy('/owner/repo/tree/bad%zz')).toBeNull()
    expect(openedBy('/owner/repo/tree/%FF')).toBeNull()
    expect(openedBy('/owner/repo/tree/100%25')).toEqual({ kind: 'tree', owner: 'owner', repo: 'repo', rest: '100%' })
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

    // Assert: the page, and the very files the core reads of the tree.
    expect(page).toEqual(served)
    // The files the core wants of the tree, then the images its figures name.
    expect([...read.files.keys()]).toEqual([
      ...core.wantedFiles(fixture(name).get('inka.toml'), [...fixture(name).keys()]),
      ...core.figureFiles(read.files),
    ])
    expect(core.figureFiles(read.files)).toEqual(name === 'aocs' ? ['figures/wheel-layout.svg'] : [])
    expect(read.files.has('README.md')).toBe(false)
    expect(read.state).toBe('tip')
  })

  test('fetches the image of every figure the argument names, and no other file', async () => {
    // Arrange: a project whose node refers to a figure, with an image no
    // figure names beside it.
    const text = (content: string) => new TextEncoder().encode(content)
    const svg = '<svg xmlns="http://www.w3.org/2000/svg"><rect width="1" height="1"/></svg>'
    const files = new Map<string, Uint8Array>([
      ['inka.toml', text('[project]\nname = "t"\n\n[values]\nfiles = []\n')],
      [
        'argument/a.inka',
        text(
          'objective root {\n```\nThe claim\n```\nsupporters: leaf\n}\n\n' +
            'fiat leaf {\n```\nAs in {@layout}\n```\n}\n\n' +
            'figure layout {\n```\nThe layout.\n```\nname: "Figure 1"\nfile: "figures/layout.svg"\n}\n',
        ),
      ],
      ['figures/layout.svg', text(svg)],
      ['figures/other.svg', text(svg)],
    ])
    const { request } = github(files)

    // Act
    const read = await readBranch(openedBy('/owner/repo/tree/main') as never, core, request)
    const page = JSON.parse(core.page(read.files)) as { kind: string; nodes: { id: string; local: LocalContent }[] }

    // Assert: the project presents, with the figure in the local view of
    // the node that refers to it.
    expect([...read.files.keys()].sort()).toEqual(['argument/a.inka', 'figures/layout.svg', 'inka.toml'])
    expect(page.kind).toBe('argument')
    const leaf = page.nodes.find((node) => node.id === 'leaf')
    expect(leaf?.local.description).toBe('As in Figure 1')
    expect(leaf?.local.items.map((item) => [item.id, item.kind, item.figure?.path])).toEqual([
      ['layout', 'figure', 'figures/layout.svg'],
    ])
    expect(leaf?.local.references).toEqual([0])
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

  test('says a branch that is not in a repository it read is not there', async () => {
    const { request } = github(fixture('aocs'))
    const reading = readBranch(openedBy('/owner/repo/tree/gone') as never, core, request)
    await expect(reading).rejects.toThrow(ReadError)
    await expect(reading).rejects.toThrow(/^there is no branch `gone` in owner\/repo$/)
  })

  test('says a pull request that is not in a repository it read is not there', async () => {
    const { request } = github(fixture('aocs'))
    await expect(readBranch(openedBy('/owner/repo/pull/8') as never, core, request)).rejects.toThrow(
      /^pull request #8 is not in owner\/repo$/,
    )
  })

  test('says a repository someone logged in cannot read is so, and names the account and the app', async () => {
    const { request } = github(fixture('aocs'))
    const reading = readBranch(openedBy('/other/repo/tree/main') as never, core, request)
    await expect(reading).rejects.toThrow(ReadError)
    await expect(reading).rejects.toThrow(
      /^other\/repo cannot be read by this login: it is not there, this account cannot read it, or inka's review app is not installed on it/,
    )
  })

  test('says a repository a visitor cannot read is so, and names the login', async () => {
    const fetching = vi.fn((_url: string) => Promise.resolve(new Response('{"message":"Not Found"}', { status: 404 })))
    vi.stubGlobal('fetch', fetching)
    try {
      const reading = readBranch(openedBy('/other/repo/tree/main/project') as never, core, anonymous)
      await expect(reading).rejects.toThrow(
        /^other\/repo cannot be read without a login: it is private, or it is not there\. Log in/,
      )
      expect(fetching.mock.calls.map(([url]) => url)).toEqual([
        `${GITHUB_API}/repos/other/repo/git/matching-refs/heads/main`,
        `${GITHUB_API}/repos/other/repo`,
      ])
    } finally {
      vi.unstubAllGlobals()
    }
  })

  test('says the limit on requests is reached when the repository cannot be asked for either', async () => {
    const limited = () =>
      Promise.resolve(new Response('{}', { status: 403, headers: { 'x-ratelimit-remaining': '0' } }))
    const request: Requesting = (url) =>
      url.endsWith('/repos/owner/repo') ? limited() : Promise.resolve(new Response('{}', { status: 404 }))
    await expect(readBranch(openedBy('/owner/repo/tree/main') as never, core, request)).rejects.toThrow(
      /GitHub's limit on requests is reached; the repository can be read again later/,
    )
  })

  test('says a directory without inka.toml has none', async () => {
    const { request } = github(fixture('aocs'), { dir: 'elsewhere' })
    await expect(readBranch(openedBy('/owner/repo/tree/main') as never, core, request)).rejects.toThrow(
      /no inka.toml at the root of the repository/,
    )
  })

  test('reads a tip once: the next reading asks only for the branch', async () => {
    // Arrange: the first reading, and its check, done.
    const { request, asked } = github(fixture('aocs'))
    let checked: (value: Checked | null) => void = () => {}
    const done = new Promise<Checked>((resolve) => {
      checked = (value) => {
        if (value !== null) resolve(value)
      }
    })
    const source = new BranchSource(
      openedBy('/owner/repo/tree/main') as never,
      () => Promise.resolve(core),
      request,
      checked,
    )
    const first = await source.read()
    await done
    const before = asked.length

    // Act
    const second = await source.read()

    // Assert
    expect(second).toBe(first)
    expect(asked.slice(before)).toEqual([`${GITHUB_API}/repos/owner/repo/git/matching-refs/heads/main`])
  })

  test('refuses a manifest whose `..` follows a link or a name that is not there', async () => {
    // Arrange: the values named through `alias/..`, and `alias` a link,
    // which the tree lists as one and the reading leaves out.
    const files = fixture('dogfood')
    const manifest = new TextDecoder().decode(files.get('inka.toml'))
    files.set(
      'inka.toml',
      new TextEncoder().encode(manifest.replace('files = ["values.toml"]', 'files = ["alias/../values.toml"]')),
    )
    const { request } = github(files)

    // Act & Assert
    await expect(readBranch(openedBy('/owner/repo/tree/main') as never, core, request)).rejects.toThrow(
      /inka.toml: .*`alias` comes before `\.\.`.*name the file without `\.\.`/,
    )
  })

  test('asks GitHub nothing more once the reading is aborted', async () => {
    // Arrange: the reading is aborted while the branch is being located.
    const { request: plain, asked } = github(fixture('aocs'))
    const control = new AbortController()
    const request: Requesting = async (url) => {
      const answer = await plain(url)
      if (url.includes('/git/matching-refs/')) control.abort()
      return answer
    }

    // Act
    const reading = readBranch(openedBy('/owner/repo/tree/main') as never, core, request, null, control.signal)

    // Assert: it rejects, and no tree or blob was asked for.
    await expect(reading).rejects.toThrow()
    expect(asked.some((url) => url.includes('/git/trees/') || url.includes('/git/blobs/'))).toBe(false)
  })

  test('does not ask for the repository once the reading is aborted', async () => {
    // Arrange: the reading is aborted while the branch is asked for, and GitHub then answers 404.
    const asked: string[] = []
    const control = new AbortController()
    const request: Requesting = (url) => {
      asked.push(url)
      control.abort()
      return Promise.resolve(new Response('{"message":"Not Found"}', { status: 404 }))
    }

    // Act
    const reading = readBranch(openedBy('/other/repo/tree/main') as never, core, request, null, control.signal)

    // Assert: it rejects as aborted, and only the branch was asked for.
    await expect(reading).rejects.toThrow(control.signal.reason as Error)
    expect(asked).toEqual([`${GITHUB_API}/repos/other/repo/git/matching-refs/heads/main`])
  })

  test('names a pull request by its number, and a branch apart from the directory', () => {
    const base = { owner: 'base', repo: 'repo', dir: '' }
    expect(projectId({ ...base, branch: 'feature', pull: 7, headRepo: 'forkA/repo' })).toBe(
      'github.com/base/repo/pull/7',
    )
    expect(projectId({ ...base, branch: 'feature', pull: 8, headRepo: 'forkB/repo' })).toBe(
      'github.com/base/repo/pull/8',
    )
    expect(projectId({ ...base, branch: 'a/b' })).not.toBe(projectId({ ...base, branch: 'a', dir: 'b' }))
    expect(projectId({ ...base, branch: 'main', dir: 'projects/a' })).toBe('github.com/base/repo/tree/main/projects/a')
  })

  test('names the held work of a pull request and of its branch alike', () => {
    const base = { owner: 'base', repo: 'repo', dir: '' }
    // A pull request from a branch of the same repository, and that branch.
    expect(branchId({ ...base, branch: 'feature', pull: 7 })).toBe(branchId({ ...base, branch: 'feature' }))
    expect(branchId({ ...base, branch: 'feature', pull: 7 })).toBe('github.com/base/repo/tree/feature')
    // A pull request from a fork is the fork's branch, not the base's.
    expect(branchId({ ...base, branch: 'feature', pull: 8, headRepo: 'forkA/repo' })).toBe(
      'github.com/forka/repo/tree/feature',
    )
    expect(branchId({ ...base, branch: 'a/b' })).not.toBe(branchId({ ...base, branch: 'a', dir: 'b' }))
  })

  test('asks nothing but GitHub, and records nothing', async () => {
    const { request, asked } = github(fixture('aocs'))
    const source = new BranchSource(openedBy('/owner/repo/tree/main') as never, () => Promise.resolve(core), request)
    await source.read()
    expect(asked.every((url) => url.startsWith(`${GITHUB_API}/repos/owner/repo/`))).toBe(true)
    expect(await source.session()).toEqual({ reviewer: null })
  })
})

/** The fixture `name` with `line` appended to the record file of `reviewer`. */
function withRecord(name: string, reviewer: string, line: string): Map<string, Uint8Array> {
  const files = new Map(fixture(name))
  const path = `records/${reviewer}.jsonl`
  const before = new TextDecoder().decode(files.get(path) ?? new Uint8Array())
  files.set(path, new TextEncoder().encode(`${before}${line}\n`))
  return files
}

describe('the record lines of a branch checked against its parent commit, in the browser', () => {
  test('holds when the tip keeps every line its parent holds', async () => {
    // Arrange: the tip adds a line to what its parent holds.
    const line = JSON.stringify({ added: 'by the tip' })
    const { request } = github(withRecord('aocs', 'zed', line), { parent: fixture('aocs') })
    const read = await readBranch(openedBy('/owner/repo/tree/main') as never, core, request)

    // Act
    const missing = await checkHistory(read, core, request)

    // Assert
    expect(missing).toEqual([])
  })

  test('reports a line the parent holds and the tip lacks, as `inka eval` does', async () => {
    // Arrange: the parent holds a line the tip does not.
    const line = JSON.stringify({ removed: 'by the tip' })
    const { request } = github(fixture('aocs'), { parent: withRecord('aocs', 'zed', line) })
    const read = await readBranch(openedBy('/owner/repo/tree/main') as never, core, request)

    // Act
    const missing = await checkHistory(read, core, request)

    // Assert: the file, the line by its number in the parent, and the parent.
    expect(missing).toHaveLength(1)
    expect(missing[0]).toContain('records/zed.jsonl')
    expect(missing[0]).toContain('line 1')
    expect(missing[0]).toContain('parent')
  })

  test('fetches only what the check looks at under the store', async () => {
    // Arrange: the store holds a file the check passes over, in the tip and
    // in its parent, each with bytes no other file has.
    const tipFiles = fixture('aocs')
    tipFiles.set('records/archive/data.bin', new TextEncoder().encode('tip archive'))
    const parentFiles = fixture('aocs')
    parentFiles.set('records/archive/data.bin', new TextEncoder().encode('parent archive'))
    const { request, asked } = github(tipFiles, { parent: parentFiles })
    const read = await readBranch(openedBy('/owner/repo/tree/main') as never, core, request)
    const before = asked.length

    // Act
    const missing = await checkHistory(read, core, request)

    // Assert: nothing went missing, and neither archive blob was asked for.
    // The stub numbers the blobs of the tip's tree first, then the parent's,
    // in the order of the files; each archive file was set last.
    expect(missing).toEqual([])
    const archives = [`blob-${tipFiles.size - 1}`, `blob-${tipFiles.size + parentFiles.size - 1}`]
    const blobs = asked.slice(before).filter((url) => url.includes('/git/blobs/'))
    for (const sha of archives) expect(blobs.some((url) => url.endsWith(`/git/blobs/${sha}`))).toBe(false)
  })

  test('a stored view the page does not read, unchanged in the tip, raises nothing', async () => {
    // Arrange: a file under the directory of the views that is no stored
    // view, the same in the tip and its parent.
    const files = fixture('aocs')
    files.set('records/views/README.md', new TextEncoder().encode('# views\n'))
    const { request } = github(files)
    const read = await readBranch(openedBy('/owner/repo/tree/main') as never, core, request)

    // Act
    const missing = await checkHistory(read, core, request)

    // Assert
    expect(missing).toEqual([])
  })

  test('a stored view the parent holds and the tip lacks is still missing', async () => {
    // Arrange: the parent holds a file under the views that the tip removed.
    const parent = fixture('aocs')
    parent.set('records/views/README.md', new TextEncoder().encode('# views\n'))
    const { request } = github(fixture('aocs'), { parent })
    const read = await readBranch(openedBy('/owner/repo/tree/main') as never, core, request)

    // Act
    const missing = await checkHistory(read, core, request)

    // Assert
    expect(missing).toHaveLength(1)
    expect(missing[0]).toContain('records/views/README.md')
  })

  test('tells the page what the check found on a new tip', async () => {
    // Arrange
    const line = JSON.stringify({ removed: 'by the tip' })
    const { request } = github(fixture('aocs'), { parent: withRecord('aocs', 'zed', line) })
    let checked: (value: Checked | null) => void = () => {}
    // The page is first told the check is under way, then what it found.
    const told = new Promise<Checked>((resolve) => {
      checked = (value) => {
        if (value !== null) resolve(value)
      }
    })
    const source = new BranchSource(
      openedBy('/owner/repo/tree/main') as never,
      () => Promise.resolve(core),
      request,
      checked,
    )

    // Act
    await source.read()

    // Assert
    const found = await told
    expect('missing' in found && found.missing.length).toBe(1)
  })
})
