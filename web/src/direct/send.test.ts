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
import { openedBy } from './github'
import { heldIn, heldName } from './held'
import type { Held, Summary } from './identity'
import { keptKey } from './key'
import { reviewBranch } from './send'
import { memoryStore, NAMES, type Store } from './store'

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

/** The page opened at `path` of `github` by iwata, logged in. */
async function openAsIwata(github: Repository, path: string, store: Store = memoryStore()) {
  if ((await keptKey(store)) === undefined) await keepKeyOf(store, 3)
  const told: HeldState[] = []
  const source = new BranchSource(
    openedBy(path) as never,
    () => Promise.resolve(core),
    github.request,
    () => {},
    () => Promise.resolve(core),
    { held: iwata(), store, key: () => keptKey(store) },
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
    expect([...files.values()].some((bytes) => decoder.decode(bytes).includes('sent_from_the_browser'))).toBe(true)
    expect(await heldIn(store, heldName('github.com/owner/repo/feature', 'iwata'))).toBeUndefined()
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
      if (init?.method === 'PATCH') github.commitFiles('feature', fixture(), 'racing')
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
})
