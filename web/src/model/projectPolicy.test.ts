// The data layer of the policy page with the real core: the review of the
// parts computed in the browser from the files `inka serve` hands over, and a
// decision on a part written through the server, the record as the lines
// appended and the version of the policy as a file of the same write.
//
// The core is the test build of `crate/inka-core-wasm`, as in
// `project.test.ts`.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { afterEach, beforeAll, describe, expect, test, vi } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import type { PartDecisionRequest } from '../generated/PartDecisionRequest'
import type { PolicyData } from '../generated/PolicyData'
import type { PolicyPage } from '../generated/PolicyPage'
import { provideCore } from './core'
import {
  computePage,
  convertAccounts,
  convertsAccounts,
  decideOnPart,
  forgetProject,
  policyPage,
  readFrom,
} from './project'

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

const MANIFEST = '[project]\nname = "t"\n\n[values]\nfiles = []\n\n[policy]\nfile = "project.inkapolicy"\n'
const ARGUMENT =
  'objective root {\n    ```\n    the claim\n    ```\n    supporters: cell\n}\n\n' +
  'fiat cell {\n    ```\n    the cell is charged\n    ```\n}\n'
const POLICY = 'role lead { alice }\n\naccept fiat * {\n    require: role(lead)\n}\n'

/** A project whose policy no one has accepted; without `policy`, one that names none. */
function project(policy: string | null = POLICY): Map<string, Uint8Array> {
  // Bytes of this realm's `Uint8Array`, which is the one the core checks for.
  const bytes = (text: string) => new Uint8Array(Buffer.from(text, 'utf8'))
  const files = new Map<string, Uint8Array>()
  files.set('inka.toml', bytes(policy === null ? MANIFEST.replace(/\n\[policy\][^]*$/, '\n') : MANIFEST))
  files.set('argument/a.inka', bytes(ARGUMENT))
  if (policy !== null) files.set('project.inkapolicy', bytes(policy))
  return files
}

type Reviewer = { approver: string; display_name: string | null; token: string; certificate: string | null }

const STATE = { files: { 'inka.toml': null }, directories: {} }

/** The signature the stand-in of the server fills in: it holds no key, and signs nothing for real. */
const SIGNED = 'U0lHTkVE'

/**
 * A server holding `files`, recording as `reviewer`, answering a write with
 * `writeStatus`, or with `write` when given, and a signing with `sign`: by
 * default each record back with {@link SIGNED} for its `sig`.
 */
function server(
  files: Map<string, Uint8Array>,
  reviewer: Reviewer | null,
  writeStatus = 200,
  sign?: () => Promise<Response>,
  write?: () => Promise<Response>,
) {
  const fetcher = vi.fn((url: string, init?: RequestInit) => {
    if (url.endsWith('/api/sign')) {
      if (sign !== undefined) return sign()
      const { records } = JSON.parse(init?.body as string) as { records: string[] }
      const signed = records.map((line) => JSON.stringify({ ...(JSON.parse(line) as object), sig: SIGNED }))
      return Promise.resolve(Response.json({ records: signed }))
    }
    if (url.endsWith('/api/session')) {
      return Promise.resolve(Response.json({ reviewer, inka_version: wasm.coreVersion() }))
    }
    if (url.endsWith('/api/files')) {
      const encoded: Record<string, string> = {}
      for (const [path, content] of files) encoded[path] = Buffer.from(content).toString('base64')
      return Promise.resolve(Response.json({ project: 'the-project', files: encoded, state: STATE }))
    }
    if (url.endsWith('/api/write')) {
      if (write !== undefined) return write()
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

function reviewed(page: PolicyPage): PolicyData {
  if (page.kind !== 'policy') throw new Error(`a policy to review: ${page.message}`)
  return page
}

/** The requests made to `path`, parsed. */
function requests(fetcher: ReturnType<typeof server>, path: string): Array<Record<string, unknown>> {
  return fetcher.mock.calls
    .filter(([url]) => url.endsWith(path))
    .map(([, init]) => JSON.parse(init?.body as string) as Record<string, unknown>)
}

/** An accept of `part` on the version `data` shows, replacing what it puts forward. */
function acceptOf(data: PolicyData, part: string): PartDecisionRequest {
  if (data.proposal.proposed === null) throw new Error('a version is put forward')
  return {
    version: data.proposal.version,
    replaced: data.proposal.proposed,
    decision: { label: 'accept', part, comment: null },
  }
}

// Before the tests that read from a source in place of `inka serve`: none is put back.
describe('the conversion of names to accounts', () => {
  const report = {
    file: 'project.inkapolicy',
    written: true,
    members: [{ role: 'lead', name: 'alice', outcome: { kind: 'converted', account: 'id(github:1)', source: 'records' } }],
    changed_roles: ['lead'],
  }

  /** A server holding the project, recording as `unsigned`, that answers a conversion with `answer`. */
  function converting(answer: () => Response) {
    const files = project()
    const fetcher = vi.fn((url: string, _init?: RequestInit) => {
      if (url.endsWith('/api/session')) {
        return Promise.resolve(Response.json({ reviewer: unsigned, inka_version: wasm.coreVersion() }))
      }
      if (url.endsWith('/api/files')) {
        const encoded: Record<string, string> = {}
        for (const [path, content] of files) encoded[path] = Buffer.from(content).toString('base64')
        return Promise.resolve(Response.json({ project: 'the-project', files: encoded, state: STATE }))
      }
      if (url.endsWith('/api/accounts')) return Promise.resolve(answer())
      return Promise.resolve(new Response('not found', { status: 404 }))
    })
    vi.stubGlobal('fetch', fetcher)
    return fetcher
  }

  test('is asked of the server with the state of the page on screen, the roles and whether GitHub is asked', async () => {
    // Arrange
    const fetcher = converting(() => Response.json(report))
    const shown = await computePage(undefined)

    // Act
    const actual = await convertAccounts(unsigned, shown, ['lead'], false)

    // Assert: one request, from the page of this session, and the server's answer handed on.
    expect(actual).toEqual({ outcome: 'converted', report })
    expect(requests(fetcher, '/api/accounts')).toEqual([{ state: STATE, roles: ['lead'], online: false }])
    const [, init] = fetcher.mock.calls.find(([url]) => url.endsWith('/api/accounts'))!
    expect(init?.method).toBe('POST')
    expect(new Headers(init?.headers).get('X-Inka-Session')).toBe('the-token')
    // The server converts, and the page that asks still says which core it computes with.
    expect(new Headers(init?.headers).get('X-Inka-Core')).toBe(wasm.coreVersion())
    expect(convertsAccounts()).toBe(true)
  })

  test('is not made by a server that refuses the core of the page, which says so and writes nothing', async () => {
    // Arrange
    const refusal = {
      refused: 'core_version',
      message: 'this page computes with the core of inka 0.0.1, and this server is inka 0.0.2: nothing was written',
      core: '0.0.1',
      server: '0.0.2',
    }
    const fetcher = converting(() => Response.json(refusal, { status: 403 }))
    const shown = await computePage(undefined)

    // Act: asked twice.
    const first = await convertAccounts(unsigned, shown, ['lead'], false)
    const second = await convertAccounts(unsigned, shown, ['lead'], false)

    // Assert: the server's sentence, nothing said to be written in part, and the server asked once.
    expect(first).toEqual({ outcome: 'failed', message: refusal.message })
    expect(second).toEqual({ outcome: 'failed', message: refusal.message })
    expect(requests(fetcher, '/api/accounts')).toHaveLength(1)
  })

  test('is a change when the server says the project is not what the page read', async () => {
    converting(() => Response.json({ message: 'project.inkapolicy changed after it was read' }, { status: 409 }))
    const shown = await computePage(undefined)

    expect(await convertAccounts(unsigned, shown, ['lead'], true)).toEqual({ outcome: 'changed' })
  })

  test('fails with the reason of the server, or with its status when it gave none', async () => {
    const answers = [
      () => Response.json({ message: 'the policy declares no role `crew`' }, { status: 422 }),
      () => new Response('<!doctype html>', { status: 200 }),
      () => new Response('', { status: 500 }),
      () => Response.json({ message: 'failed to write project.inkapolicy', partial: true }, { status: 500 }),
    ]
    converting(() => answers.shift()!())
    const shown = await computePage(undefined)

    expect(await convertAccounts(unsigned, shown, ['crew'], false)).toEqual({
      outcome: 'failed',
      message: 'the policy declares no role `crew`',
    })
    // A server that does not route the conversion answers with its viewer. An answer of success that does not
    // say what was converted leaves it unknown whether the file was written.
    expect(await convertAccounts(unsigned, shown, ['lead'], false)).toEqual({
      outcome: 'failed',
      message: 'the server did not answer with what became of each member',
      partial: true,
    })
    expect(await convertAccounts(unsigned, shown, ['lead'], false)).toEqual({
      outcome: 'failed',
      message: 'the server answered 500 to the conversion',
    })
    // A write that failed part-way is told apart: the file may be changed.
    expect(await convertAccounts(unsigned, shown, ['lead'], false)).toEqual({
      outcome: 'failed',
      message: 'failed to write project.inkapolicy',
      partial: true,
    })
  })
})

describe('the policy page', () => {
  test('is the core’s review of the files the page on screen was computed from', async () => {
    // Arrange
    server(project(), unsigned)
    const shown = await computePage(undefined)

    // Act
    const page = await policyPage(shown, null)

    // Assert: the page of the argument names the version, and the review is the core's, for the reviewer.
    expect(page).toEqual(JSON.parse(wasm.policyPage(project(), 'e2e')))
    const data = reviewed(page)
    expect(shown.kind === 'argument' ? shown.policy_version : undefined).toBe(data.proposal.version)
    expect(data.proposal.proposed).toEqual({ kind: 'no_version' })
    expect(data.review?.parts.map((part) => part.part)).toEqual(['role:lead', 'rule:accept fiat *', 'list'])
    const effect = data.review?.parts[1]?.effects[0]
    expect(effect?.changed).toEqual([
      {
        id: 'cell',
        mode: 'fiat',
        opening: 'the cell is charged',
        before: [],
        after: [{ rule: 'accept fiat *', require: 'role(lead, 1)' }],
      },
    ])
    expect(data.records_nothing).toBeNull()
    // The role names its member by name: the conversion to accounts has something to convert in it.
    expect(data.named_roles).toEqual(['lead'])
  })

  test('is asked against the version the reviewer stated, and says the core’s refusal of one that is not formal', async () => {
    server(project(), unsigned)
    const shown = await computePage(undefined)
    const unknown = `sha256:${'0'.repeat(64)}`

    const page = reviewed(await policyPage(shown, { kind: 'version', version: unknown }))

    expect(page.review).toBeNull()
    expect(page.refused).toBe(
      `the policy in the file cannot replace ${unknown}: it is not a formal version of the policy`,
    )
  })

  test('is shown on a read-only server, for no reviewer', async () => {
    server(project(), null)
    const shown = await computePage(undefined)

    const page = reviewed(await policyPage(shown, null))

    expect(page.review?.parts).toHaveLength(3)
    expect(page.review?.parts.every((part) => part.own === null)).toBe(true)
  })

  test('says so when the project has no policy, and its page names no version', async () => {
    server(project(null), unsigned)
    const shown = await computePage(undefined)

    const page = await policyPage(shown, null)

    expect(shown.kind === 'argument' && 'policy_version' in shown).toBe(false)
    expect(page).toEqual({
      kind: 'unavailable',
      message: 'the project has no policy: there is no part of a policy to record on',
    })
  })

  test('is not computed for a page that was not read from the project', async () => {
    const page = await policyPage({}, null)

    expect(page).toEqual({ kind: 'unavailable', message: 'the page on screen was not read from the project' })
  })
})

describe('a decision on a part', () => {
  test('writes the record as the line appended and the version of the policy as a file, in one write', async () => {
    // Arrange
    const fetcher = server(project(), unsigned)
    const shown = await computePage(undefined)
    const data = reviewed(await policyPage(shown, null))

    // Act
    const response = await decideOnPart(unsigned, acceptOf(data, 'list'), shown)

    // Assert: one write, on the state of the snapshot, with the session's token.
    expect(response.outcome).toBe('recorded')
    const [write] = requests(fetcher, '/api/write')
    expect(requests(fetcher, '/api/write')).toHaveLength(1)
    expect(write?.state).toEqual(STATE)
    const [line] = write?.append as string[]
    const record = JSON.parse(line ?? '') as Record<string, unknown>
    expect(record).toMatchObject({
      v: 3,
      target: 'policy:list',
      label: 'accept',
      reviewer: 'e2e',
      frontend: 'serve',
      policy_hash: null,
    })
    // Written unsigned, as the session records.
    expect(record.sig ?? null).toBeNull()
    // The version is stored under its hash, with the canonical text of the policy.
    const hex = data.proposal.version.replace('sha256:', '')
    const stored = write?.files as Record<string, string>
    expect(Object.keys(stored)).toEqual([`records/policies/${hex}.inkapolicy`])
    const text = Buffer.from(Object.values(stored)[0] ?? '', 'base64').toString('utf8')
    expect(text).toContain('accept fiat * {\n    require: role(lead, 1)\n}')
    const call = fetcher.mock.calls.find(([url]) => url.endsWith('/api/write'))
    expect((call?.[1]?.headers as Record<string, string>)['X-Inka-Session']).toBe('the-token')
  })

  test('records an abstain on a part, about no hold, which the review read again shows as the reviewer’s own', async () => {
    // Arrange
    const files = project()
    const fetcher = server(files, unsigned)
    const shown = await computePage(undefined)
    const data = reviewed(await policyPage(shown, null))
    const request: PartDecisionRequest = {
      version: data.proposal.version,
      replaced: { kind: 'no_version' },
      decision: { label: 'abstain', part: 'role:lead', hold: null, comment: null },
    }

    // Act: the decision, written into the project as the server writes it, and the page read again.
    const response = await decideOnPart(unsigned, request, shown)
    const [write] = requests(fetcher, '/api/write')
    const lines = write?.append as string[]
    files.set('records/e2e.jsonl', new Uint8Array(Buffer.from(lines.map((line) => `${line}\n`).join(''), 'utf8')))
    for (const [path, content] of Object.entries(write?.files as Record<string, string>)) {
      files.set(path, new Uint8Array(Buffer.from(content, 'base64')))
    }
    const after = reviewed(await policyPage(await computePage(undefined), null))

    // Assert: the record names the part and refers to no hold.
    expect(response.outcome).toBe('recorded')
    expect(lines).toHaveLength(1)
    const record = JSON.parse(lines[0] ?? '') as Record<string, unknown>
    expect(record).toMatchObject({ target: 'policy:role:lead', label: 'abstain' })
    expect(record.re ?? null).toBeNull()
    expect(after.review?.parts.map((part) => [part.part, part.own])).toEqual([
      ['role:lead', 'abstain'],
      ['rule:accept fiat *', null],
      ['list', null],
    ])
    expect(after.review?.abstained).toEqual([])
  })

  test('is a change, with nothing written, when the policy on screen is not the one in the file', async () => {
    const fetcher = server(project(), unsigned)
    const shown = await computePage(undefined)
    const data = reviewed(await policyPage(shown, null))

    const response = await decideOnPart(
      unsigned,
      { ...acceptOf(data, 'list'), version: `sha256:${'1'.repeat(64)}` },
      shown,
    )

    expect(response).toEqual({ outcome: 'changed' })
    expect(requests(fetcher, '/api/write')).toEqual([])
  })

  test('is a change when the server says the project changed before the write', async () => {
    server(project(), unsigned, 409)
    const shown = await computePage(undefined)
    const data = reviewed(await policyPage(shown, null))

    const response = await decideOnPart(unsigned, acceptOf(data, 'list'), shown)

    expect(response).toEqual({ outcome: 'changed' })
  })
})

describe('a decision on a part in a session that signs', () => {
  /** `files` with what a write of `erin`, unsigned, wrote into them: a hold on `list`; with the hold's identifier. */
  function withAHold(files: Map<string, Uint8Array>): string {
    const version = (JSON.parse(wasm.policyPage(files, 'erin')) as PolicyData).proposal.version
    const decided = wasm.decideOnPart(
      files,
      'erin',
      JSON.stringify({
        version,
        replaced: { kind: 'no_version' },
        decision: { label: 'hold', part: 'list', comment: 'is this every rule?' },
      }),
      '2026-12-15T09:00:00Z',
    )
    const response = JSON.parse(decided.response) as { outcome: string; records: string[] }
    if (response.outcome !== 'recorded') throw new Error(`the hold is placed: ${decided.response}`)
    for (const [path, content] of decided.writes) files.set(path, new Uint8Array(content))
    return response.records[0] ?? ''
  }

  /** The headers of the requests made to `path`. */
  function headersOf(fetcher: ReturnType<typeof server>, path: string): Array<Record<string, string>> {
    return fetcher.mock.calls
      .filter(([url]) => url.endsWith(path))
      .map(([, init]) => init?.headers as Record<string, string>)
  }

  test('says of no session that it records nothing on a part', async () => {
    server(project(), signing)
    const shown = await computePage(undefined)

    const data = reviewed(await policyPage(shown, null))

    expect(data.review?.parts).toHaveLength(3)
    expect(data.records_nothing).toBeNull()
  })

  test.each([
    ['accept', { label: 'accept', part: 'list', comment: null }, 'policy:list', false],
    ['hold', { label: 'hold', part: 'role:lead', comment: 'who is alice?' }, 'policy:role:lead', false],
    ['abstain', { label: 'abstain', part: 'list', hold: null, comment: null }, 'policy:list', false],
    ['abstain', { label: 'abstain', part: null, hold: '', comment: null }, 'policy:list', true],
    ['release', { label: 'release', hold: '', comment: 'it is every rule' }, 'policy:list', true],
  ] as const)(
    'has the %s the core drafted signed by the server, and writes it with the version of the policy: %j',
    async (label, decision, target, aboutTheHold) => {
      // Arrange: a project no one recorded on, or one with a hold on a part, which stored the version.
      const files = project()
      const hold = aboutTheHold ? withAHold(files) : null
      const fetcher = server(files, signing)
      const shown = await computePage(undefined)
      const data = reviewed(await policyPage(shown, null))
      const request = {
        version: data.proposal.version,
        replaced: { kind: 'no_version' },
        decision: hold === null ? decision : { ...decision, hold },
      } as PartDecisionRequest

      // Act
      const response = await decideOnPart(signing, request, shown)

      // Assert: one signing, of the draft the core wrote under the certificate.
      expect(response.outcome).toBe('recorded')
      const signings = requests(fetcher, '/api/sign')
      expect(signings).toHaveLength(1)
      const [drafted] = signings[0]?.records as string[]
      expect(signings[0]?.records).toHaveLength(1)
      const draft = JSON.parse(drafted ?? '') as Record<string, unknown>
      expect(draft).toMatchObject({
        v: 3,
        target,
        label,
        reviewer: 'iwata',
        frontend: 'serve',
        policy_hash: null,
        cert: certificate,
        sig: '-',
      })
      expect(typeof draft.key_id).toBe('string')
      expect(draft.re ?? null).toBe(hold)
      // Then one write, on the state of the snapshot: the signed record as the line appended.
      const writes = requests(fetcher, '/api/write')
      expect(writes).toHaveLength(1)
      expect(writes[0]?.state).toEqual(STATE)
      expect((writes[0]?.append as string[]).map((line) => JSON.parse(line) as unknown)).toEqual([
        { ...draft, sig: SIGNED },
      ])
      // The answer names the record by the identifier the draft already had.
      expect(response).toMatchObject({ outcome: 'recorded', records: [expect.stringMatching(/^sha256:/)] })
      // The version of the policy goes whole in the same write, where it is not stored yet.
      const name = `records/policies/${data.proposal.version.replace('sha256:', '')}.inkapolicy`
      const stored = writes[0]?.files as Record<string, string>
      if (aboutTheHold) {
        expect(stored).toEqual({})
        expect(files.has(name)).toBe(true)
      } else {
        expect(Object.keys(stored)).toEqual([name])
        expect(Buffer.from(stored[name] ?? '', 'base64').toString('utf8')).toContain('accept fiat * {')
      }
      // The signing came before the write, and both state the session and the core of the page.
      const posts = fetcher.mock.calls.map(([url]) => url).filter((url) => /\/api\/(sign|write)$/.test(url))
      expect(posts.map((url) => url.replace(/^.*\/api\//, ''))).toEqual(['sign', 'write'])
      for (const headers of [...headersOf(fetcher, '/api/sign'), ...headersOf(fetcher, '/api/write')]) {
        expect(headers).toMatchObject({ 'X-Inka-Session': 'the-token', 'X-Inka-Core': wasm.coreVersion() })
      }
    },
  )

  test('writes nothing when the server refuses to sign, and says the reason of the server', async () => {
    // Arrange: the certificate of the device expired since the server started.
    const why =
      "the signed record does not verify: the record's timestamp 2026-12-27T09:00:00Z lies outside the certificate's validity, 1970-01-01T00:00:00Z to 2026-12-26T00:00:00Z"
    const fetcher = server(project(), signing, 200, () =>
      Promise.resolve(Response.json({ message: why }, { status: 422 })),
    )
    const shown = await computePage(undefined)
    const data = reviewed(await policyPage(shown, null))

    // Act
    const response = await decideOnPart(signing, acceptOf(data, 'list'), shown)

    // Assert
    expect(response).toEqual({ outcome: 'failed', message: why })
    expect(requests(fetcher, '/api/sign')).toHaveLength(1)
    expect(requests(fetcher, '/api/write')).toEqual([])
  })

  test('writes nothing when the session of the server has ended', async () => {
    // Arrange: a server started again answers a token of the run before with 403, in text;
    // one that is gone answers nothing.
    const refusing = server(project(), signing, 200, () =>
      Promise.resolve(
        new Response('this request does not come from a page this server served for this run', { status: 403 }),
      ),
    )
    const shown = await computePage(undefined)
    const data = reviewed(await policyPage(shown, null))

    // Act
    const refused = await decideOnPart(signing, acceptOf(data, 'list'), shown)
    const gone = server(project(), signing, 200, () => Promise.reject(new TypeError('Failed to fetch')))
    const unreached = await decideOnPart(signing, acceptOf(data, 'list'), shown)

    // Assert
    expect(refused).toEqual({ outcome: 'failed', message: 'the server answered 403 to the signing' })
    expect(unreached).toEqual({ outcome: 'failed', message: 'could not reach the server: Failed to fetch' })
    expect(requests(refusing, '/api/write')).toEqual([])
    expect(requests(gone, '/api/write')).toEqual([])
  })

  test('writes no draft when the server answers the signing with fewer records than it was sent', async () => {
    const fetcher = server(project(), signing, 200, () => Promise.resolve(Response.json({ records: [] })))
    const shown = await computePage(undefined)
    const data = reviewed(await policyPage(shown, null))

    const response = await decideOnPart(signing, acceptOf(data, 'list'), shown)

    expect(response).toEqual({ outcome: 'failed', message: 'the server answered 200 to the signing' })
    expect(requests(fetcher, '/api/write')).toEqual([])
  })

  test('is a change when the write of the signed record meets a project that changed', async () => {
    // Arrange: the server signs, and answers the write with 409.
    const fetcher = server(project(), signing, 409)
    const shown = await computePage(undefined)
    const data = reviewed(await policyPage(shown, null))

    // Act
    const response = await decideOnPart(signing, acceptOf(data, 'list'), shown)

    // Assert: the record was signed and is not written; the page reads the project again.
    expect(response).toEqual({ outcome: 'changed' })
    expect(requests(fetcher, '/api/sign')).toHaveLength(1)
    expect(requests(fetcher, '/api/write')).toHaveLength(1)
  })

  test.each([
    ['the fetch rejects after the request was made', () => Promise.reject(new TypeError('Failed to fetch')), 'no answer came from the server: Failed to fetch'],
    ['the answer is a 200 whose body does not read', () => Promise.resolve(new Response('<html>', { status: 200 })), 'the server did not answer that it wrote'],
    ['the answer is a 200 that does not say it wrote', () => Promise.resolve(Response.json({})), 'the server did not answer that it wrote'],
  ] as const)(
    'does not say that nothing was recorded when the write got no answer that says what became of it: %s',
    async (_, answer, why) => {
      // Arrange: the server signs; the signed record and the version may be written, and the page cannot tell.
      const fetcher = server(project(), signing, 200, undefined, answer)
      const shown = await computePage(undefined)
      const data = reviewed(await policyPage(shown, null))

      // Act
      const response = await decideOnPart(signing, acceptOf(data, 'list'), shown)

      // Assert: a failure with the note that the record may be there; one signing, one write, no second try.
      expect(response).toEqual({
        outcome: 'failed',
        message: why,
        note: 'It is not known whether the record was written. Read the project again, and look at what it holds, before deciding again.',
      })
      expect(requests(fetcher, '/api/sign')).toHaveLength(1)
      expect(requests(fetcher, '/api/write')).toHaveLength(1)
    },
  )

  test('says the same of an unsigned record on a part whose write got no answer', async () => {
    server(project(), unsigned, 200, undefined, () => Promise.reject(new TypeError('Failed to fetch')))
    const shown = await computePage(undefined)
    const data = reviewed(await policyPage(shown, null))

    const response = await decideOnPart(unsigned, acceptOf(data, 'list'), shown)

    expect(response).toMatchObject({ outcome: 'failed', message: 'no answer came from the server: Failed to fetch' })
    expect(response.outcome === 'failed' ? response.note : undefined).toMatch(/^It is not known whether the record was written\./)
  })

  test('has nothing signed for a decision the core refuses', async () => {
    const fetcher = server(project(), signing)
    const shown = await computePage(undefined)
    const data = reviewed(await policyPage(shown, null))

    const response = await decideOnPart(
      signing,
      { ...acceptOf(data, 'list'), decision: { label: 'accept', part: 'role:nobody', comment: null } },
      shown,
    )

    expect(response).toEqual({ outcome: 'refused', message: 'the policy has no part `role:nobody`' })
    expect(requests(fetcher, '/api/sign')).toEqual([])
    expect(requests(fetcher, '/api/write')).toEqual([])
  })
})

// The last of the file: once a source is read from, the page is no longer
// read from `inka serve`.
describe('a source that keeps what is decided', () => {
  test('holds no record on a part in the browser, and its page says that it records none', async () => {
    // Arrange: the application opened directly keeps judgements on nodes until they are sent.
    const files = project()
    const record = vi.fn()
    readFrom({
      read: () => Promise.resolve({ project: 'the-project', files, state: null }),
      session: () => Promise.resolve({ reviewer: unsigned }),
      record,
    })
    const shown = await computePage(undefined)

    // Act
    const data = reviewed(await policyPage(shown, null))
    const response = await decideOnPart(unsigned, acceptOf(data, 'list'), shown)

    // Assert
    const sentence =
      'a record on a part of the policy is not held in the browser to be sent: `inka review --policy` writes one; nothing was written'
    expect(data.review?.parts).toHaveLength(3)
    expect(data.records_nothing).toBe(sentence)
    expect(response).toEqual({ outcome: 'refused', message: sentence })
    expect(record).not.toHaveBeenCalled()
  })
})

describe('the conversion of names to accounts, opened directly', () => {
  test('is not asked of a server by the application opened directly, which does not offer it', async () => {
    // Arrange: a source in place of `inka serve`.
    const fetcher = server(project(), unsigned)
    readFrom({
      read: () => Promise.resolve({ project: 'the-project', files: project(), state: STATE }),
      session: () => Promise.resolve({ reviewer: unsigned }),
    })
    const shown = await computePage(undefined)

    // Act
    const actual = await convertAccounts(unsigned, shown, ['lead'], false)

    // Assert
    expect(convertsAccounts()).toBe(false)
    expect(actual.outcome).toBe('failed')
    expect(requests(fetcher, '/api/accounts')).toEqual([])
  })
})
