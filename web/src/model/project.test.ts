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
import * as coreModule from './core'
import { provideCore } from './core'
import {
  choiceOf,
  computePage,
  decide,
  forgetProject,
  preview,
  recordsNothing,
  sessionOf,
  sessionUndecided,
  startSession,
} from './project'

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
  vi.restoreAllMocks()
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

/** What a server that is inka `serving` answers a page whose core states `core`, or states none. */
function refusalOf(core: string | null, serving: string) {
  return {
    refused: 'core_version',
    message:
      `this page computes with the core of inka ${core}, and this server is inka ${serving}: a recording server ` +
      'writes only what a page computing with the core of its own version decided; nothing was written. Load the ' +
      `page again from this server, or record with inka ${core}`,
    core,
    server: serving,
  }
}

/**
 * A server holding `files`, recording as `reviewer`, answering a write with
 * `writeStatus`. It is inka `serving`, the version of the core of the tests
 * unless said, and `null` for a server from before it said which it is; it
 * holds a request that writes or signs to the core of that version, as
 * `inka serve` does.
 */
function server(
  files: Map<string, Uint8Array>,
  reviewer: Reviewer | null,
  writeStatus = 200,
  serving: string | null = wasm.coreVersion(),
) {
  const fetcher = vi.fn((url: string, init?: RequestInit) => {
    if (url.endsWith('/api/session')) {
      return Promise.resolve(Response.json(serving === null ? { reviewer } : { reviewer, inka_version: serving }))
    }
    if (serving !== null && init?.method === 'POST') {
      const core = new Headers(init.headers).get('X-Inka-Core')
      if (core !== serving) return Promise.resolve(Response.json(refusalOf(core, serving), { status: 403 }))
    }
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

/** `holds` of the end-to-end tests with a defeater on its root that no record registers. */
function withNewDefeater(): Map<string, Uint8Array> {
  const files = filesOf(join(repository, 'web/e2e/fixtures/holds'))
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
      reviewer: 'e2e',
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
      expect.objectContaining({ target: 'fiat:worry', reviewer: 'iwata', sig: '-' }),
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
    // With the token, the version of inka the core that decided is built from.
    expect(init.headers).toMatchObject({ 'X-Inka-Session': 'the-token', 'X-Inka-Core': wasm.coreVersion() })
    const body = JSON.parse(init.body as string) as { state: unknown; files: Record<string, string>; append: string[] }
    expect(body.state).toEqual(STATE)
    // The stored view goes whole; the record file only as the line appended.
    expect(Object.keys(body.files).every((path) => path.startsWith('records/views/'))).toBe(true)
    expect(body.append).toHaveLength(1)
    expect(JSON.parse(body.append[0] ?? '')).toMatchObject({ reviewer: 'e2e', frontend: 'serve', sig: null })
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
    expect(JSON.parse(asked.records[0] ?? '')).toMatchObject({ reviewer: 'iwata', sig: '-' })
    expect((signCall?.[1] as RequestInit).headers).toMatchObject({ 'X-Inka-Core': wasm.coreVersion() })
    const [, init] = fetcher.mock.calls.at(-1) as [string, RequestInit]
    const body = JSON.parse(init.body as string) as { append: string[] }
    expect(JSON.parse(body.append[0] ?? '')).toMatchObject({ reviewer: 'iwata', sig: 'U0lHTkVE' })
  })

  test('whose write got no answer that says what became of it is not said to have recorded nothing', async () => {
    // Arrange: the page is read, and then the answer of the write is lost, or does not read.
    const reading = server(aocs(), unsigned)
    const page = (await computePage(undefined)) as unknown as Parameters<typeof acceptanceOf>[0]
    const answering = (answer: () => Promise<Response>) =>
      vi.stubGlobal(
        'fetch',
        vi.fn((url: string, init?: RequestInit) => (url.endsWith('/api/write') ? answer() : reading(url, init))),
      )
    const note =
      'It is not known whether the record was written. Read the project again, and look at what it holds, before deciding again.'

    // Act
    answering(() => Promise.reject(new TypeError('Failed to fetch')))
    const lost = await decide(unsigned, acceptanceOf(page), page)
    answering(() => Promise.resolve(new Response('<html>', { status: 200 })))
    const unreadable = await decide(unsigned, acceptanceOf(page), page)

    // Assert: the write may have been made, and the note says so.
    expect(lost).toEqual({ outcome: 'failed', message: 'no answer came from the server: Failed to fetch', note })
    expect(unreadable).toEqual({ outcome: 'failed', message: 'the server did not answer that it wrote', note })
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

describe('a page whose core is not of the version of the server that records', () => {
  /** Every request the page made that is not a read. */
  const posts = (fetcher: ReturnType<typeof server>) =>
    fetcher.mock.calls.filter(([, init]) => (init as RequestInit | undefined)?.method === 'POST')

  test('says so once it has asked the session, and records nothing: no session is started and nothing is sent', async () => {
    // Arrange: the page a server that records as nobody is shown; then a
    // server of another inka, on a project whose start would write a hold.
    server(withNewDefeater(), null)
    const readOnly = await computePage(undefined)
    forgetProject()
    const fetcher = server(withNewDefeater(), unsigned, 200, '0.0.1')

    // Act
    const who = await sessionOf()
    const page = await computePage(undefined)

    // Assert: read-only, with the reason, and the page of a server that records as nobody.
    expect(who).toEqual({ reviewer: null })
    expect(recordsNothing()).toBe(
      `this page computes with the core of inka ${wasm.coreVersion()}, and the server is inka 0.0.1: a recording ` +
        'server writes only what a page computing with the core of its own version decided. Load the page again ' +
        `from the server, or record with inka ${wasm.coreVersion()}`,
    )
    // Decided, and kept: the versions differ however often it is asked.
    expect(sessionUndecided()).toBe(false)
    await expect(sessionOf()).resolves.toEqual({ reviewer: null })
    expect(fetcher.mock.calls.filter(([url]) => url.endsWith('/api/session'))).toHaveLength(1)
    expect(page).toEqual(readOnly)
    expect(posts(fetcher)).toEqual([])
  })

  test('is read-only on a server that does not say which inka it is', async () => {
    const fetcher = server(withNewDefeater(), unsigned, 200, null)

    const who = await sessionOf()
    await computePage(undefined)

    expect(who).toEqual({ reviewer: null })
    expect(recordsNothing()).toMatch(/^the server does not say which version of inka it is, and this page computes/)
    expect(sessionUndecided()).toBe(false)
    expect(posts(fetcher)).toEqual([])
  })

  test('records on a server of the version of its core, and says nothing', async () => {
    const fetcher = server(withNewDefeater(), unsigned)

    const who = await sessionOf()
    await computePage(undefined)

    expect(who).toEqual({ reviewer: unsigned, inka_version: wasm.coreVersion() })
    expect(recordsNothing()).toBeNull()
    expect(writesOf(fetcher)).toHaveLength(1)
  })

  test('whose core did not load is not taken for one that records nothing: asked again, it records', async () => {
    // Arrange: the core fails to load when the session first asks for its
    // version, as a fetch of the module that failed for once, and loads
    // after that.
    const fetcher = server(withNewDefeater(), unsigned)
    const loading = vi.spyOn(coreModule, 'core').mockRejectedValueOnce(new Error('the module could not be fetched'))

    // Act: the session, a page read, and the session again.
    const first = await sessionOf()
    const undecided = sessionUndecided()
    const reason = recordsNothing()
    const sent = posts(fetcher).length
    await computePage(undefined)
    const again = await sessionOf()

    // Assert: nobody records while the version is not known, and no
    // difference of versions is claimed; then the reviewer of the server is
    // there, the session started, and the server was asked who records once.
    expect(loading).toHaveBeenCalled()
    expect(first).toEqual({ reviewer: null })
    expect(undecided).toBe(true)
    expect(reason).toBeNull()
    expect(sent).toBe(0)
    expect(again).toEqual({ reviewer: unsigned, inka_version: wasm.coreVersion() })
    expect(sessionUndecided()).toBe(false)
    expect(recordsNothing()).toBeNull()
    expect(writesOf(fetcher)).toHaveLength(1)
    expect(JSON.parse(writesOf(fetcher)[0]?.append[0] ?? '')).toMatchObject({ target: 'fiat:worry', label: 'hold' })
    expect(fetcher.mock.calls.filter(([url]) => url.endsWith('/api/session'))).toHaveLength(1)
  })

  test('says nothing on a server that does not record, whatever inka it is', async () => {
    server(aocs(), null, 200, '0.0.1')

    await expect(sessionOf()).resolves.toEqual({ reviewer: null })

    expect(recordsNothing()).toBeNull()
  })

  test('is shown the refusal of a server that refuses its write, and asks nothing more of it', async () => {
    // Arrange: the server took the page for one of its own when it was
    // asked the session, and is another inka when the write arrives.
    const answering = server(aocs(), unsigned)
    const page = (await computePage(undefined)) as unknown as Parameters<typeof acceptanceOf>[0]
    const refusing = server(aocs(), unsigned, 200, '999.0.0')
    const said = refusalOf(wasm.coreVersion(), '999.0.0').message

    // Act: a decision, a second one, and the start of the session again.
    const first = await decide(unsigned, acceptanceOf(page), page)
    const second = await decide(unsigned, acceptanceOf(page), page)
    const start = await startSession(unsigned)

    // Assert: the server's sentence each time, and one request in all — not
    // a change, which would have the page read the project and try again.
    expect(answering.mock.calls.length).toBeGreaterThan(0)
    expect(first).toEqual({ outcome: 'failed', message: said })
    expect(second).toEqual({ outcome: 'failed', message: said })
    expect(start).toBe(said)
    expect(recordsNothing()).toBe(said)
    expect(posts(refusing)).toHaveLength(1)
  })

  test('has no record signed by a server that refuses its core', async () => {
    server(aocs(), signing)
    const page = (await computePage(undefined)) as unknown as Parameters<typeof acceptanceOf>[0]
    const refusing = server(aocs(), signing, 200, '999.0.0')

    const response = await decide(signing, acceptanceOf(page), page)

    // The signing is refused, and the write is never asked for.
    expect(response).toEqual({ outcome: 'failed', message: refusalOf(wasm.coreVersion(), '999.0.0').message })
    expect(posts(refusing).map(([url]) => url)).toEqual(['./api/sign'])
  })
})

describe('a decision on the page on screen', () => {
  /** A server whose readings answer `aocs` with the states `states`, one per reading. */
  function readings(...states: unknown[]) {
    let reading = 0
    const fetcher = vi.fn((url: string, _init?: RequestInit) => {
      if (url.endsWith('/api/session')) {
        return Promise.resolve(Response.json({ reviewer: unsigned, inka_version: wasm.coreVersion() }))
      }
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

    await expect(preview('A text', structuredClone(shown), '')).resolves.toEqual({
      outcome: 'failed',
      message: 'the page on screen was not read from the project',
    })
    await expect(preview('A text', shown, '')).resolves.toEqual(JSON.parse(wasm.preview(aocs(), 'A text')))
  })
})

test('a text is previewed as the core shows it in the project', async () => {
  server(aocs(), unsigned)
  const page = await computePage(undefined)

  await expect(preview('A text of {$no_such_value}', page, '')).resolves.toEqual(
    JSON.parse(wasm.preview(aocs(), 'A text of {$no_such_value}')),
  )
})
