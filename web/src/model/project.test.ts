// The data layer with the real core: the page and the decision computed in
// the browser from the files `inka serve` hands over, a decision's records
// signed and its files written through the server, and nothing written when
// the server says the project changed.
//
// The core is the test build of `crate/inka-core-wasm` (`npm run build:test`
// there), which trusts the test issuer keys, so a session signing under a
// test certificate is presented. That the core answers what the native core
// answers is tested there; here, that the bundle hands it the project as the
// server read it and does what it says.

import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, relative, sep } from 'node:path'

import { afterEach, beforeAll, describe, expect, test, vi } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import { provideCore } from './core'
import { choiceOf, computePage, decide, forgetProject, preview, startSession } from './project'

/** The root of the repository: the directory above the tests' that holds the core's crate. */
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
const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
const STATE = { files: { 'inka.toml': null }, directories: {} }

beforeAll(() => {
  wasm.initSync({
    module: readFileSync(join(repository, 'crate/inka-core-wasm/pkg-test/inka_core_wasm_bg.wasm')),
  })
  provideCore(wasm)
})

afterEach(() => {
  vi.unstubAllGlobals()
  forgetProject()
})

/** Every file under `dir`, by its path relative to `dir` written with `/`. */
function filesOf(dir: string): Map<string, Uint8Array> {
  const files = new Map<string, Uint8Array>()
  const walk = (current: string) => {
    for (const name of readdirSync(current).sort()) {
      const path = join(current, name)
      if (statSync(path).isDirectory()) walk(path)
      else files.set(relative(dir, path).split(sep).join('/'), new Uint8Array(readFileSync(path)))
    }
  }
  walk(dir)
  return files
}

const aocs = () => filesOf(join(repository, 'tests/fixtures/aocs'))

/** The snapshot `GET /api/files` answers with for `files`. */
function snapshotOf(files: Map<string, Uint8Array>) {
  const encoded: Record<string, string> = {}
  for (const [path, content] of files) encoded[path] = Buffer.from(content).toString('base64')
  return { project: 'the-project', files: encoded, state: STATE }
}

type Reviewer = { approver: string; display_name: string | null; token: string; certificate: string | null }

/** A server holding `files`, recording as `reviewer`, answering a write with `writeStatus`. */
function server(files: Map<string, Uint8Array>, reviewer: Reviewer | null, writeStatus = 200) {
  const fetcher = vi.fn((url: string, init?: RequestInit) => {
    if (url.endsWith('/api/session')) return Promise.resolve(Response.json({ reviewer }))
    if (url.endsWith('/api/files')) return Promise.resolve(Response.json(snapshotOf(files)))
    if (url.endsWith('/api/sign')) {
      const { records } = JSON.parse(init?.body as string) as { records: string[] }
      const signed = records.map((line) => {
        const record = JSON.parse(line) as Record<string, unknown>
        return JSON.stringify({ ...record, sig: 'U0lHTkVE' })
      })
      return Promise.resolve(Response.json({ records: signed }))
    }
    if (url.endsWith('/api/write')) {
      return Promise.resolve(
        writeStatus === 200
          ? Response.json({ outcome: 'written' })
          : Response.json({ outcome: 'changed', message: 'changed' }, { status: writeStatus }),
      )
    }
    return Promise.resolve(new Response('not found', { status: 404 }))
  })
  vi.stubGlobal('fetch', fetcher)
  return fetcher
}

const unsigned: Reviewer = { approver: 'e2e', display_name: null, token: 'the-token', certificate: null }
const signing: Reviewer = { approver: 'iwata', display_name: 'Iwata Satoru', token: 'the-token', certificate }

/** The first target of the walk that takes an acceptance, as a page asks for one. */
function acceptanceOf(page: { nodes: Array<Record<string, unknown>>; queue: { walk: string[] } }) {
  const node = page.queue.walk
    .map((id) => page.nodes.find((each) => each.id === id))
    .find(
      (each) =>
        typeof each?.view_hash === 'string' &&
        typeof each.side === 'string' &&
        'situation' in each &&
        !('without_evidence' in each),
    )
  if (node === undefined) throw new Error('no target takes an acceptance')
  return {
    target: node.id as string,
    view_hash: node.view_hash as string,
    side: node.side as 'pro' | 'con',
    decision: { label: node.side === 'con' ? 'resolved' : 'accept', comment: 'made in the browser' } as const,
  }
}

describe('the page', () => {
  test('is the core’s page of the files the server handed over, for whoever it records as, in its project', async () => {
    server(aocs(), unsigned)

    const page = await computePage(undefined)

    const expected = JSON.parse(wasm.page(aocs(), 'e2e')) as Record<string, unknown>
    expect(page).toEqual({ ...expected, project: 'the-project' })
  })

  test('of a session that signs is presented under its certificate', async () => {
    server(aocs(), signing)

    const page = await computePage(undefined)

    const expected = JSON.parse(wasm.page(aocs(), undefined, certificate)) as Record<string, unknown>
    expect(page).toEqual({ ...expected, project: 'the-project' })
  })

  test('arranges the queue as the query of its name chooses', async () => {
    server(aocs(), unsigned)
    const choice = choiceOf('./page?state=not-accepted,on-hold&order=id')
    expect(JSON.parse(choice ?? '')).toEqual({ state: ['not-accepted', 'on-hold'], tag: [], namespace: [], order: 'id' })
    expect(choiceOf('./page')).toBeUndefined()

    const page = await computePage(choice)

    expect(page).toEqual({ ...JSON.parse(wasm.page(aocs(), 'e2e', undefined, choice)), project: 'the-project' })
  })

  test('says why a server that cannot be read was not', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response('nope', { status: 503 })))

    await expect(computePage(undefined)).rejects.toThrow(/503/)
  })
})

/** `format-2` of the end-to-end tests with a defeater on its root that no record registers. */
function withNewDefeater(): Map<string, Uint8Array> {
  const files = filesOf(join(repository, 'web/e2e/fixtures/format-2'))
  const argument = Buffer.from(files.get('argument/review.inka') ?? new Uint8Array()).toString('utf8')
  const more =
    argument.replace('defeaters: doubt\n', 'defeaters: doubt, worry\n') +
    '\nfiat worry {\n    ```\n    The ground may not last.\n    ```\n}\n'
  files.set('argument/review.inka', new TextEncoder().encode(more))
  return files
}

const writesOf = (fetcher: ReturnType<typeof server>) =>
  fetcher.mock.calls
    .filter(([called]) => String(called).endsWith('/api/write'))
    .map(([, init]) => JSON.parse((init as RequestInit).body as string) as { state: unknown; files: Record<string, string>; append: string[] })

describe('a session', () => {
  test('starts once, before its first page, writing the hold on a defeater no record registers', async () => {
    const fetcher = server(withNewDefeater(), unsigned)

    await computePage(undefined)
    await computePage(undefined)

    const writes = writesOf(fetcher)
    expect(writes).toHaveLength(1)
    expect(writes[0]?.state).toEqual(STATE)
    // The record goes as the line appended, not as the file.
    expect(writes[0]?.files['records/e2e.jsonl']).toBeUndefined()
    expect(writes[0]?.append).toHaveLength(1)
    expect(JSON.parse(writes[0]?.append[0] ?? '')).toMatchObject({
      target: 'fiat:worry',
      label: 'hold',
      comment: 'registered from source',
      approver: 'e2e',
      frontend: 'serve',
    })
  })

  test('that signs has what its start wrote signed by the server', async () => {
    const fetcher = server(withNewDefeater(), signing)

    // The stand-in neither keeps what is written nor signs for real, so the
    // second start, which covers once the registrations are read back, is
    // not followed here: the first is.
    await startSession(signing)

    const signCall = fetcher.mock.calls.find(([called]) => String(called).endsWith('/api/sign'))
    const asked = JSON.parse((signCall?.[1] as RequestInit).body as string) as { records: string[] }
    expect(asked.records.map((line) => JSON.parse(line) as Record<string, unknown>)).toEqual([
      expect.objectContaining({ target: 'fiat:worry', approver: 'iwata', sig: '-' }),
    ])
    expect(JSON.parse(writesOf(fetcher)[0]?.append[0] ?? '')).toMatchObject({ target: 'fiat:worry', sig: 'U0lHTkVE' })
  })

  test('on a project that keeps changing is read again, and given up on without stopping the page', async () => {
    const fetcher = server(withNewDefeater(), unsigned, 409)

    const page = await computePage(undefined)

    expect(page.kind).toBe('argument')
    expect(writesOf(fetcher)).toHaveLength(4)
  })

  test('that has nothing to place writes nothing', async () => {
    const fetcher = server(aocs(), unsigned)

    await expect(startSession(unsigned)).resolves.toBeNull()

    expect(writesOf(fetcher)).toHaveLength(0)
  })
})

describe('a decision', () => {
  test('writes what the core wrote, on the state of the snapshot, under the session token', async () => {
    const fetcher = server(aocs(), unsigned)
    const page = (await computePage(undefined)) as unknown as Parameters<typeof acceptanceOf>[0]

    const response = await decide(unsigned, acceptanceOf(page), page)

    expect(response.outcome).toBe('recorded')
    const [url, init] = fetcher.mock.calls.at(-1) as [string, RequestInit]
    expect(url).toBe('./api/write')
    expect(init.headers).toMatchObject({ 'X-Inka-Session': 'the-token' })
    const body = JSON.parse(init.body as string) as { state: unknown; files: Record<string, string>; append: string[] }
    expect(body.state).toEqual(STATE)
    // The stored view goes whole; the record file only as the line appended.
    expect(Object.keys(body.files).every((path) => path.startsWith('records/views/'))).toBe(true)
    expect(body.append).toHaveLength(1)
    expect(JSON.parse(body.append[0] ?? '')).toMatchObject({ approver: 'e2e', frontend: 'serve', sig: null })
    expect(fetcher.mock.calls.some(([called]) => String(called).endsWith('/api/sign'))).toBe(false)
  })

  test('of a session that signs has its records signed by the server before they are written', async () => {
    const fetcher = server(aocs(), signing)
    const page = (await computePage(undefined)) as unknown as Parameters<typeof acceptanceOf>[0]

    const response = await decide(signing, acceptanceOf(page), page)

    expect(response.outcome).toBe('recorded')
    const signCall = fetcher.mock.calls.find(([called]) => String(called).endsWith('/api/sign'))
    const asked = JSON.parse((signCall?.[1] as RequestInit).body as string) as { records: string[] }
    expect(asked.records).toHaveLength(1)
    expect(JSON.parse(asked.records[0] ?? '')).toMatchObject({ approver: 'iwata', sig: '-' })
    const [, init] = fetcher.mock.calls.at(-1) as [string, RequestInit]
    const body = JSON.parse(init.body as string) as { append: string[] }
    expect(JSON.parse(body.append[0] ?? '')).toMatchObject({ approver: 'iwata', sig: 'U0lHTkVE' })
  })

  test('on a project that changed since it was read is answered as such', async () => {
    server(aocs(), unsigned, 409)
    const page = (await computePage(undefined)) as unknown as Parameters<typeof acceptanceOf>[0]

    await expect(decide(unsigned, acceptanceOf(page), page)).resolves.toEqual({ outcome: 'changed' })
  })

  test('the core refuses writes nothing', async () => {
    const fetcher = server(aocs(), unsigned)
    const page = (await computePage(undefined)) as unknown as Parameters<typeof acceptanceOf>[0]
    const outdated = { ...acceptanceOf(page), view_hash: `sha256:${'0'.repeat(64)}` }

    const response = await decide(unsigned, outdated, page)

    expect(response.outcome).toBe('changed')
    expect(fetcher.mock.calls.some(([called]) => String(called).endsWith('/api/write'))).toBe(false)
  })
})

describe('a decision on the page on screen', () => {
  /** A server whose readings answer `aocs` with the states `states`, one per reading. */
  function readings(...states: unknown[]) {
    let reading = 0
    const fetcher = vi.fn((url: string, _init?: RequestInit) => {
      if (url.endsWith('/api/session')) return Promise.resolve(Response.json({ reviewer: unsigned }))
      if (url.endsWith('/api/files')) {
        const state = states[Math.min(reading, states.length - 1)]
        reading += 1
        return Promise.resolve(Response.json({ ...snapshotOf(aocs()), state }))
      }
      if (url.endsWith('/api/write')) return Promise.resolve(Response.json({ outcome: 'written' }))
      return Promise.resolve(new Response('not found', { status: 404 }))
    })
    vi.stubGlobal('fetch', fetcher)
    return fetcher
  }

  test('is made on its own reading, not on one read after it and not yet shown', async () => {
    const shownState = { files: { 'inka.toml': 'shown' }, directories: {} }
    const laterState = { files: { 'inka.toml': 'later' }, directories: {} }
    // The first reading is the session's start, made once before the first page.
    const fetcher = readings(STATE, shownState, laterState)
    const shown = (await computePage(undefined)) as unknown as Parameters<typeof acceptanceOf>[0]
    // A page read again — after a write, or on focus — that is not on screen yet.
    await computePage(undefined)

    const response = await decide(unsigned, acceptanceOf(shown), shown)

    expect(response.outcome).toBe('recorded')
    const [url, init] = fetcher.mock.calls.at(-1) as [string, RequestInit]
    expect(url).toBe('./api/write')
    expect((JSON.parse(init.body as string) as { state: unknown }).state).toEqual(shownState)
  })

  test('on a page this layer never computed writes nothing', async () => {
    const fetcher = readings(STATE)
    const shown = (await computePage(undefined)) as unknown as Parameters<typeof acceptanceOf>[0]
    const copy = structuredClone(shown)

    const response = await decide(unsigned, acceptanceOf(copy), copy)

    expect(response).toEqual({ outcome: 'failed', message: 'the page on screen was not read from the project' })
    expect(fetcher.mock.calls.some(([called]) => String(called).endsWith('/api/write'))).toBe(false)
  })

  test('previews in the reading of the page on screen', async () => {
    readings(STATE)
    const shown = await computePage(undefined)

    await expect(preview('A text', structuredClone(shown))).resolves.toEqual({
      outcome: 'failed',
      message: 'the page on screen was not read from the project',
    })
    await expect(preview('A text', shown)).resolves.toEqual(JSON.parse(wasm.preview(aocs(), 'A text')))
  })
})

test('a text is previewed as the core shows it in the project', async () => {
  server(aocs(), unsigned)
  const page = await computePage(undefined)

  await expect(preview('A text of {$no_such_value}', page)).resolves.toEqual(
    JSON.parse(wasm.preview(aocs(), 'A text of {$no_such_value}')),
  )
})
