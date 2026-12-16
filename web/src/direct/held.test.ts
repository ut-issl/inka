// Work held in the browser by the application opened directly: a judgement
// is signed with the browser's key and kept in the browser, the page is
// computed with it put in, and it can be undone before it is sent. GitHub is
// a repository in memory, the core the test build of `crate/inka-core-wasm`,
// which trusts the test issuer keys.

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
import { BranchSource, type HeldState, LOGGED_OUT } from './branchSource'
import { openedBy } from './github'
import { affectedOn, type HeldItem, heldIn, heldName, withHeld } from './held'
import type { Held, Summary } from './identity'
import { keptKey } from './key'
import { generationOf, HELD_PREFIX, memoryStore, NAMES, type Store } from './store'
import type { Locking } from './tokens'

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

/** The key of the seed of 32 bytes `seed`, kept in `store` as the browser keeps one. */
async function keepKeyOf(store: Store, seed: number): Promise<void> {
  const pkcs8 = new Uint8Array([
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
    ...new Array<number>(32).fill(seed),
  ])
  const privateKey = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, false, ['sign'])
  const exportable = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, true, ['sign'])
  const jwk = await crypto.subtle.exportKey('jwk', exportable)
  const publicKey = new Uint8Array(Buffer.from(jwk.x as string, 'base64url'))
  await store.put(NAMES.key, { privateKey, publicKey })
}

/** The certificate of `iwata` as the browser holds it. */
function iwata(): Held {
  return { certificate: CERTIFICATE, summary: JSON.parse(core.certificateSummary(CERTIFICATE)) as Summary }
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
}

/** The branch `main` of `github` opened by iwata, logged in, with what is held told to `told`. */
async function openAsIwata(
  github: Repository,
  store: Store = memoryStore(),
  locking: Locking | undefined = undefined,
): Promise<Opened> {
  if ((await keptKey(store)) === undefined) await keepKeyOf(store, 3)
  const told: HeldState[] = []
  const source = new BranchSource(
    openedBy('/owner/repo/tree/main') as never,
    () => Promise.resolve(core),
    github.request,
    () => {},
    () => Promise.resolve(core),
    { held: iwata(), store, key: () => keptKey(store), locking },
    (state) => told.push(state),
  )
  readFrom(source)
  return { source, store, told }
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
    const work = await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata'))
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
    const work = await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata'))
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
    const work = await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata'))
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
    const name = heldName('github.com/owner/repo/tree/main', 'iwata')
    const before = (await heldIn(store, name))?.items ?? []
    const target = before.find((item) => item.what === 'decision') as HeldItem
    const put = store.put.bind(store)
    const remove = store.delete.bind(store)
    store.put = () => Promise.reject(new Error('the storage is full'))
    store.delete = () => Promise.reject(new Error('the storage is full'))

    // Act
    const failure = await source.undo(target.id)

    // Assert
    store.put = put
    store.delete = remove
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
    const name = heldName('github.com/owner/repo/tree/main', 'iwata')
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

  test('is refused as changed when another tab held work meanwhile', async () => {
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

  test('is refused as changed when another tab held work between the check and the hold', async () => {
    // Arrange: the judgement passes the check; another tab holds an item
    // before this one takes the lock to hold (both signed outside it).
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    await keepKeyOf(store, 3)
    const name = heldName('github.com/owner/repo/tree/main', 'iwata')
    const intruder: HeldItem = { id: 'other-tab', made: '2026-12-16T00:00:00Z', what: 'decision', target: 'x', viewHash: null, side: null, label: 'accept', appends: {}, files: {}, basis: {} }
    let first = true
    const otherTabFirst: Locking = async (_name, act) => {
      if (first) {
        first = false
        const work = await heldIn(store, name)
        await store.put(name, { base: work?.base ?? 'tip', items: [...(work?.items ?? []), intruder] })
      }
      return act()
    }
    await openAsIwata(github, store, otherTabFirst)
    const shown = await page()

    // Act
    const outcome = await accept(shown, offered(shown))

    // Assert: changed, and only the other tab's item is held.
    expect(outcome.outcome).toBe('changed')
    expect((await heldIn(store, name))?.items.map((item) => item.id)).toEqual(['other-tab'])
  })

  test('that the browser storage refuses is a failed outcome, and holds once the storage answers', async () => {
    // Arrange: a store whose writes of held work fail until it is fixed.
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    let broken = true
    const failing: Store = {
      ...store,
      put: (name, value) =>
        broken && name.startsWith(HELD_PREFIX) ? Promise.reject(new Error('the storage is full')) : store.put(name, value),
    }
    await openAsIwata(github, failing)
    const shown = await page()
    const node = offered(shown)

    // Act
    const refused = await accept(shown, node)
    broken = false
    const again = await page()
    const kept = await accept(again, offered(again))

    // Assert: an answer, not a rejection, then a judgement held.
    expect(refused).toEqual({ outcome: 'failed', message: 'the storage is full' })
    expect(kept.outcome).toBe('recorded')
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

  test('leave out one whose target is as it was, and one with no target', () => {
    const targetless: HeldItem = { ...item, id: 'b', what: 'start', target: null, viewHash: null, side: null }
    expect(affectedOn(coreWith('pro'), new Map(), [item, targetless], CERTIFICATE)).toEqual([])
  })
})

describe('a logout in another tab', () => {
  /**
   * Locking in which, the first time the lock of the login is asked for,
   * another tab logs out first: it clears the store and starts a new
   * generation of the login under the lock, as `logOut` does.
   */
  function loggedOutFirst(store: Store): Locking {
    let done = false
    return async (_name, act) => {
      if (!done) {
        done = true
        const next = (await generationOf(store)) + 1
        await store.clear()
        await store.put(NAMES.generation, next)
      }
      return act()
    }
  }

  test('while a judgement is being held leaves nothing held after it', async () => {
    // Arrange: the judgement starts under the login; another tab logs out before it is held.
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    await keepKeyOf(store, 3)
    await openAsIwata(github, store, loggedOutFirst(store))
    const shown = await page()

    // Act
    const outcome = await accept(shown, offered(shown))

    // Assert: nothing held, and the page is told it was a logout.
    expect(outcome).toEqual({ outcome: 'failed', message: LOGGED_OUT })
    expect(await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata'))).toBeUndefined()
    expect(await keptKey(store)).toBeUndefined()
  })

  test('while an undo runs does not bring the cleared work back', async () => {
    // Arrange: two judgements held, then an undo whose lock another tab's logout takes first.
    const github = repositoryOf('review-loop')
    const store = memoryStore()
    await keepKeyOf(store, 3)
    await openAsIwata(github, store)
    let shown = await page()
    const first = offered(shown)
    await accept(shown, first)
    shown = await page()
    await accept(shown, offered(shown, [first.id]))
    const name = heldName('github.com/owner/repo/tree/main', 'iwata')
    const held = (await heldIn(store, name))?.items ?? []
    expect(held.length).toBeGreaterThanOrEqual(2)
    const { source } = await openAsIwata(github, store, loggedOutFirst(store))
    await page()

    // Act
    await source.undo((held[held.length - 1] as { id: string }).id)

    // Assert: what the logout cleared stays cleared.
    expect(await heldIn(store, name)).toBeUndefined()
  })
})
