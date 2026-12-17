// Work held in the browser by the application opened directly: a judgement
// is signed with the browser's key and kept in the browser, the page is
// computed with it put in, and it can be undone before it is sent. GitHub is
// a repository in memory, the core the test build of `crate/inka-core-wasm`,
// which trusts the test issuer keys.
//
// What is guaranteed of held work, and named so below:
// - H1: a judgement is held, or undone, only under the login the page shows;
// - H2: two tabs cannot both hold on what they read;
// - H3: what one account holds, another account's login leaves as it is.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { afterEach, beforeAll, describe, expect, test } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { NodeData } from '../generated/NodeData'
import type { Page } from '../generated/Page'
import type { Snapshot } from '../generated/Snapshot'
import { type Core, provideCore } from '../model/core'
import { computePage, decide, forgetProject, readFrom } from '../model/project'
import { filesUnder, Repository } from '../test/githubRepository'
import { BranchSource, HEAD_UNKNOWN, type HeldState, LOGIN_CHANGED, LOGIN_CHANGED_UNDO } from './branchSource'
import { openedBy } from './github'
import { affectedOn, CORE_CANNOT_RECORD, countHeld, type HeldItem, heldIn, heldName, withHeld } from './held'
import { accountOfSummary, type Held, type Summary } from './identity'
import type { KeptKey } from './key'
import { type Keeping, type Login, type MemoryStore, memoryStore, SessionAt, type Store } from './store'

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
/** A certificate a test issuer key gave the key of the seed of 32 bytes `3`, for `iwata`. */
const CERTIFICATE = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()

let core: Core
beforeAll(() => {
  wasm.initSync({
    module: readFileSync(join(repository, 'crate/inka-core-wasm/pkg-test/inka_core_wasm_bg.wasm')),
  })
  core = wasm as unknown as Core
  provideCore(core)
})

afterEach(() => {
  forgetProject()
})

/** The key of the seed of 32 bytes `seed`, as the browser keeps one. */
async function keyOf(seed: number): Promise<KeptKey> {
  const pkcs8 = new Uint8Array([
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
    ...new Array<number>(32).fill(seed),
  ])
  const privateKey = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, false, ['sign'])
  const exportable = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, true, ['sign'])
  const jwk = await crypto.subtle.exportKey('jwk', exportable)
  return { privateKey, publicKey: new Uint8Array(Buffer.from(jwk.x as string, 'base64url')) }
}

/** A login of `account` with the key of `seed`, as the browser holds one. */
async function loginOf(account: string, seed: number): Promise<Login> {
  return {
    account,
    tokens: { access: 'ghu_1', accessExpiresAt: 1, refresh: 'ghr_1', refreshExpiresAt: 2 },
    key: await keyOf(seed),
    certificate: CERTIFICATE,
  }
}

/** Logs `account` in to `store`, as a login does: a new generation, and nothing else touched. */
async function logIn(store: Store, account: string, seed: number): Promise<number> {
  const login = await loginOf(account, seed)
  const { generation } = await store.session()
  return (await store.commit(generation, () => login, { advance: true })).generation
}

/** Logs out of `store`, as a logout does: a new generation, and everything cleared. */
async function logOutOf(store: Store): Promise<void> {
  const { generation } = await store.session()
  await store.commit(generation, () => null, { advance: true, clear: true })
}

/** The certificate of `iwata` as the browser holds it. */
function iwata(): Held {
  return { certificate: CERTIFICATE, summary: JSON.parse(core.certificateSummary(CERTIFICATE)) as Summary }
}

/**
 * The name iwata's work for `main` is held under: by the account of the
 * certificate, as the application names it, not by the name `iwata`.
 */
function iwataName(): string {
  return heldName('github.com/owner/repo/tree/main', accountOfSummary(iwata().summary))
}

/** A repository whose `main` holds the fixture `name`. */
function repositoryOf(name: string): Repository {
  const made = new Repository()
  made.commitFiles('main', filesUnder(join(repository, 'tests/fixtures', name)))
  return made
}

/**
 * `format-2` with a defeater no record registers, as the native fixture
 * `format-2-new-defeater` is: a session that starts on it registers the
 * defeater, so the start writes records.
 */
function repositoryWithNewDefeater(): Repository {
  const files = filesUnder(join(repository, 'web/e2e/fixtures/format-2'))
  const path = 'argument/review.inka'
  const text = new TextDecoder().decode(files.get(path))
  const more = `${text.replace('defeaters: doubt\n', 'defeaters: doubt, worry\n')}\nfiat worry {\n    \`\`\`\n    The ground may not last.\n    \`\`\`\n}\n`
  if (more === text) throw new Error('the root of format-2 has one defeater')
  files.set(path, new TextEncoder().encode(more))
  const made = new Repository()
  made.commitFiles('main', files)
  return made
}

interface Opened {
  source: BranchSource
  store: Store
  told: HeldState[]
  /** How many times the page was told the login is no longer the one it shows. */
  changes: () => number
}

/**
 * The branch `main` of `github` opened by iwata, logged in, with what is
 * held told to `told`. The page shows the login `store` holds as it opens;
 * it reads and writes through `through`, when a test stands between.
 */
async function openAsIwata(
  github: Repository,
  store: Store = memoryStore(),
  through: Store = store,
  path = '/owner/repo/tree/main',
  ofVersion: Core = core,
): Promise<Opened> {
  if ((await store.session()).login === null) await logIn(store, 'github:1001', 3)
  const told: HeldState[] = []
  let changes = 0
  const source = new BranchSource(
    openedBy(path) as never,
    () => Promise.resolve(core),
    github.request,
    () => {},
    () => Promise.resolve(ofVersion),
    {
      held: iwata(),
      session: new SessionAt(through, (await store.session()).generation),
      changed: () => {
        changes += 1
      },
    },
    (state) => told.push(state),
  )
  readFrom(source)
  return { source, store, told, changes: () => changes }
}

/** `store`, with `before` run once, just before its first write of held work. */
function beforeFirstKeep(store: Store, before: () => Promise<void>): Store {
  let first = true
  return {
    ...store,
    keep: async <T>(expected: number, name: string, change: Keeping<T>) => {
      if (first) {
        first = false
        await before()
      }
      return store.keep(expected, name, change)
    },
  }
}

/** The page computed now, as an argument. */
async function page(): Promise<Snapshot> {
  const computed: Page = await computePage(undefined)
  if (computed.kind !== 'argument') throw new Error(`the page was rejected: ${JSON.stringify(computed)}`)
  return computed
}

/** A node the queue offers iwata to accept, other than those `except` names. */
function offered(shown: Snapshot, except: string[] = []): NodeData {
  const node = shown.nodes.find(
    (candidate) =>
      candidate.review !== null &&
      (except.length > 0 || candidate.review.state === 'not_accepted') &&
      !except.includes(candidate.id) &&
      candidate.view_hash !== null &&
      candidate.side !== null,
  )
  if (node === undefined) throw new Error('no node to accept')
  return node
}

async function accept(shown: Snapshot, node: NodeData): Promise<DecisionResponse> {
  return decide(
    { approver: 'iwata', display_name: null, token: '', certificate: CERTIFICATE },
    {
      target: node.id,
      view_hash: node.view_hash,
      ...(node.side === null ? {} : { side: node.side }),
      decision: { label: 'accept', comment: null },
    },
    shown,
  )
}

describe('a judgement held in the browser', () => {
  test('takes the target out of the queue, and is in the browser, not on the branch', async () => {
    // Arrange
    const github = repositoryOf('review-loop')
    const { store } = await openAsIwata(github)
    const shown = await page()
    const node = offered(shown)
    const before = github.asked.filter((request) => request.method !== 'GET').length

    // Act
    const outcome = await accept(shown, node)
    const after = await page()

    // Assert: recorded, the node is no longer one to accept, and nothing was written to GitHub.
    expect(outcome.outcome).toBe('recorded')
    expect(after.nodes.find((candidate) => candidate.id === node.id)?.review?.state).not.toBe('not_accepted')
    expect(github.asked.filter((request) => request.method !== 'GET').length).toBe(before)
    const work = await heldIn(store, iwataName())
    const decisions = work?.items.filter((item) => item.what === 'decision') ?? []
    expect(decisions).toHaveLength(1)
    expect(decisions[0]?.target).toBe(node.id)
    expect(decisions[0]?.side).toBe(node.side)
    expect(github.filesOf('main').get('records/iwata.jsonl')).toBeUndefined()
  })

  test('is signed with the browser key: the core reads it as iwata’s, under the certificate', async () => {
    // Arrange
    const github = repositoryOf('review-loop')
    const { store } = await openAsIwata(github)
    const shown = await page()
    await accept(shown, offered(shown))

    // Act: the branch with the held work put in, read by the core without the browser.
    const work = await heldIn(store, iwataName())
    const merged = withHeld(github.filesOf('main'), work?.items ?? [])
    const record = new TextDecoder()
      .decode(merged.get('records/iwata.jsonl'))
      .split('\n')
      .filter((line) => line.includes('"accept"'))
      .at(-1) as string

    // Assert: signed (no placeholder signature left), and the page as computed natively counts it.
    expect(record).toContain('"cert":"ssh-ed25519-cert-v01@openssh.com ')
    expect(record).not.toContain('"sig":"-"')
    const computed = JSON.parse(core.page(merged, undefined, CERTIFICATE)) as Page
    expect(computed.kind).toBe('argument')
  })

  test('names the browser as the front end it was made in, as the session start does', async () => {
    // Arrange: a defeater no record registers, which the start of the session registers.
    const github = repositoryWithNewDefeater()
    const { store } = await openAsIwata(github)
    const shown = await page()

    // Act: a hold on the root, which the holds already on it allow.
    const node = shown.nodes.find((candidate) => candidate.id === 'root') as NodeData
    const outcome = await decide(
      { approver: 'iwata', display_name: null, token: '', certificate: CERTIFICATE },
      {
        target: node.id,
        view_hash: node.view_hash,
        ...(node.side === null ? {} : { side: node.side }),
        decision: { label: 'hold', comment: 'why' },
      },
      shown,
    )
    expect(outcome.outcome).toBe('recorded')

    // Assert: the start of the session and the decision both held records,
    // and every one of them says "browser".
    const work = await heldIn(store, iwataName())
    const linesOf = (what: 'start' | 'decision') =>
      (work?.items ?? []).filter((item) => item.what === what).flatMap((item) => Object.values(item.appends).flat())
    const started = linesOf('start')
    const decided = linesOf('decision')
    expect(started.length).toBeGreaterThan(0)
    expect(decided.length).toBeGreaterThan(0)
    for (const line of [...started, ...decided]) {
      expect((JSON.parse(line) as { frontend: string }).frontend).toBe('browser')
    }
  })

  test('undone tells the page what is held at once, even when the branch cannot be read again', async () => {
    // Arrange
    const github = repositoryOf('review-loop')
    const { source, told } = await openAsIwata(github)
    const shown = await page()
    await accept(shown, offered(shown))
    const decision = told.at(-1)?.work?.items.find((item) => item.what === 'decision')
    expect(decision).toBeDefined()
    told.length = 0

    // Act: GitHub no longer answers, and the judgement is undone.
    github.failing = true
    const failure = await source.undo((decision as HeldItem).id)

    // Assert: undone, and told without a reading.
    expect(failure).toBeNull()
    expect(told.at(-1)?.work?.items.some((item) => item.id === (decision as HeldItem).id) ?? false).toBe(false)
  })

  test('an undo the browser storage refuses says so and leaves what is held', async () => {
    // Arrange
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    const { source } = await openAsIwata(github, store)
    const shown = await page()
    await accept(shown, offered(shown))
    const name = iwataName()
    const before = (await heldIn(store, name))?.items ?? []
    const target = before.find((item) => item.what === 'decision') as HeldItem
    store.failNextCommit(new Error('the storage is full'))

    // Act
    const failure = await source.undo(target.id)

    // Assert
    expect(failure).toContain('the storage is full')
    expect((await heldIn(store, name))?.items.map((item) => item.id)).toEqual(before.map((item) => item.id))
  })

  test('a reading cancelled before it ends tells the page nothing of what is held', async () => {
    // Arrange
    const github = repositoryOf('review-loop')
    const { source, told } = await openAsIwata(github)
    const shown = await page()
    await accept(shown, offered(shown))
    told.length = 0
    const controller = new AbortController()

    // Act: a reading cancelled while GitHub answers its last request, as a
    // page cancels one another focus supersedes: the branch is read, and
    // what is held is read after.
    github.onRequest = () => controller.abort()
    await source.read(controller.signal).catch(() => undefined)
    github.onRequest = () => {}

    // Assert
    expect(told).toEqual([])
  })

  test('can be undone before it is sent, with what was held after it, and leaves no trace', async () => {
    // Arrange: two judgements held.
    const github = repositoryOf('review-loop')
    const { source, store } = await openAsIwata(github)
    const first = await page()
    const firstNode = offered(first)
    await accept(first, firstNode)
    const second = await page()
    await accept(second, offered(second, [firstNode.id]))
    const name = iwataName()
    const held = (await heldIn(store, name))?.items ?? []
    const decisions = held.filter((item) => item.what === 'decision')
    expect(decisions).toHaveLength(2)

    // Act: the first judgement undone.
    await source.undo((decisions[0] as { id: string }).id)
    const after = await page()

    // Assert: both judgements are gone from what is held, the node is offered again, and GitHub was never written.
    const left = (await heldIn(store, name))?.items.filter((item) => item.what === 'decision') ?? []
    expect(left).toEqual([])
    expect(after.nodes.find((candidate) => candidate.id === firstNode.id)?.review?.state).toBe('not_accepted')
    expect(github.asked.every((request) => request.method === 'GET')).toBe(true)
  })

  test('outlives the page: a new page in the same browser reads it back', async () => {
    // Arrange
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    await openAsIwata(github, store)
    const shown = await page()
    const node = offered(shown)
    await accept(shown, node)
    forgetProject()

    // Act: the page opened afresh in the same browser.
    await openAsIwata(github, store)
    const again = await page()

    // Assert
    expect(again.nodes.find((candidate) => candidate.id === node.id)?.review?.state).not.toBe('not_accepted')
  })

  test('names the judgements on targets whose content changed when the branch moved', async () => {
    // Arrange: a judgement held, then the judged node edited on the branch.
    const github = repositoryOf('review-loop')
    const { told } = await openAsIwata(github)
    const shown = await page()
    const node = offered(shown)
    await accept(shown, node)
    const files = github.filesOf('main')
    const path = `argument/${node.file.split('/').at(-1) as string}`
    const text = new TextDecoder().decode(files.get(path))
    const edited = text.replace(node.local.description ?? '', `${node.local.description ?? ''} Edited on the branch.`)
    expect(edited).not.toBe(text)
    files.set(path, new TextEncoder().encode(edited))
    github.commitFiles('main', files, 'edit')

    // Act
    await page()

    // Assert
    const last = told.at(-1) as HeldState
    expect(last.affected.map((item) => item.target)).toEqual([node.id])
  })

  test('H2: is refused as changed when another tab held work meanwhile', async () => {
    // Arrange: a page computed, then another judgement held from another page of the same browser.
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    await openAsIwata(github, store)
    const stale = await page()
    const other = await page()
    await accept(other, offered(other))

    // Act: the stale page decides.
    const outcome = await accept(stale, offered(stale))

    // Assert
    expect(outcome.outcome).toBe('changed')
  })

  test('H2: is refused as changed when another tab held work between the check and the hold', async () => {
    // Arrange: the judgement passes the check; another tab holds an item
    // before this one's write (both signed before it).
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    const generation = await logIn(store, 'github:1001', 3)
    const name = iwataName()
    const intruder: HeldItem = { id: 'other-tab', made: '2026-12-16T00:00:00Z', what: 'decision', target: 'x', viewHash: null, side: null, label: 'accept', appends: {}, files: {}, basis: {} }
    const otherTabFirst = beforeFirstKeep(store, async () => {
      await store.keep(generation, name, () => ({ base: 'tip', items: [intruder] }))
    })
    await openAsIwata(github, store, otherTabFirst)
    const shown = await page()

    // Act
    const outcome = await accept(shown, offered(shown))

    // Assert: changed, and only the other tab's item is held.
    expect(outcome.outcome).toBe('changed')
    expect((await heldIn(store, name))?.items.map((item) => item.id)).toEqual(['other-tab'])
  })

  test('H2: is refused as changed when another tab undid what the page read and held as much instead', async () => {
    // Arrange: one item held, which the page is computed with; before the page's write, another tab undoes
    // it and holds another, so that as many are held as the page read.
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    const generation = await logIn(store, 'github:1001', 3)
    const item = (id: string): HeldItem => ({ id, made: '2026-12-16T00:00:00Z', what: 'decision', target: null, viewHash: null, side: null, label: 'accept', appends: {}, files: {}, basis: {} })
    await store.keep(generation, iwataName(), () => ({ base: 'tip', items: [item('x')] }))
    const swapped = beforeFirstKeep(store, async () => {
      await store.keep(generation, iwataName(), () => ({ base: 'tip', items: [item('y')] }))
    })
    await openAsIwata(github, store, swapped)
    const shown = await page()

    // Act
    const outcome = await accept(shown, offered(shown))

    // Assert: changed, and what the other tab held is as it left it.
    expect(outcome.outcome).toBe('changed')
    expect((await heldIn(store, iwataName()))?.items.map((held) => held.id)).toEqual(['y'])
  })

  test('an undo before the branch was read says so, and is not taken for done', async () => {
    const github = repositoryOf('review-loop')
    const { source } = await openAsIwata(github)
    expect(await source.undo('anything')).toMatch(/nothing was undone: the branch has not been read yet/)
  })

  test('what the start of the session placed, once undone, is placed again at the next reading', async () => {
    // Arrange: a defeater no record registers, which the start of the session registers and holds.
    const github = repositoryWithNewDefeater()
    const { source, store } = await openAsIwata(github)
    await page()
    const starts = async () => ((await heldIn(store, iwataName()))?.items ?? []).filter((item) => item.what === 'start')
    const [start] = await starts()
    expect(start).toBeDefined()

    // Act: the start undone, as the page undoes it, and the page read again.
    expect(await source.undo((start as HeldItem).id)).toBeNull()
    expect(await starts()).toEqual([])
    await page()

    // Assert: registered again, once.
    expect(await starts()).toHaveLength(1)
  })

  test('that the browser storage refuses is a failed outcome, and holds once the storage answers', async () => {
    // Arrange: a store whose next write fails as it commits.
    const github = repositoryOf('review-loop')
    const store: MemoryStore = memoryStore()
    await openAsIwata(github, store)
    const shown = await page()
    const node = offered(shown)
    store.failNextCommit(new Error('the storage is full'))

    // Act
    const refused = await accept(shown, node)
    const again = await page()
    const kept = await accept(again, offered(again))

    // Assert: an answer, not a rejection, then a judgement held.
    expect(refused).toEqual({ outcome: 'failed', message: 'the storage is full' })
    expect(kept.outcome).toBe('recorded')
  })

  test('names a judgement made on a later commit when the branch is back at the commit of the first', async () => {
    // Arrange: one judgement held at commit A; the branch moves to B, where another node is edited and
    // judged as edited; then the branch is back at A.
    const github = repositoryOf('review-loop')
    const { told } = await openAsIwata(github)
    const atA = github.refs.get('main') as string
    const shown = await page()
    const first = offered(shown)
    await accept(shown, first)
    const files = github.filesOf('main')
    const second = offered(await page(), [first.id])
    const path = `argument/${second.file.split('/').at(-1) as string}`
    const text = new TextDecoder().decode(files.get(path))
    const edited = text.replace(second.local.description ?? '', `${second.local.description ?? ''} Edited at B.`)
    expect(edited).not.toBe(text)
    files.set(path, new TextEncoder().encode(edited))
    github.commitFiles('main', files, 'B')
    const atB = await page()
    const secondAtB = atB.nodes.find((candidate) => candidate.id === second.id) as NodeData
    expect((await accept(atB, secondAtB)).outcome).toBe('recorded')

    // Act
    github.refs.set('main', atA)
    await page()

    // Assert: the judgement made at B is on content the branch no longer has.
    expect((told.at(-1) as HeldState).affected.map((item) => item.target)).toEqual([second.id])
  })

  test('nothing is recorded on a pull request whose repository GitHub no longer names, and no work is put in', async () => {
    // Arrange: work held for `main` of the repository; a pull request of the same head name, its repository gone.
    const github = repositoryOf('review-loop')
    github.pulls.push({ number: 7, head: 'main', base: 'main', title: 'from a fork', state: 'open', headGone: true })
    const store = memoryStore()
    const generation = await logIn(store, 'github:1001', 3)
    const other: HeldItem = { id: 'for-main', made: '2026-12-16T00:00:00Z', what: 'decision', target: null, viewHash: null, side: null, label: 'accept', appends: {}, files: {}, basis: {} }
    await store.keep(generation, iwataName(), () => ({ base: 'tip', items: [other] }))
    const before = await store.kept()
    const { source, told } = await openAsIwata(github, store, store, '/owner/repo/pull/7')
    const shown = await page()

    // Act
    const outcome = await accept(shown, offered(shown))
    const undone = await source.undo('for-main')

    // Assert: read, with nothing of `main`'s put in; nothing held, nothing undone.
    expect(outcome).toEqual({ outcome: 'failed', message: HEAD_UNKNOWN })
    expect(undone).toContain(HEAD_UNKNOWN)
    expect(told.at(-1)).toEqual({ work: undefined, affected: [] })
    expect(await store.kept()).toEqual(before)
    expect(countHeld(await store.kept())).toBe(1)
  })

  test('a pull request whose repository goes while its tip stays is no longer recorded on, nor undone on', async () => {
    // Arrange: a pull request from a branch GitHub names the repository of, with a judgement held on it.
    const github = repositoryOf('review-loop')
    const pull = { number: 7, head: 'main', base: 'main', title: 'a pull request', state: 'open' as const, headGone: false }
    github.pulls.push(pull)
    const { source, store, told } = await openAsIwata(github, memoryStore(), undefined, '/owner/repo/pull/7')
    const shown = await page()
    const first = offered(shown)
    expect((await accept(shown, first)).outcome).toBe('recorded')
    const held = (await heldIn(store, iwataName()))?.items ?? []
    expect(held.length).toBeGreaterThan(0)
    const before = await store.kept()

    // Act: the repository of its branch is deleted; the head commit is the same, and the page reads again.
    pull.headGone = true
    const again = await page()
    const outcome = await accept(again, offered(again, [first.id]))
    const undone = await source.undo((held.at(-1) as HeldItem).id)

    // Assert: the reading is of the branch alone, and what was held is neither added to nor undone.
    expect(told.at(-1)).toEqual({ work: undefined, affected: [] })
    expect(again.nodes.find((candidate) => candidate.id === first.id)?.review?.state).toBe('not_accepted')
    expect(outcome).toEqual({ outcome: 'failed', message: HEAD_UNKNOWN })
    expect(undone).toContain(HEAD_UNKNOWN)
    expect(await store.kept()).toEqual(before)
  })

  test('a core that does not name the browser in what it drafts holds nothing, and nothing is signed', async () => {
    // Arrange: the core the project names is one from before recording in the browser: it takes no front end.
    const older = new Proxy(core, {
      get: (target, name) =>
        name === 'decide' || name === 'start'
          ? (...given: unknown[]) =>
              (target[name as 'decide'] as (...of: unknown[]) => unknown)(...given.slice(0, -1))
          : name === 'recordToSign'
            ? () => {
                throw new Error('a record was to be signed')
              }
            : target[name as keyof Core],
    })
    const github = repositoryOf('review-loop')
    const { store } = await openAsIwata(github, memoryStore(), undefined, undefined, older)
    const shown = await page()

    // Act
    const outcome = await accept(shown, offered(shown))

    // Assert
    expect(outcome).toEqual({ outcome: 'failed', message: CORE_CANNOT_RECORD })
    expect(countHeld(await store.kept())).toBe(0)
  })

  test('keeps the judgements already affected by a branch edit said, when another one is held', async () => {
    // Arrange: a judgement held, its node edited on the branch, the page read again.
    const github = repositoryOf('review-loop')
    const { told } = await openAsIwata(github)
    const shown = await page()
    const node = offered(shown)
    await accept(shown, node)
    const files = github.filesOf('main')
    const path = `argument/${node.file.split('/').at(-1) as string}`
    const text = new TextDecoder().decode(files.get(path))
    files.set(path, new TextEncoder().encode(text.replace(node.local.description ?? '', `${node.local.description ?? ''} Edited.`)))
    github.commitFiles('main', files, 'edit')
    const after = await page()
    expect((told.at(-1) as HeldState).affected.map((item) => item.target)).toEqual([node.id])

    const toldBefore = told.length

    // Act: another judgement held.
    const second = offered(after, [node.id])
    const outcome = await accept(after, second)

    // Assert: the second one is held and said so, and the first one is still said to be affected.
    expect(outcome.outcome).toBe('recorded')
    expect(told.length).toBeGreaterThan(toldBefore)
    const last = told.at(-1) as HeldState
    expect(last.work?.items.some((item) => item.what === 'decision' && item.target === second.id)).toBe(true)
    expect(last.affected.map((item) => item.target)).toEqual([node.id])
  })
})

describe('the held judgements a branch edit affects', () => {
  /** A core whose every page has the node `x` with the view hash `h`, on `side`. */
  const coreWith = (side: 'pro' | 'con' | null) =>
    ({ page: () => JSON.stringify({ kind: 'argument', nodes: [{ id: 'x', view_hash: 'h', side }] }) }) as unknown as Core
  const item: HeldItem = {
    id: 'a',
    made: '2026-12-16T00:00:00Z',
    what: 'decision',
    target: 'x',
    viewHash: 'h',
    side: 'pro',
    label: 'accept',
    appends: {},
    files: {},
    basis: {},
  }

  test('include one whose target moved to the other side, its content the same', () => {
    expect(affectedOn(coreWith('con'), new Map(), [item], CERTIFICATE)).toEqual([item])
    expect(affectedOn(coreWith(null), new Map(), [item], CERTIFICATE)).toEqual([item])
  })

  test('check each on the tip with those before it put in, those without a target too, and leave the tip as it is', () => {
    // A core whose node `x` reads `h2` once the file `marker` is there.
    const reading = {
      page: (files: Map<string, Uint8Array>) =>
        JSON.stringify({ kind: 'argument', nodes: [{ id: 'x', view_hash: files.has('marker') ? 'h2' : 'h', side: 'pro' }] }),
    } as unknown as Core
    const marker: HeldItem = { ...item, id: 'm', what: 'start', target: null, viewHash: null, side: null, files: { marker: 'AA==' } }
    const onMarker: HeldItem = { ...item, id: 'b', viewHash: 'h2' }
    const tip = new Map<string, Uint8Array>([['other', new Uint8Array([1])]])
    // Decided after the marker was held: as judged. Before it: not what was judged.
    expect(affectedOn(reading, tip, [marker, onMarker], CERTIFICATE)).toEqual([])
    expect(affectedOn(reading, tip, [onMarker, marker], CERTIFICATE)).toEqual([onMarker])
    expect([...tip.keys()]).toEqual(['other'])
  })

  test('leave out one whose target is as it was, and one with no target', () => {
    const targetless: HeldItem = { ...item, id: 'b', what: 'start', target: null, viewHash: null, side: null }
    expect(affectedOn(coreWith('pro'), new Map(), [item, targetless], CERTIFICATE)).toEqual([])
  })
})

describe('H1: held work is written only under the login the page shows', () => {
  test('a logout in another tab while a judgement is being held leaves nothing held after it', async () => {
    // Arrange: the judgement starts under the login; another tab logs out before it is held.
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    await logIn(store, 'github:1001', 3)
    const { changes } = await openAsIwata(github, store, beforeFirstKeep(store, () => logOutOf(store)))
    const shown = await page()

    // Act
    const outcome = await accept(shown, offered(shown))

    // Assert: nothing held, and the page is told the login changed.
    expect(outcome).toEqual({ outcome: 'failed', message: LOGIN_CHANGED })
    expect(await heldIn(store, iwataName())).toBeUndefined()
    expect((await store.session()).login).toBeNull()
    expect(changes()).toBe(1)
  })

  test("another account's login in another tab while a judgement is being held leaves nothing held after it", async () => {
    // Arrange
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    await logIn(store, 'github:1001', 3)
    const { changes } = await openAsIwata(
      github,
      store,
      beforeFirstKeep(store, async () => void (await logIn(store, 'github:2002', 4))),
    )
    const shown = await page()

    // Act
    const outcome = await accept(shown, offered(shown))

    // Assert
    expect(outcome).toEqual({ outcome: 'failed', message: LOGIN_CHANGED })
    expect(await heldIn(store, iwataName())).toBeUndefined()
    expect(changes()).toBe(1)
  })

  test('a page that shows an older login holds nothing, and says so before it signs', async () => {
    // Arrange: the page opened, then the browser logged out and in again.
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    const { changes } = await openAsIwata(github, store)
    const shown = await page()
    await logOutOf(store)
    await logIn(store, 'github:1001', 3)

    // Act
    const outcome = await accept(shown, offered(shown))

    // Assert
    expect(outcome).toEqual({ outcome: 'failed', message: LOGIN_CHANGED })
    expect(await heldIn(store, iwataName())).toBeUndefined()
    expect(changes()).toBe(1)
  })

  test('a logout in another tab while an undo runs does not bring the cleared work back', async () => {
    // Arrange: two judgements held, then an undo another tab's logout comes before.
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    await openAsIwata(github, store)
    let shown = await page()
    const first = offered(shown)
    await accept(shown, first)
    shown = await page()
    await accept(shown, offered(shown, [first.id]))
    const held = (await heldIn(store, iwataName()))?.items ?? []
    expect(held.length).toBeGreaterThanOrEqual(2)
    const { source, changes } = await openAsIwata(github, store, beforeFirstKeep(store, () => logOutOf(store)))
    await page()

    // Act
    const failure = await source.undo((held[held.length - 1] as { id: string }).id)

    // Assert: what the logout cleared stays cleared, and the page is told.
    expect(failure).toBe(LOGIN_CHANGED_UNDO)
    expect(await heldIn(store, iwataName())).toBeUndefined()
    expect(changes()).toBe(1)
  })
})

describe("H3: what one account holds, another account's login leaves as it is", () => {
  test('the work stays under its approver, and the new account holds under its own', async () => {
    // Arrange: iwata holds a judgement and leaves without a logout.
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    await openAsIwata(github, store)
    const shown = await page()
    await accept(shown, offered(shown))
    const name = iwataName()
    const before = await heldIn(store, name)
    expect(before?.items.length).toBeGreaterThan(0)

    // Act: another account logs in, in the same browser.
    await logIn(store, 'github:2002', 4)

    // Assert: iwata's work is as it was, under iwata's name, and is no one else's.
    expect(await heldIn(store, name)).toEqual(before)
    expect(heldName('github.com/owner/repo/tree/main', 'github:2002')).not.toBe(name)
    expect(await heldIn(store, heldName('github.com/owner/repo/tree/main', 'github:2002'))).toBeUndefined()
  })

  test('the work is held by the account, not by the name the certificate records under', () => {
    // The account of the test certificate, as `<provider>:<account>`; its reviewer is `iwata`.
    const account = accountOfSummary(iwata().summary)
    expect(account).toMatch(/^[a-z-]+:\d+$/)
    expect(iwataName()).toBe(`held:github.com/owner/repo/tree/main:${account}`)
    expect(iwataName()).not.toContain('iwata')
  })
})
