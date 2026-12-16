// Sending the work held in the browser as one commit, against a repository on
// GitHub held in memory: onto a pull request's branch, onto the reviewer's
// branch and pull request from `main` and from a branch no pull request is
// open from, refused when the branch moved, and a second sending added to the
// pull request already open.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { afterEach, beforeAll, describe, expect, test } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import type { DecisionData } from '../generated/DecisionData'
import type { NodeData } from '../generated/NodeData'
import type { Page } from '../generated/Page'
import type { Snapshot } from '../generated/Snapshot'
import { type Core, provideCore } from '../model/core'
import { computePage, decide, forgetProject, readFrom } from '../model/project'
import { filesUnder, Repository } from '../test/githubRepository'
import { BranchSource, type HeldState } from './branchSource'
import { openedBy, type Requesting } from './github'
import {
  BEING_SENT,
  CLAIM_LOST,
  forgetSent,
  MAY_BE_SENT,
  type HeldItem,
  heldIn,
  heldName,
  type HeldWork,
  markSending,
  OTHERS_PUBLICATION,
  publishingHeld,
  renewSending,
  SENDING_FOR,
  settle,
  undo,
  unmarkSending,
} from './held'
import type { Held, Summary } from './identity'
import { keptKey } from './key'
import { compareUrl, reviewBranch, UNDONE_WHILE_SENDING } from './send'
import { IDENTITY_LOCK, memoryStore, NAMES, type Store } from './store'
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
const CERTIFICATE = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
const decoder = new TextDecoder()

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

function iwata(): Held {
  return { certificate: CERTIFICATE, summary: JSON.parse(core.certificateSummary(CERTIFICATE)) as Summary }
}

const fixture = () => filesUnder(join(repository, 'tests/fixtures/review-loop'))

/** A repository whose `main` holds the review-loop fixture. */
function repositoryWithMain(): Repository {
  const made = new Repository()
  made.commitFiles('main', fixture())
  return made
}

/**
 * A lock that runs what holds it one at a time, as Web Locks do: what asks
 * for it while it is held waits, forever if the holder waits for it.
 */
function serializingLock(): Locking {
  const tails = new Map<string, Promise<unknown>>()
  return <T>(name: string, act: () => Promise<T>): Promise<T> => {
    const before = tails.get(name) ?? Promise.resolve()
    const result = before.then(act, act)
    tails.set(
      name,
      result.catch(() => undefined),
    )
    return result
  }
}

/** The page opened at `path` of `github` by iwata, logged in. */
async function openAsIwata(
  github: Repository,
  path: string,
  store: Store = memoryStore(),
  request: Requesting = github.request,
  locking?: Locking,
) {
  if ((await keptKey(store)) === undefined) await keepKeyOf(store, 3)
  const told: HeldState[] = []
  const source = new BranchSource(
    openedBy(path) as never,
    () => Promise.resolve(core),
    request,
    () => {},
    () => Promise.resolve(core),
    { held: iwata(), store, key: () => keptKey(store), locking },
    (state) => told.push(state),
  )
  readFrom(source)
  return { source, store, told }
}

async function page(): Promise<Snapshot> {
  const computed: Page = await computePage(undefined)
  if (computed.kind !== 'argument') throw new Error(`the page was rejected: ${JSON.stringify(computed)}`)
  return computed
}

function judgeable(shown: Snapshot): NodeData {
  const node = shown.nodes.find(
    (candidate) => candidate.review !== null && candidate.view_hash !== null && candidate.side !== null,
  )
  if (node === undefined) throw new Error('no node to judge')
  return node
}

async function judge(shown: Snapshot, node: NodeData, decision: DecisionData) {
  const outcome = await decide(
    { approver: 'iwata', display_name: null, token: '', certificate: CERTIFICATE },
    { target: node.id, view_hash: node.view_hash, ...(node.side === null ? {} : { side: node.side }), decision },
    shown,
  )
  expect(outcome.outcome).toBe('recorded')
}

const ACCEPT: DecisionData = { label: 'accept', comment: null }
const RAISE: DecisionData = {
  label: 'raise',
  id: 'sent_from_the_browser',
  description: 'A defeater written in the browser',
  until: null,
  from_hold: null,
}

describe('sending what is held', () => {
  test('from a pull request’s branch adds exactly one commit to it, with the records, views and a defeater', async () => {
    // Arrange: a pull request from `feature`, an acceptance and a defeater raised held on it.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    const node = judgeable(shown)
    await judge(shown, node, ACCEPT)
    const again = await page()
    await judge(again, judgeable(again), {
      label: 'raise',
      id: 'sent_from_the_browser',
      description: 'A defeater written in the browser',
      until: null,
      from_hold: null,
    })
    const depth = github.depthOf('feature')

    // Act
    const sent = await source.send()

    // Assert: one commit, holding the signed records, a stored view and the defeater; nothing held any more.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature', pull: { number: 1, opened: false } })
    expect(github.depthOf('feature')).toBe(depth + 1)
    const files = github.filesOf('feature')
    const records = decoder.decode(files.get('records/iwata.jsonl'))
    expect(records.split('\n').filter((line) => line !== '').length).toBeGreaterThanOrEqual(2)
    expect(records).not.toContain('"sig":"-"')
    expect([...files.keys()].some((path) => path.startsWith('records/views/') && !fixture().has(path))).toBe(true)
    // The argument file itself declares the defeater, not only the hold that names it.
    expect(decoder.decode(files.get('argument/mission.inka'))).toContain('sent_from_the_browser')
    expect(decoder.decode(fixture().get('argument/mission.inka'))).not.toContain('sent_from_the_browser')
    expect(await heldIn(store, heldName('github.com/owner/repo/tree/feature', 'iwata'))).toBeUndefined()
    expect(github.pulls).toHaveLength(1)
  })

  test('from `main` makes the reviewer’s branch and a pull request, and leaves `main` alone', async () => {
    // Arrange
    const github = repositoryWithMain()
    const mainTip = github.refs.get('main')
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert
    const branch = reviewBranch('iwata')
    expect(sent).toMatchObject({ outcome: 'sent', branch, pull: { number: 1, opened: true } })
    expect(github.refs.get('main')).toBe(mainTip)
    expect(github.commits.get(github.refs.get(branch) as string)?.parents).toEqual([mainTip])
    expect(github.pulls).toEqual([{ number: 1, head: branch, base: 'main', title: 'review: iwata', state: 'open' }])
    expect(decoder.decode(github.filesOf(branch).get('records/iwata.jsonl'))).toContain('"accept"')
  })

  test('a second sending from `main` adds a commit to the reviewer’s open pull request', async () => {
    // Arrange: one sending made, then another judgement held from `main`.
    const github = repositoryWithMain()
    const store = memoryStore()
    const first = await openAsIwata(github, '/owner/repo/tree/main', store)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    await first.source.send()
    forgetProject()
    const second = await openAsIwata(github, '/owner/repo/tree/main', store)
    const later = await page()
    await judge(later, judgeable(later), { label: 'hold', comment: 'not yet: the margin is not shown' })
    const branch = reviewBranch('iwata')
    const depth = github.depthOf(branch)

    // Act
    const sent = await second.source.send()

    // Assert: the same pull request, one more commit on its branch, with both records.
    expect(sent).toMatchObject({ outcome: 'sent', branch, pull: { number: 1, opened: false } })
    expect(github.pulls).toHaveLength(1)
    expect(github.depthOf(branch)).toBe(depth + 1)
    const records = decoder.decode(github.filesOf(branch).get('records/iwata.jsonl'))
    expect(records).toContain('"accept"')
    expect(records).toContain('"hold"')
  })

  test('after the branch moved commits nothing, and reading again names the affected judgement', async () => {
    // Arrange: a judgement held on `feature`, then the judged node edited on the branch by someone else.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    const { source, told } = await openAsIwata(github, '/owner/repo/tree/feature')
    const shown = await page()
    const node = judgeable(shown)
    await judge(shown, node, ACCEPT)
    const files = github.filesOf('feature')
    const path = `argument/${node.file.split('/').at(-1) as string}`
    const text = decoder.decode(files.get(path))
    files.set(path, new TextEncoder().encode(text.replace(node.local.description, `${node.local.description} Edited.`)))
    const moved = github.commitFiles('feature', files, 'edit')
    const writes = github.asked.filter((request) => request.method !== 'GET').length

    // Act
    const sent = await source.send()
    await page()

    // Assert: nothing written, the branch where the other commit put it, the judgement named.
    expect(sent).toEqual({ outcome: 'moved' })
    expect(github.asked.filter((request) => request.method !== 'GET').length).toBe(writes)
    expect(github.refs.get('feature')).toBe(moved)
    expect((told.at(-1) as HeldState).affected.map((item) => item.target)).toEqual([node.id])
  })

  test('a branch no pull request is open from is not committed to: the reviewer’s branch and pull request into it are', async () => {
    // Arrange: `feature`, with no pull request, opened as a branch.
    const github = repositoryWithMain()
    const featureTip = github.commitFiles('feature', fixture(), 'feature')
    const store = memoryStore()
    const first = await openAsIwata(github, '/owner/repo/tree/feature', store)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await first.source.send()

    // Assert: `feature` left alone; a branch of the reviewer's made from it, with a pull request into it.
    const branch = reviewBranch('iwata', 'feature')
    expect(branch).toBe('inka/iwata-on-feature')
    expect(sent).toMatchObject({ outcome: 'sent', branch, pull: { number: 1, opened: true } })
    expect(github.refs.get('feature')).toBe(featureTip)
    expect(github.commits.get(github.refs.get(branch) as string)?.parents).toEqual([featureTip])
    expect(github.pulls).toEqual([{ number: 1, head: branch, base: 'feature', title: 'review: iwata', state: 'open' }])

    // Act again: a second sending from `feature` adds to that pull request.
    forgetProject()
    const second = await openAsIwata(github, '/owner/repo/tree/feature', store)
    const later = await page()
    await judge(later, judgeable(later), { label: 'hold', comment: 'not yet: the margin is not shown' })
    const depth = github.depthOf(branch)
    const again = await second.source.send()

    // Assert
    expect(again).toMatchObject({ outcome: 'sent', branch, pull: { number: 1, opened: false } })
    expect(github.pulls).toHaveLength(1)
    expect(github.depthOf(branch)).toBe(depth + 1)
    expect(github.refs.get('feature')).toBe(featureTip)
  })

  test('a branch opened as a branch takes the commit itself when a pull request is open from it', async () => {
    // Arrange
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/tree/feature')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    const depth = github.depthOf('feature')

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature', pull: { number: 1, opened: false } })
    expect(github.depthOf('feature')).toBe(depth + 1)
    expect(github.pulls).toHaveLength(1)
  })

  test('forgets only the items sent: what another tab held meanwhile stays held', async () => {
    // Arrange: a pull request's branch with one judgement held; another item held while the commit is made.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const opened = await openAsIwata(github, '/owner/repo/pull/1')
    const { source, store } = opened
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    const name = heldName('github.com/owner/repo/tree/feature', 'iwata')
    const held = (await heldIn(store, name)) as HeldWork
    const other: HeldItem = { ...(held.items[0] as HeldItem), id: 'held-by-another-tab' }
    const request = github.request
    Object.defineProperty(source, 'request', {
      value: (async (url, init) => {
        if (init?.method === 'POST' && String(url).endsWith('/git/commits')) {
          const now = (await heldIn(store, name)) as HeldWork
          await store.put(name, { ...now, items: [...now.items, other] })
        }
        return request(url, init)
      }) satisfies typeof request,
    })

    // The other tab's item was found affected by a reading meanwhile.
    Object.defineProperty(source, 'affected', { value: [other], writable: true })
    const { told } = opened

    // Act
    const sent = await source.send()

    // Assert: it stays held, and keeps its known change.
    expect(sent.outcome).toBe('sent')
    expect((await heldIn(store, name))?.items.map((item) => item.id)).toEqual(['held-by-another-tab'])
    expect(told.at(-1)?.affected.map((item) => item.id)).toEqual(['held-by-another-tab'])
  })

  test('a send whose work the browser cannot forget says so, and sending again publishes nothing twice', async () => {
    // Arrange: a store whose writes fail once the branch is being moved.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const inner = memoryStore()
    let failing = false
    const store: Store = {
      ...inner,
      put: (name, value) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.put(name, value)),
      delete: (name) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.delete(name)),
    }
    const { source } = await openAsIwata(github, '/owner/repo/pull/1', store)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    github.onRequest = () => {
      if (github.asked.at(-1)?.url.endsWith('/graphql') === true) failing = true
    }

    // Act
    const sent = await source.send()

    // Assert: on GitHub, with a warning; the work still listed.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature' })
    expect((sent as { warning?: string }).warning).toContain('could not forget')
    const lines = () => decoder.decode(github.filesOf('feature').get('records/iwata.jsonl')).split('\n').length
    const depth = github.depthOf('feature')
    const count = lines()

    // Act again: the page read again, as it is after a sending, and the same work sent again, the storage still failing.
    await page()
    const again = await source.send()

    // Assert: nothing sent again — no second commit, no line twice.
    expect(again.outcome).toBe('failed')
    expect(github.depthOf('feature')).toBe(depth)
    expect(lines()).toBe(count)

    // And once the storage answers, the next reading forgets it.
    failing = false
    await page()
    expect(await heldIn(store, heldName('github.com/owner/repo/tree/feature', 'iwata'))).toBeUndefined()
  })

  test('the reviewer’s branches of two branches read never share a name', () => {
    expect(reviewBranch('iwata', 'feature/x')).not.toBe(reviewBranch('iwata', 'feature-x'))
    expect(reviewBranch('iwata', 'a-on-b')).not.toBe(reviewBranch('iwata-on-a', 'b'))
    expect(reviewBranch('iwata')).toBe('inka/iwata')
    expect(reviewBranch('iwata', 'feature')).toBe('inka/iwata-on-feature')
    expect(reviewBranch('iwata', 'feature', 2)).toBe('inka/iwata-on-feature-2')
    expect(reviewBranch('a.b@example.org')).toBe('inka/a%2Eb%40example%2Eorg')
  })

  test('a reviewer’s branch left by a closed pull request is not replaced: the next name is taken', async () => {
    // Arrange: `inka/iwata`, left by a closed pull request, at a commit of its own.
    const github = repositoryWithMain()
    const left = github.commitFiles('inka/iwata', fixture(), 'left')
    github.pulls.push({ number: 1, head: 'inka/iwata', base: 'main', title: 'review: iwata', state: 'closed' })
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata-2', pull: { number: 2, opened: true } })
    expect(github.refs.get('inka/iwata')).toBe(left)
    expect(github.asked.some((asked) => (asked.body as { force?: boolean } | undefined)?.force === true)).toBe(false)
  })

  test('a reviewer’s branch another device made meanwhile is neither replaced nor taken up', async () => {
    // Arrange: the other device makes `inka/iwata` just before this one's would be made.
    const github = repositoryWithMain()
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    let other: string | undefined
    const request = github.request
    Object.defineProperty(source, 'request', {
      value: (async (url, init) => {
        if (init?.method === 'POST' && String(url).endsWith('/git/refs') && other === undefined) {
          github.refs.set('inka/iwata', github.refs.get('main') as string)
          other = github.commitFiles('inka/iwata', github.filesOf('main'), 'other device')
        }
        return request(url, init)
      }) satisfies typeof request,
    })

    // Act
    const sent = await source.send()

    // Assert: the other device's branch is left as it is; this one's commit is on the next name.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata-2', pull: { opened: true } })
    expect(github.refs.get('inka/iwata')).toBe(other)
  })

  test('a reviewer’s name held by a branch no pull request was opened from is passed over', async () => {
    // Arrange: `inka/iwata`, made by someone for other work, with no pull request.
    const github = repositoryWithMain()
    const theirs = github.commitFiles('inka/iwata', fixture(), 'unrelated work')
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: its history is not added to; the next name is made from `main`.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata-2', pull: { number: 1, opened: true } })
    expect(github.refs.get('inka/iwata')).toBe(theirs)
    expect(github.commits.get(github.refs.get('inka/iwata-2') as string)?.parents).toEqual([github.refs.get('main')])
  })

  test('a tree GitHub lists only in part is not sent onto', async () => {
    // Arrange
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    github.truncated.add(github.commits.get(github.refs.get('feature') as string)?.tree as string)
    const writes = github.asked.filter((request) => request.method !== 'GET').length

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'failed' })
    expect((sent as { message: string }).message).toContain('too large')
    expect(github.asked.filter((request) => request.method !== 'GET').length).toBe(writes)
  })

  test('the branch of a pull request since closed is not committed to', async () => {
    // Arrange: pull request 1 from `feature`, closed after the page read it.
    const github = repositoryWithMain()
    const featureTip = github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    ;(github.pulls[0] as { state: string }).state = 'closed'

    // Act
    const sent = await source.send()

    // Assert: onto the reviewer's branch for `feature`, with a pull request into it.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata-on-feature', pull: { opened: true } })
    expect(github.refs.get('feature')).toBe(featureTip)
  })

  test('a file held whole that the branch changed since is not overwritten, also after reading again', async () => {
    // Arrange: a defeater raised on a pull request's branch, then the same argument file edited there.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    const node = judgeable(shown)
    await judge(shown, node, RAISE)
    const files = github.filesOf('feature')
    const path = `argument/${node.file.split('/').at(-1) as string}`
    files.set(path, new TextEncoder().encode(`${decoder.decode(files.get(path))}\n// edited by someone else\n`))
    github.commitFiles('feature', files, 'edit')
    expect(await source.send()).toEqual({ outcome: 'moved' })
    await page()
    const tip = github.refs.get('feature')

    // Act: sending again, on the branch as now read.
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'failed' })
    expect((sent as { message: string }).message).toContain('was changed on feature')
    expect(github.refs.get('feature')).toBe(tip)
  })

  test('two defeaters raised in one file are sent onto the reviewer’s open pull request', async () => {
    // Arrange: a first sending from `main` opened the reviewer's pull request; then two raises in one file.
    const github = repositoryWithMain()
    const store = memoryStore()
    const first = await openAsIwata(github, '/owner/repo/tree/main', store)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    expect((await first.source.send()).outcome).toBe('sent')
    forgetProject()
    const second = await openAsIwata(github, '/owner/repo/tree/main', store)
    const later = await page()
    const node = judgeable(later)
    await judge(later, node, RAISE)
    const after = await page()
    await judge(after, after.nodes.find((candidate) => candidate.id === node.id) as NodeData, {
      ...RAISE,
      id: 'a_second_defeater',
    })

    // Act
    const sent = await second.source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata', pull: { number: 1, opened: false } })
    const argument = decoder.decode(github.filesOf('inka/iwata').get('argument/mission.inka'))
    expect(argument).toContain('sent_from_the_browser')
    expect(argument).toContain('a_second_defeater')
  })

  test('nothing is published onto the reviewer’s branch when the branch read moves meanwhile', async () => {
    // Arrange: `main` moves while the commit for the reviewer's branch is being made.
    const github = repositoryWithMain()
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    const request = github.request
    Object.defineProperty(source, 'request', {
      value: (async (url, init) => {
        if (init?.method === 'POST' && String(url).endsWith('/git/commits')) {
          github.commitFiles('main', fixture(), 'moved meanwhile')
        }
        return request(url, init)
      }) satisfies typeof request,
    })

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toEqual({ outcome: 'moved' })
    expect(github.refs.has('inka/iwata')).toBe(false)
    expect(github.pulls).toHaveLength(0)
  })

  test('a pull request that could not be opened is said so, with GitHub’s page for opening it', async () => {
    // Arrange
    const github = repositoryWithMain()
    github.refusePulls = true
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: the commit is on the reviewer's branch; the work is no longer held.
    expect(sent).toMatchObject({
      outcome: 'unopened',
      branch: 'inka/iwata',
      base: 'main',
      compare: 'https://github.com/owner/repo/compare/main...inka/iwata?expand=1',
    })
    expect(github.refs.has('inka/iwata')).toBe(true)
    expect(await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata'))).toBeUndefined()
    expect(github.pulls).toHaveLength(0)
  })

  test('GitHub’s page for opening a pull request spells each name encoded', () => {
    expect(compareUrl('owner', 'repo', 'feature/x y', reviewBranch('a.b@example.org', 'feature/x y'))).toBe(
      'https://github.com/owner/repo/compare/feature/x%20y...inka/a%252Eb%2540example%252Eorg-on-feature%252Fx%2520y?expand=1',
    )
  })

  test('what is being sent cannot be undone meanwhile, and can again once a sending committed nothing', async () => {
    // Arrange: one judgement held on a pull request's branch; an undo tried while the commit is being made.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    const name = heldName('github.com/owner/repo/tree/feature', 'iwata')
    const id = ((await heldIn(store, name)) as HeldWork).items[0]?.id as string
    let undone: string | null | undefined
    const request = github.request
    Object.defineProperty(source, 'request', {
      value: (async (url, init) => {
        if (init?.method === 'POST' && String(url).endsWith('/git/commits') && undone === undefined) {
          undone = await source.undo(id)
        }
        return request(url, init)
      }) satisfies typeof request,
    })

    // Act
    const sent = await source.send()

    // Assert: the undo was refused, and what was sent is on GitHub and forgotten.
    expect(undone).toContain(BEING_SENT)
    expect(sent.outcome).toBe('sent')
    expect(await heldIn(store, name)).toBeUndefined()
  })

  test('a sending that committed nothing leaves its work undoable', async () => {
    // Arrange: the branch moves before the sending, so nothing is committed.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    github.commitFiles('feature', fixture(), 'moved')
    const name = heldName('github.com/owner/repo/tree/feature', 'iwata')
    const id = ((await heldIn(store, name)) as HeldWork).items[0]?.id as string

    // Act
    const sent = await source.send()
    const undone = await source.undo(id)

    // Assert
    expect(sent).toEqual({ outcome: 'moved' })
    expect(undone).toBeNull()
    expect(await heldIn(store, name)).toBeUndefined()
  })

  test('a record file that is a symbolic link on the branch is neither written through nor replaced', async () => {
    // Arrange: `records/iwata.jsonl` a link on the pull request's branch.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    const linked = github.linkOn('feature', 'records/iwata.jsonl', '../elsewhere.jsonl')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: nothing committed, the link left as it was.
    expect(sent.outcome).toBe('failed')
    expect((sent as { message: string }).message).toContain('symbolic link')
    expect(github.refs.get('feature')).toBe(linked)
  })

  test('the reviewer’s open pull request is found under a later name when an earlier name is free', async () => {
    // Arrange: `inka/iwata` gone with its closed pull request; `inka/iwata-2` open into `main`.
    const github = repositoryWithMain()
    github.pulls.push({ number: 1, head: 'inka/iwata', base: 'main', title: 'review: iwata', state: 'closed' })
    github.commitFiles('inka/iwata-2', fixture(), 'review')
    github.pulls.push({ number: 2, head: 'inka/iwata-2', base: 'main', title: 'review: iwata', state: 'open' })
    const depth = github.depthOf('inka/iwata-2')
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: added to the pull request open, no second one, `inka/iwata` not made.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata-2', pull: { number: 2, opened: false } })
    expect(github.depthOf('inka/iwata-2')).toBe(depth + 1)
    expect(github.refs.has('inka/iwata')).toBe(false)
    expect(github.pulls).toHaveLength(2)
  })

  test('a defeater already sent, which the browser could not forget, is sent again without a second commit', async () => {
    // Arrange: a raise held on a pull request's branch; the storage fails once the commit is made.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const inner = memoryStore()
    let failing = false
    const store: Store = {
      ...inner,
      put: (name, value) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.put(name, value)),
      delete: (name) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.delete(name)),
    }
    const { source } = await openAsIwata(github, '/owner/repo/pull/1', store)
    const shown = await page()
    await judge(shown, judgeable(shown), RAISE)
    github.onRequest = () => {
      if (github.asked.at(-1)?.url.endsWith('/graphql') === true) failing = true
    }
    const first = await source.send()
    expect(first.outcome).toBe('sent')
    const depth = github.depthOf('feature')

    // Act: the storage answers again; read again, as the page does after a sending, and send.
    failing = false
    await page()
    const again = await source.send()

    // Assert: the reading found the work on GitHub and forgot it; nothing is sent twice.
    expect(again).toEqual({ outcome: 'failed', message: 'nothing is held' })
    expect(github.depthOf('feature')).toBe(depth)
  })

  test('commits nothing when the branch moves between the reading and the update', async () => {
    // Arrange: a pull request's branch, which GitHub moves just before the update arrives.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    const request = github.request
    const racing: typeof request = async (url, init) => {
      if (String(url).endsWith('/graphql')) github.commitFiles('feature', fixture(), 'racing')
      return request(url, init)
    }
    Object.defineProperty(source, 'request', { value: racing })
    const tip = () => github.refs.get('feature')

    // Act
    const sent = await source.send()

    // Assert: refused as not a fast forward; the branch is at the other commit.
    expect(sent).toEqual({ outcome: 'moved' })
    expect(github.commits.get(tip() as string)?.message).toBe('racing')
  })

  test('the default branch takes no commit directly, even when a pull request is open from it', async () => {
    // Arrange: `main`, the default branch, heads a pull request into `release`.
    const github = repositoryWithMain()
    github.commitFiles('release', fixture(), 'release')
    github.pulls.push({ number: 1, head: 'main', base: 'release', title: 'release', state: 'open' })
    const mainTip = github.refs.get('main')
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: onto the reviewer's branch and its pull request into `main`; `main` is where it was.
    const branch = reviewBranch('iwata')
    expect(sent).toMatchObject({ outcome: 'sent', branch, pull: { opened: true } })
    expect(github.refs.get('main')).toBe(mainTip)
    expect(github.pulls.at(-1)).toMatchObject({ head: branch, base: 'main', state: 'open' })
  })

  test('the reviewer’s open pull request is found also beyond the first page of pull requests', async () => {
    // Arrange: one page holds one pull request, and another one into `main` comes first.
    const github = repositoryWithMain()
    github.pageOf = 1
    github.commitFiles('other', fixture(), 'other')
    github.pulls.push({ number: 1, head: 'other', base: 'main', title: 'other', state: 'open' })
    github.pulls.push({ number: 2, head: 'inka/iwata', base: 'main', title: 'review: iwata', state: 'closed' })
    github.commitFiles('inka/iwata-2', fixture(), 'review')
    github.pulls.push({ number: 3, head: 'inka/iwata-2', base: 'main', title: 'review: iwata', state: 'open' })
    const depth = github.depthOf('inka/iwata-2')
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: added to the open one, no second pull request.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata-2', pull: { number: 3, opened: false } })
    expect(github.depthOf('inka/iwata-2')).toBe(depth + 1)
    expect(github.pulls).toHaveLength(3)
  })

  test('a sending publishes nothing when an item it sends was undone meanwhile', async () => {
    // Arrange: the item is taken out while the commit is being made, as another
    // tab would once a sending's mark ran out.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    const name = heldName('github.com/owner/repo/tree/feature', 'iwata')
    const depth = github.depthOf('feature')
    const request = github.request
    Object.defineProperty(source, 'request', {
      value: (async (url, init) => {
        if (init?.method === 'POST' && String(url).endsWith('/git/commits')) await store.delete(name)
        return request(url, init)
      }) satisfies typeof request,
    })

    // Act
    const sent = await source.send()

    // Assert: refused, and the branch has nothing new.
    expect(sent).toEqual({ outcome: 'failed', message: UNDONE_WHILE_SENDING })
    expect(github.depthOf('feature')).toBe(depth)
  })

  test('a sending renews its mark, so its items stay protected past the first mark', async () => {
    // Arrange: one item marked at 0.
    const store = memoryStore()
    const guard = { generation: 0, locking: <T>(_: string, run: () => Promise<T>) => run() }
    const name = 'held:renew'
    const item = { id: 'a' } as unknown as HeldItem
    await store.put(name, { base: 'base', items: [item] } satisfies HeldWork)
    await markSending(store, guard, name, 'me', 0)

    // Act: renewed just before the mark would run out; an undo tried after the first mark ended.
    await renewSending(store, guard, name, 'me', SENDING_FOR - 1)
    const refused = undo(store, guard, name, 'a', SENDING_FOR + 1)
    // An abandoned sending, never renewed again, lets the item go.
    const released = undo(store, guard, name, 'a', 2 * SENDING_FOR)

    // Assert
    await expect(refused).rejects.toThrow(BEING_SENT)
    await expect(released).resolves.toBeUndefined()
  })

  test('a token GitHub refuses as the branch is updated is renewed with the lock of the login released', async () => {
    // Arrange: the token the sending starts with is refused for writes of a
    // branch; renewing it keeps the new one under the lock of the login, as
    // the tokens of the browser are kept.
    const github = repositoryWithMain()
    const locking = serializingLock()
    let current = 'old'
    const made =
      (token: string): Requesting =>
      async (url, init) => {
        if (token === 'old' && String(url).includes('/git/refs')) {
          return new Response(JSON.stringify({ message: 'Bad credentials' }), { status: 401 })
        }
        return github.request(url, init)
      }
    const request: Requesting = Object.assign((url: string, init?: RequestInit) => made(current)(url, init), {
      bind: async (refused?: string) => {
        if (refused !== undefined && refused === current) {
          await locking(IDENTITY_LOCK, async () => {
            current = 'new'
          })
        }
        return { request: made(current), token: current }
      },
    })
    const { source } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request, locking)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act: a renewal under the lock the update is made under would never end.
    const sent = await source.send()

    // Assert
    expect(current).toBe('new')
    expect(sent).toMatchObject({ outcome: 'sent', branch: reviewBranch('iwata'), pull: { number: 1, opened: true } })
  })

  test('an update of the branch GitHub made but whose answer was lost is taken as sent', async () => {
    // Arrange
    const github = repositoryWithMain()
    const request: Requesting = async (url, init) => {
      const answer = await github.request(url, init)
      if (init?.method === 'POST' && String(url).endsWith('/git/refs')) throw new TypeError('Failed to fetch')
      return answer
    }
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: the branch holds the commit, its pull request is opened, and the work is forgotten.
    const branch = reviewBranch('iwata')
    expect(sent).toMatchObject({ outcome: 'sent', branch, commit: github.refs.get(branch), pull: { opened: true } })
    expect(await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata'))).toBeUndefined()
  })

  test('an update of the branch GitHub never answers is given up after the deadline, and found not made', async () => {
    // Arrange
    const github = repositoryWithMain()
    const request: Requesting = (url, init) =>
      init?.method === 'POST' && String(url).endsWith('/git/refs')
        ? new Promise<Response>(() => {})
        : github.request(url, init)
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request)
    source.lockedWithin = 50
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    const name = heldName('github.com/owner/repo/tree/main', 'iwata')

    // Act
    const sent = await source.send()

    // Assert: not sent, said so after reading the branch again, and the work can be undone.
    expect(sent).toMatchObject({ outcome: 'failed', message: expect.stringContaining('does not hold the commit') })
    expect(sent).not.toHaveProperty('uncertain')
    expect(github.refs.has(reviewBranch('iwata'))).toBe(false)
    const id = (await heldIn(store, name))?.items[0]?.id as string
    expect(await source.undo(id)).toBeNull()
  })

  test('an update of the branch whose outcome cannot be found out is said so, and its work stays marked', async () => {
    // Arrange: the update is not answered, and the branch cannot be read afterwards.
    const github = repositoryWithMain()
    let unanswered = false
    const request: Requesting = async (url, init) => {
      if (unanswered) throw new TypeError('Failed to fetch')
      if (init?.method === 'POST' && String(url).endsWith('/git/refs')) {
        unanswered = true
        throw new TypeError('Failed to fetch')
      }
      return github.request(url, init)
    }
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    const name = heldName('github.com/owner/repo/tree/main', 'iwata')

    // Act
    const sent = await source.send()

    // Assert: not said to be unsent, and not undoable while the mark lasts.
    expect(sent).toMatchObject({ outcome: 'failed', uncertain: true })
    const id = (await heldIn(store, name))?.items[0]?.id as string
    expect(await source.undo(id)).toContain(BEING_SENT)
  })

  test('the pull request is not opened once the login the sending began under has ended', async () => {
    // Arrange: a logout comes right after the reviewer's branch is made.
    const github = repositoryWithMain()
    const store = memoryStore()
    const request: Requesting = async (url, init) => {
      const answer = await github.request(url, init)
      if (init?.method === 'POST' && String(url).endsWith('/git/refs')) await store.put(NAMES.generation, 1)
      return answer
    }
    const { source } = await openAsIwata(github, '/owner/repo/tree/main', store, request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: the commit is on the reviewer's branch, and no pull request was opened.
    expect(sent).toMatchObject({ outcome: 'unopened', message: expect.stringContaining('logged out') })
    expect(github.refs.has(reviewBranch('iwata'))).toBe(true)
    expect(github.pulls).toEqual([])
  })

  test('a sending ends only its own mark: the mark of a sending that took over stays', async () => {
    // Arrange: an old sending's mark ran out and a new sending marked the items.
    const store = memoryStore()
    const guard = { generation: 0, locking: <T>(_: string, run: () => Promise<T>) => run() }
    const name = 'held:owners'
    const items = [{ id: 'a' }, { id: 'b' }] as unknown as HeldItem[]
    await store.put(name, { base: 'base', items } satisfies HeldWork)
    await markSending(store, guard, name, 'old', 0)
    await markSending(store, guard, name, 'new', SENDING_FOR + 1)

    // Act: the old sending fails, then forgets what it sent.
    await unmarkSending(store, guard, name, 'old')
    const afterUnmark = undo(store, guard, name, 'a', SENDING_FOR + 2)
    await forgetSent(store, guard, name, ['a'], 'old')
    const afterForget = undo(store, guard, name, 'b', SENDING_FOR + 2)

    // Assert
    await expect(afterUnmark).rejects.toThrow(BEING_SENT)
    await expect(afterForget).rejects.toThrow(BEING_SENT)
    expect((await heldIn(store, name))?.sending?.by).toBe('new')
  })

  test('a default branch that holds a reviewer’s name is never committed to as the reviewer’s branch', async () => {
    // Arrange: the default branch is named as iwata's branch for `feature`, and a pull request is open from it into `feature`.
    const github = new Repository('owner', 'repo', reviewBranch('iwata', 'feature'))
    github.commitFiles(reviewBranch('iwata', 'feature'), fixture())
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: reviewBranch('iwata', 'feature'), base: 'feature', title: 'x', state: 'open' })
    const tipOfDefault = github.refs.get(reviewBranch('iwata', 'feature'))
    const { source } = await openAsIwata(github, '/owner/repo/tree/feature')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: the default branch is left alone; the next name is taken.
    expect(github.refs.get(reviewBranch('iwata', 'feature'))).toBe(tipOfDefault)
    expect(sent).toMatchObject({ outcome: 'sent', branch: reviewBranch('iwata', 'feature', 2), pull: { opened: true } })
  })

  test('work on GitHub whose pull request was not opened, and that the browser could not forget, is not sent again after a reload', async () => {
    // Arrange: the pull request cannot be opened, and the storage fails once the branch is being made.
    const github = repositoryWithMain()
    github.refusePulls = true
    const inner = memoryStore()
    let failing = false
    const store: Store = {
      ...inner,
      put: (name, value) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.put(name, value)),
      delete: (name) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.delete(name)),
    }
    const first = await openAsIwata(github, '/owner/repo/tree/main', store)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    github.onRequest = () => {
      const last = github.asked.at(-1)
      if (last?.method === 'POST' && last.url.endsWith('/refs')) failing = true
    }
    const sent = await first.source.send()
    expect(sent).toMatchObject({ outcome: 'unopened', branch: reviewBranch('iwata') })
    expect((sent as { message: string }).message).toContain('could not forget')
    github.onRequest = () => {}
    forgetProject()

    // Act: the page is loaded again, its storage still failing, and the work sent again.
    const reloaded = await openAsIwata(github, '/owner/repo/tree/main', store)
    await page()
    const again = await reloaded.source.send()

    // Assert: nothing sent onto another reviewer's branch.
    expect(again.outcome).toBe('failed')
    expect(github.refs.has(reviewBranch('iwata', undefined, 2))).toBe(false)

    // And once the storage answers and the first sending's mark ran out, a reading finds the work on GitHub and forgets it.
    failing = false
    forgetProject()
    const later = await openAsIwata(github, '/owner/repo/tree/main', store)
    later.source.clock = () => Date.now() + SENDING_FOR + 1
    await page()
    expect(await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata'))).toBeUndefined()
    expect(github.refs.has(reviewBranch('iwata', undefined, 2))).toBe(false)
  })

  test('work an earlier sending may have published cannot be undone until GitHub says where it is', async () => {
    // Arrange: the storage fails as the branch is moved, so the work stays held, kept as possibly published.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const inner = memoryStore()
    let failing = false
    const store: Store = {
      ...inner,
      put: (name, value) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.put(name, value)),
      delete: (name) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.delete(name)),
    }
    const { source } = await openAsIwata(github, '/owner/repo/pull/1', store)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    github.onRequest = () => {
      if (github.asked.at(-1)?.url.endsWith('/graphql') === true) failing = true
    }
    await source.send()
    failing = false
    const id = (await heldIn(store, heldName('github.com/owner/repo/tree/feature', 'iwata')))?.items[0]?.id as string

    // Act: once the sending's own mark ran out.
    source.clock = () => Date.now() + SENDING_FOR + 1
    const undone = await source.undo(id)

    // Assert
    expect(undone).toContain(MAY_BE_SENT)
  })

  test('a sending whose mark the storage refuses sends nothing', async () => {
    // Arrange
    const github = repositoryWithMain()
    const inner = memoryStore()
    let failing = false
    const store: Store = {
      ...inner,
      put: (name, value) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.put(name, value)),
    }
    const { source } = await openAsIwata(github, '/owner/repo/tree/main', store)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    failing = true

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'failed', message: expect.stringContaining('the storage aborted') })
    expect(github.asked.some((asked) => asked.method === 'POST')).toBe(false)
  })

  test('nothing is staged once the login the sending began under has ended', async () => {
    // Arrange: a logout, and another login, come as the sending starts.
    const github = repositoryWithMain()
    const store = memoryStore()
    const request: Requesting = async (url, init) => {
      const answer = await github.request(url, init)
      if ((init?.method ?? 'GET') === 'GET' && String(url).endsWith('/repos/owner/repo')) {
        await store.put(NAMES.generation, 1)
      }
      return answer
    }
    const { source } = await openAsIwata(github, '/owner/repo/tree/main', store, request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: no blob, tree or commit made with the next login's token.
    expect(sent.outcome).toBe('failed')
    expect(github.asked.some((asked) => asked.method === 'POST')).toBe(false)
  })

  test('a sending with nothing new to commit says so, and finds a branch moved meanwhile', async () => {
    // Arrange: the branch of a pull request already holds the held record lines.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    const held = (await heldIn(store, heldName('github.com/owner/repo/tree/feature', 'iwata'))) as HeldWork
    const files = github.filesOf('feature')
    for (const [path, lines] of Object.entries((held.items[0] as HeldItem).appends)) {
      const text = decoder.decode(files.get(path) ?? new Uint8Array())
      files.set(path, new TextEncoder().encode(`${text}${lines.map((line) => `${line}\n`).join('')}`))
    }
    github.commitFiles('feature', files, 'the same lines')
    await page()
    let moved = false
    github.onRequest = () => {
      if (!moved && (github.asked.at(-1)?.url.includes('/blobs/') ?? false)) {
        moved = true
        github.commitFiles('feature', fixture(), 'racing')
      }
    }

    // Act
    const racing = await source.send()
    github.onRequest = () => {}
    github.commitFiles('feature', files, 'the same lines again')
    await page()
    const already = await source.send()

    // Assert
    expect(racing).toEqual({ outcome: 'moved' })
    expect(already).toMatchObject({ outcome: 'sent', branch: 'feature', already: true })
  })

  test('the branch read again after an unanswered update is given up after the deadline too', async () => {
    // Arrange: neither the update nor the reading afterwards is ever answered.
    const github = repositoryWithMain()
    let stalled = false
    const request: Requesting = (url, init) => {
      if (stalled) return new Promise<Response>(() => {})
      if (init?.method === 'POST' && String(url).endsWith('/refs')) {
        stalled = true
        return new Promise<Response>(() => {})
      }
      return github.request(url, init)
    }
    const { source } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request)
    source.lockedWithin = 50
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'failed', uncertain: true })
  })

  test('what is still held failing to be read after a sending does not say the work was not forgotten', async () => {
    // Arrange: reading the store fails just after the work sent was forgotten.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const inner = memoryStore()
    let forgotten = false
    const store: Store = {
      ...inner,
      get: (name) => (forgotten ? Promise.reject(new Error('the storage aborted')) : inner.get(name)),
      delete: async (name) => {
        await inner.delete(name)
        forgotten = true
      },
    }
    const { source } = await openAsIwata(github, '/owner/repo/pull/1', store)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', warning: expect.stringContaining('was forgotten') })
    expect(await inner.get(heldName('github.com/owner/repo/tree/feature', 'iwata'))).toBeUndefined()
  })

  test('a branch moved back to an earlier commit is not moved forward again: nothing is committed', async () => {
    // Arrange: a pull request's branch two commits deep, moved back to the first just before the update.
    const github = repositoryWithMain()
    const first = github.commitFiles('feature', fixture(), 'first')
    github.commitFiles('feature', fixture(), 'second')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const request: Requesting = async (url, init) => {
      if (String(url).endsWith('/graphql')) github.refs.set('feature', first)
      return github.request(url, init)
    }
    const { source } = await openAsIwata(github, '/owner/repo/pull/1', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: the move was made only from the tip read, so GitHub refused it; the branch stays where it was put.
    expect(sent).toEqual({ outcome: 'moved' })
    expect(github.refs.get('feature')).toBe(first)
  })

  test('an update whose answer was lost is taken as sent when the branch moved on past the commit since', async () => {
    // Arrange: GitHub moves the branch, its answer is lost, and someone adds a commit on top before it is read again.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const request: Requesting = async (url, init) => {
      const answer = await github.request(url, init)
      if (String(url).endsWith('/graphql')) {
        github.commitFiles('feature', github.filesOf('feature'), 'on top')
        throw new TypeError('Failed to fetch')
      }
      return answer
    }
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: the commit is under the new tip, and the work is forgotten.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature' })
    const tip = github.commits.get(github.refs.get('feature') as string)
    expect(tip?.message).toBe('on top')
    expect(tip?.parents).toEqual([(sent as { commit: string }).commit])
    expect(await heldIn(store, heldName('github.com/owner/repo/tree/feature', 'iwata'))).toBeUndefined()
  })

  test('a file the branch holds as executable keeps its mode; a new file is a plain one', async () => {
    // Arrange: every file of the pull request's branch executable.
    const github = repositoryWithMain()
    for (const path of fixture().keys()) github.executable.add(path)
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    await judge(await page(), judgeable(await page()), RAISE)

    // Act
    const sent = await source.send()

    // Assert
    expect(sent.outcome).toBe('sent')
    const tree = github.trees.get(github.commits.get(github.refs.get('feature') as string)?.tree as string) ?? []
    const written = github.asked
      .filter((asked) => asked.method === 'POST' && asked.url.endsWith('/git/trees'))
      .flatMap((asked) => (asked.body as { tree: { path: string }[] }).tree.map((entry) => entry.path))
    const modeOf = (path: string) => tree.find((entry) => entry.path === path)?.mode
    // The argument file, held as executable, is rewritten with the defeater and keeps its mode.
    expect(written).toContain('argument/mission.inka')
    expect(modeOf('argument/mission.inka')).toBe('100755')
    // A new file, the stored view, is a plain one.
    const view = written.find((path) => path.startsWith('records/views/') && !fixture().has(path))
    expect(view).toBeDefined()
    expect(modeOf(view as string)).toBe('100644')
    for (const path of written) expect(modeOf(path)).toBe(fixture().has(path) ? '100755' : '100644')
  })

  test('nothing more is staged once a logout comes while the commit is being made', async () => {
    // Arrange: a logout right after the first blob is made.
    const github = repositoryWithMain()
    const store = memoryStore()
    const request: Requesting = async (url, init) => {
      const answer = await github.request(url, init)
      if (init?.method === 'POST' && String(url).endsWith('/git/blobs')) await store.put(NAMES.generation, 1)
      return answer
    }
    const { source } = await openAsIwata(github, '/owner/repo/tree/main', store, request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    await judge(await page(), judgeable(await page()), RAISE)

    // Act
    const sent = await source.send()

    // Assert: one blob, and then nothing: no second blob, no tree, no commit, no branch.
    expect(sent.outcome).toBe('failed')
    const posts = github.asked.filter((asked) => asked.method === 'POST')
    expect(posts.map((asked) => asked.url.replace(/^.*\/repos\/owner\/repo/, ''))).toEqual(['/git/blobs'])
  })

  test('a source made for a login that another one replaced sends nothing, with neither login’s token', async () => {
    // Arrange: the work held as the login of generation 0; another login since.
    const github = repositoryWithMain()
    const store = memoryStore()
    await keepKeyOf(store, 3)
    const source = new BranchSource(
      openedBy('/owner/repo/tree/main') as never,
      () => Promise.resolve(core),
      github.request,
      () => {},
      () => Promise.resolve(core),
      { held: iwata(), store, key: () => keptKey(store), generation: 0 },
    )
    readFrom(source)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    await store.put(NAMES.generation, 1)

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'failed', message: expect.stringContaining('logged out') })
    expect(github.asked.some((asked) => asked.method !== 'GET')).toBe(false)
  })

  test('a GitHub that does not answer before the branch is moved gives the sending up, and its mark', async () => {
    // Arrange: the repository is never answered.
    const github = repositoryWithMain()
    const request: Requesting = (url, init) =>
      (init?.method ?? 'GET') === 'GET' && String(url).endsWith('/repos/owner/repo')
        ? new Promise<Response>(() => {})
        : github.request(url, init)
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request)
    source.lockedWithin = 50
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: failed, and the work is free to be undone or sent again.
    expect(sent).toMatchObject({ outcome: 'failed', message: expect.stringContaining('did not answer') })
    expect((await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata')))?.sending).toBeUndefined()
  })

  test('a pull request whose answer was lost is found, not opened twice', async () => {
    // Arrange
    const github = repositoryWithMain()
    const request: Requesting = async (url, init) => {
      const answer = await github.request(url, init)
      if (init?.method === 'POST' && String(url).endsWith('/pulls')) throw new TypeError('Failed to fetch')
      return answer
    }
    const { source } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: reviewBranch('iwata'), pull: { number: 1 } })
    expect(github.pulls).toHaveLength(1)
    expect(github.asked.filter((asked) => asked.method === 'POST' && asked.url.endsWith('/pulls'))).toHaveLength(1)
  })

  test('a pull request GitHub may have opened, which cannot be looked up, is said to be unconfirmed', async () => {
    // Arrange: the opening's answer lost, and the pull requests not listed.
    const github = repositoryWithMain()
    let opened = false
    const request: Requesting = async (url, init) => {
      if (opened && String(url).includes('/pulls?')) throw new TypeError('Failed to fetch')
      const answer = await github.request(url, init)
      if (init?.method === 'POST' && String(url).endsWith('/pulls')) {
        opened = true
        throw new TypeError('Failed to fetch')
      }
      return answer
    }
    const { source } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'unopened', branch: reviewBranch('iwata'), unconfirmed: true })
  })

  test('a reviewer’s branch replaced before its pull request opened is not reported as sent', async () => {
    // Arrange: someone replaces the new reviewer's branch with a commit of their own as the pull request opens.
    const github = repositoryWithMain()
    const request: Requesting = async (url, init) => {
      if (init?.method === 'POST' && String(url).endsWith('/pulls')) {
        const theirs = github.commitFiles('elsewhere', fixture(), 'theirs')
        github.refs.set(reviewBranch('iwata'), theirs)
      }
      return github.request(url, init)
    }
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: failed, naming the pull request; the work is still held.
    expect(sent).toMatchObject({ outcome: 'failed', message: expect.stringContaining('was replaced') })
    expect((await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata')))?.items).toHaveLength(1)
  })

  test('what an earlier sending may have published is kept while GitHub hides the repository', async () => {
    // Arrange: sent, the browser unable to forget it, and then the repository no longer readable.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const inner = memoryStore()
    let failing = false
    const store: Store = {
      ...inner,
      put: (name, value) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.put(name, value)),
      delete: (name) => (failing ? Promise.reject(new Error('the storage aborted')) : inner.delete(name)),
    }
    const { source } = await openAsIwata(github, '/owner/repo/pull/1', store)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    github.onRequest = () => {
      if (github.asked.at(-1)?.url.endsWith('/graphql') === true) failing = true
    }
    await source.send()
    failing = false
    github.onRequest = () => {}
    const name = heldName('github.com/owner/repo/tree/feature', 'iwata')
    const before = (await heldIn(inner, name))?.published
    github.hidden = true

    // Act
    const again = await source.send()

    // Assert: not settled as absent; nothing sent, and the record kept.
    expect(before).toBeDefined()
    expect(again).toMatchObject({ outcome: 'failed', message: expect.stringContaining(MAY_BE_SENT) })
    expect((await heldIn(inner, name))?.published).toEqual(before)
  })

  test('a reading made while this tab’s sending runs does not settle what that sending may publish', async () => {
    // Arrange: the page read again while the branch is being moved.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    let source: BranchSource | undefined
    let compared = 0
    const request: Requesting = async (url, init) => {
      if (String(url).includes('/compare/')) compared += 1
      if (String(url).endsWith('/graphql')) await source?.read()
      return github.request(url, init)
    }
    const opened = await openAsIwata(github, '/owner/repo/pull/1', memoryStore(), request)
    source = opened.source
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: the reading asked GitHub nothing of the sending's commit; the sending went through.
    expect(compared).toBe(0)
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature' })
  })

  test('a sending whose mark ran out publishes nothing, and does not replace what another sending may publish', async () => {
    // Arrange: an old sending's mark ran out, a new sending took the items, and keeps what it publishes.
    const store = memoryStore()
    const guard = { generation: 0, locking: <T>(_: string, run: () => Promise<T>) => run() }
    const name = 'held:lease'
    const items = [{ id: 'a' }] as unknown as HeldItem[]
    await store.put(name, { base: 'base', items } satisfies HeldWork)
    await markSending(store, guard, name, 'old', 0)
    const later = SENDING_FOR + 1
    let updates = 0
    const update = async () => {
      updates += 1
    }
    const what = { onto: 'inka/iwata', base: 'main', commit: 'c-old' }

    // Act: the old sending, its mark run out, before and after another took the items.
    const expired = publishingHeld(store, guard, name, ['a'], 'old', update, what, () => later)
    await markSending(store, guard, name, 'new', later)
    await publishingHeld(store, guard, name, ['a'], 'new', update, { ...what, commit: 'c-new' }, () => later)
    await renewSending(store, guard, name, 'old', later)
    const taken = publishingHeld(store, guard, name, ['a'], 'old', update, what, () => later)

    // Assert
    await expect(expired).rejects.toThrow(CLAIM_LOST)
    await expect(taken).rejects.toThrow(CLAIM_LOST)
    expect(updates).toBe(1)
    expect((await heldIn(store, name))?.published).toMatchObject({ commit: 'c-new', by: 'new' })
    expect((await heldIn(store, name))?.sending?.by).toBe('new')
  })

  test('a publication another sending kept is not replaced, and a mark that ran out is not renewed', async () => {
    // Arrange: a publication kept by a sending whose mark ran out; a new mark on the work.
    const store = memoryStore()
    const guard = { generation: 0, locking: <T>(_: string, run: () => Promise<T>) => run() }
    const name = 'held:foreign'
    const items = [{ id: 'a' }] as unknown as HeldItem[]
    const theirs = { onto: 'inka/iwata', base: 'main', commit: 'c-theirs', ids: ['a'], by: 'theirs' }
    await store.put(name, {
      base: 'base',
      items,
      sending: { ids: ['a'], until: 10, by: 'mine' },
      published: theirs,
    } satisfies HeldWork)

    // Act
    const replaced = publishingHeld(store, guard, name, ['a'], 'mine', async () => undefined, theirs, () => 5)
    await renewSending(store, guard, name, 'mine', 20)

    // Assert
    await expect(replaced).rejects.toThrow(OTHERS_PUBLICATION)
    expect((await heldIn(store, name))?.published).toEqual(theirs)
    expect((await heldIn(store, name))?.sending?.until).toBe(10)
  })

  test('a reviewer’s branch made without an answer, which GitHub then hides, is not taken as unsent', async () => {
    // Arrange: the branch is made, its answer lost, and the repository then no longer readable.
    const github = repositoryWithMain()
    const request: Requesting = async (url, init) => {
      if (init?.method === 'POST' && String(url).endsWith('/git/refs')) {
        await github.request(url, init)
        github.hidden = true
        throw new TypeError('Failed to fetch')
      }
      return github.request(url, init)
    }
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    const name = heldName('github.com/owner/repo/tree/main', 'iwata')

    // Act
    const sent = await source.send()

    // Assert: uncertain, and what it may have published is kept.
    expect(sent).toMatchObject({ outcome: 'failed', uncertain: true })
    expect((await heldIn(store, name))?.published?.onto).toBe(reviewBranch('iwata'))
  })

  test('a branch made the default branch while the commit is made takes no commit', async () => {
    // Arrange: a pull request from `feature`; `feature` becomes the default branch as the commit is made.
    const github = repositoryWithMain()
    const featureTip = github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const request: Requesting = async (url, init) => {
      if (init?.method === 'POST' && String(url).endsWith('/git/commits')) github.defaultBranch = 'feature'
      return github.request(url, init)
    }
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: nothing on `feature`; the work still held.
    expect(sent).toMatchObject({ outcome: 'failed', message: expect.stringContaining('is the default branch now') })
    expect(github.refs.get('feature')).toBe(featureTip)
    expect((await heldIn(store, heldName('github.com/owner/repo/tree/feature', 'iwata')))?.items).toHaveLength(1)
  })

  test('the branch of a pull request closed while the commit is made is not moved', async () => {
    // Arrange: pull request 1 from `feature`, closed as the commit is made.
    const github = repositoryWithMain()
    const featureTip = github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const request: Requesting = async (url, init) => {
      if (init?.method === 'POST' && String(url).endsWith('/git/commits')) {
        ;(github.pulls[0] as { state: string }).state = 'closed'
      }
      return github.request(url, init)
    }
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'failed', message: expect.stringContaining('was closed') })
    expect(github.refs.get('feature')).toBe(featureTip)
    expect((await heldIn(store, heldName('github.com/owner/repo/tree/feature', 'iwata')))?.items).toHaveLength(1)
  })

  test('a pull request closed right after its branch was moved is not reported as carrying the work', async () => {
    // Arrange: pull request 1 from `feature`, closed just after the branch is moved.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const request: Requesting = async (url, init) => {
      const answer = await github.request(url, init)
      if (String(url).endsWith('/graphql')) (github.pulls[0] as { state: string }).state = 'closed'
      return answer
    }
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: on `feature`, with GitHub's page for opening a pull request; no longer held.
    expect(sent).toMatchObject({
      outcome: 'unopened',
      branch: 'feature',
      base: 'main',
      compare: 'https://github.com/owner/repo/compare/main...feature?expand=1',
      message: expect.stringContaining('was closed'),
    })
    expect(await heldIn(store, heldName('github.com/owner/repo/tree/feature', 'iwata'))).toBeUndefined()
  })

  test('a reviewer’s branch GitHub refuses to update, unchanged, is not said to have moved', async () => {
    // Arrange: a first sending opened the reviewer's pull request; then the repository refuses updates of branches.
    const github = repositoryWithMain()
    const store = memoryStore()
    const first = await openAsIwata(github, '/owner/repo/tree/main', store)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)
    expect((await first.source.send()).outcome).toBe('sent')
    forgetProject()
    const second = await openAsIwata(github, '/owner/repo/tree/main', store)
    const later = await page()
    await judge(later, judgeable(later), { label: 'hold', comment: 'not yet: the margin is not shown' })
    const tip = github.refs.get(reviewBranch('iwata'))
    github.refuseRefs = true

    // Act
    const sent = await second.source.send()

    // Assert: GitHub's reason, the branch where it was, the work still held.
    expect(sent).toMatchObject({ outcome: 'failed', message: expect.stringContaining('Repository rule violations') })
    expect(github.refs.get(reviewBranch('iwata'))).toBe(tip)
    expect((await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata')))?.items).toHaveLength(1)
  })

  test('a reviewer’s branch replaced while its pull request could not be opened is not reported as unopened', async () => {
    // Arrange: opening the pull request is refused, and someone replaces the new branch meanwhile.
    const github = repositoryWithMain()
    github.refusePulls = true
    const request: Requesting = async (url, init) => {
      if (init?.method === 'POST' && String(url).endsWith('/pulls')) {
        github.refs.set(reviewBranch('iwata'), github.commitFiles('elsewhere', fixture(), 'theirs'))
      }
      return github.request(url, init)
    }
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main', memoryStore(), request)
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert: failed; the work is still held, sendable again.
    expect(sent).toMatchObject({ outcome: 'failed', message: expect.stringContaining('was replaced') })
    const work = await heldIn(store, heldName('github.com/owner/repo/tree/main', 'iwata'))
    expect(work?.items).toHaveLength(1)
    expect(work?.published).toBeUndefined()
  })

  test('a pull request whose repository GitHub spells otherwise takes the commit on its own branch', async () => {
    // Arrange: GitHub names the repository in capitals in the pull request.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    github.spelledAs = 'OWNER/REPO'
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), ACCEPT)

    // Act
    const sent = await source.send()

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature', pull: { number: 1, opened: false } })
  })

  test('what a sending may publish is settled with GitHub asked under the lock of the login', async () => {
    // Arrange: a publication kept, and no live mark on it.
    const store = memoryStore()
    let locked = false
    const guard = {
      generation: 0,
      locking: async <T>(_: string, run: () => Promise<T>) => {
        locked = true
        try {
          return await run()
        } finally {
          locked = false
        }
      },
    }
    const name = 'held:asked'
    const items = [{ id: 'a' }] as unknown as HeldItem[]
    const published = { onto: 'inka/iwata', base: 'main', commit: 'c', ids: ['a'], by: 'other' }
    await store.put(name, { base: 'base', items, published } satisfies HeldWork)
    let askedLocked: boolean | undefined

    // Act
    await settle(
      store,
      guard,
      name,
      published,
      async () => {
        askedLocked = locked
        return true
      },
      'reader',
    )

    // Assert: GitHub asked inside the lock; the work found there is forgotten.
    expect(askedLocked).toBe(true)
    expect(await heldIn(store, name)).toBeUndefined()
  })

  test('what a sending may publish is not settled while another sending holds its mark on the work', async () => {
    // Arrange: a publication kept, and a live mark of another sending.
    const store = memoryStore()
    const guard = { generation: 0, locking: <T>(_: string, run: () => Promise<T>) => run() }
    const name = 'held:settle'
    const items = [{ id: 'a' }] as unknown as HeldItem[]
    const published = { onto: 'inka/iwata', base: 'main', commit: 'c', ids: ['a'], by: 'other' }
    await store.put(name, {
      base: 'base',
      items,
      sending: { ids: ['a'], until: 100, by: 'other' },
      published,
    } satisfies HeldWork)

    // Act: a reading that found the commit absent settles while the mark holds, then after it ran out.
    await settle(store, guard, name, published, async () => false, 'reader', () => 50)
    const during = (await heldIn(store, name))?.published
    await settle(store, guard, name, published, async () => false, 'reader', () => 150)

    // Assert
    expect(during).toEqual(published)
    expect((await heldIn(store, name))?.published).toBeUndefined()
  })
})
