// Sending the work held in the browser as one commit, against a repository on
// GitHub held in memory (`githubRepository.ts`), whose branches move only from
// the tip named, are made only where there is none, and whose pull requests
// are one for a head and a base, as GitHub's are.
//
// What is guaranteed of a sending, and named so below
// (docs/en/design/web-ui.md, "Sending the work held"):
// - S1: the commit is made on the tip read, and the branch moves only from it;
// - S2: a reviewer's branch is only made, never replaced nor taken up;
// - S3: a record line the branch already holds is not added again;
// - S4: the default branch is never chosen to commit onto;
// - S5: in one browser, nothing else changes work while it is being sent;
// - S6: work is forgotten only once its commit is on the branch.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { afterEach, beforeAll, describe, expect, test } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import type { DecisionData } from '../generated/DecisionData'
import type { DecisionResponse } from '../generated/DecisionResponse'
import type { NodeData } from '../generated/NodeData'
import type { Page } from '../generated/Page'
import type { Snapshot } from '../generated/Snapshot'
import { type Core, provideCore } from '../model/core'
import { computePage, decide, forgetProject, readFrom } from '../model/project'
import { type Asked, filesUnder, Repository } from '../test/githubRepository'
import { Locks } from '../test/locks'
import {
  BranchSource,
  HEAD_UNKNOWN,
  type HeldState,
  LOGIN_CHANGED_SEND,
  type Recording,
  SENDING_HOLD,
  SENDING_UNDO,
  type SentHeld,
} from './branchSource'
import { GITHUB_API, openedBy, type Requesting } from './github'
import { type HeldItem, heldIn, heldName, type HeldWork, type Trying } from './held'
import { accountOfSummary, type Held, type Summary } from './identity'
import type { KeptKey } from './key'
import { compareUrl, filesOf, reviewBranch, send } from './send'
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
const CERTIFICATE = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
const decoder = new TextDecoder()
const encoder = new TextEncoder()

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

/** Logs iwata in to `store`, as a login does: a new generation. */
async function logIn(store: Store): Promise<number> {
  const login: Login = {
    account: 'github:1001',
    tokens: { access: 'ghu_1', accessExpiresAt: 1, refresh: 'ghr_1', refreshExpiresAt: 2 },
    key: await keyOf(3),
    certificate: CERTIFICATE,
  }
  const { generation } = await store.session()
  return (await store.commit(generation, () => login, { advance: true })).generation
}

/** Logs out of `store`, as a logout does: a new generation, and everything cleared. */
async function logOutOf(store: Store): Promise<void> {
  const { generation } = await store.session()
  await store.commit(generation, () => null, { advance: true, clear: true })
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

/** A repository with `feature` beside `main`, and a pull request open from it. */
function repositoryWithPull(): Repository {
  const made = repositoryWithMain()
  made.commitFiles('feature', fixture(), 'feature')
  made.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
  return made
}

interface Page1 {
  source: BranchSource
  store: Store
  told: HeldState[]
  /** How many times the page was told the login is no longer the one it shows. */
  changes: () => number
  /** How many tokens were taken for sendings. */
  tokens: () => number
}

/** The page opened at `path` of `github` by iwata, logged in. */
async function openAsIwata(
  github: Repository,
  path: string,
  store: Store = memoryStore(),
  more: { request?: Requesting; trying?: Trying; through?: Store } = {},
): Promise<Page1> {
  if ((await store.session()).login === null) await logIn(store)
  const told: HeldState[] = []
  let changes = 0
  let tokens = 0
  const request = more.request ?? github.request
  const recording: Recording = {
    held: iwata(),
    session: new SessionAt(more.through ?? store, (await store.session()).generation),
    changed: () => {
      changes += 1
    },
    bound: async () => {
      tokens += 1
      return request
    },
    ...(more.trying === undefined ? {} : { trying: more.trying }),
  }
  const source = new BranchSource(
    openedBy(path) as never,
    () => Promise.resolve(core),
    request,
    () => {},
    () => Promise.resolve(core),
    recording,
    (state) => {
      told.push(state)
      listed.set(source, (state.work?.items ?? []).map((item) => item.id))
    },
  )
  readFrom(source)
  return { source, store, told, changes: () => changes, tokens: () => tokens }
}

/** By page, the held items it was last told of: what it lists. */
const listed = new WeakMap<BranchSource, string[]>()

/** Sends from the page of `source` what that page lists, as its button does. */
function sendShown(source: BranchSource): Promise<SentHeld> {
  return source.send(listed.get(source) ?? [])
}

async function page(): Promise<Snapshot> {
  const computed: Page = await computePage(undefined)
  if (computed.kind !== 'argument') throw new Error(`the page was rejected: ${JSON.stringify(computed)}`)
  return computed
}

function judgeable(shown: Snapshot, except: string[] = []): NodeData {
  const node = shown.nodes.find(
    (candidate) =>
      candidate.review !== null &&
      candidate.view_hash !== null &&
      candidate.side !== null &&
      !except.includes(candidate.id),
  )
  if (node === undefined) throw new Error('no node to judge')
  return node
}

function judging(shown: Snapshot, node: NodeData, decision: DecisionData): Promise<DecisionResponse> {
  return decide(
    { approver: 'iwata', display_name: null, token: '', certificate: CERTIFICATE },
    { target: node.id, view_hash: node.view_hash, ...(node.side === null ? {} : { side: node.side }), decision },
    shown,
  )
}

async function judge(shown: Snapshot, node: NodeData, decision: DecisionData): Promise<void> {
  expect((await judging(shown, node, decision)).outcome).toBe('recorded')
}

/** Holds one acceptance on the page now shown, and returns the node accepted. */
async function acceptOne(): Promise<NodeData> {
  const shown = await page()
  const node = judgeable(shown)
  await judge(shown, node, ACCEPT)
  return node
}

const ACCEPT: DecisionData = { label: 'accept', comment: null }
const HOLD: DecisionData = { label: 'hold', comment: 'not yet: the margin is not shown' }
const RAISE: DecisionData = {
  label: 'raise',
  id: 'sent_from_the_browser',
  description: 'A defeater written in the browser',
  until: null,
  from_hold: null,
}

/** The names iwata's work is held under, by the account of the certificate. */
const nameOf = (branch: string) => heldName(`github.com/owner/repo/tree/${branch}`, accountOfSummary(iwata().summary))
const MAIN = () => nameOf('main')
const FEATURE = () => nameOf('feature')

const writes = (github: Repository) => github.asked.filter((asked) => asked.method !== 'GET')
const isMove = (asked: Asked) => asked.url === `${GITHUB_API}/graphql`
const isMake = (asked: Asked) => asked.method === 'POST' && asked.url.endsWith('/git/refs')
const isPull = (asked: Asked) => asked.method === 'POST' && asked.url.endsWith('/pulls')
const recordsOn = (github: Repository, branch: string) =>
  decoder
    .decode(github.filesOf(branch).get('records/iwata.jsonl') ?? new Uint8Array())
    .split('\n')
    .filter((line) => line !== '')

describe('sending what is held', () => {
  test('from a pull request’s branch adds exactly one commit to it, with the records, views and a defeater', async () => {
    // Arrange: a pull request from `feature`, an acceptance and a defeater raised held on it.
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    const again = await page()
    await judge(again, judgeable(again), RAISE)
    const depth = github.depthOf('feature')

    // Act
    const sent = await sendShown(source)

    // Assert: one commit, holding the signed records, a stored view and the defeater; nothing held any more.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature', items: 2, pull: { number: 1, opened: false } })
    expect(github.depthOf('feature')).toBe(depth + 1)
    const files = github.filesOf('feature')
    const records = decoder.decode(files.get('records/iwata.jsonl'))
    expect(records.split('\n').filter((line) => line !== '').length).toBeGreaterThanOrEqual(2)
    expect(records).not.toContain('"sig":"-"')
    expect([...files.keys()].some((path) => path.startsWith('records/views/') && !fixture().has(path))).toBe(true)
    expect(decoder.decode(files.get('argument/mission.inka'))).toContain('sent_from_the_browser')
    expect(decoder.decode(fixture().get('argument/mission.inka'))).not.toContain('sent_from_the_browser')
    expect(await heldIn(store, FEATURE())).toBeUndefined()
    expect(github.pulls).toHaveLength(1)
  })

  test('from `main` makes the reviewer’s branch and a pull request, and leaves `main` alone', async () => {
    // Arrange
    const github = repositoryWithMain()
    const mainTip = github.refs.get('main')
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    const branch = reviewBranch('iwata')
    expect(sent).toMatchObject({ outcome: 'sent', branch, pull: { number: 1, opened: true } })
    expect(github.refs.get('main')).toBe(mainTip)
    expect(github.commits.get(github.refs.get(branch) as string)?.parents).toEqual([mainTip])
    expect(github.pulls).toEqual([{ number: 1, head: branch, base: 'main', title: 'review: iwata', state: 'open' }])
    expect(recordsOn(github, branch).join('\n')).toContain('"accept"')
  })

  test('a second sending from `main` adds a commit to the reviewer’s open pull request', async () => {
    // Arrange: one sending made, then another judgement held from `main`.
    const github = repositoryWithMain()
    const store = memoryStore()
    const first = await openAsIwata(github, '/owner/repo/tree/main', store)
    await acceptOne()
    await sendShown(first.source)
    forgetProject()
    const second = await openAsIwata(github, '/owner/repo/tree/main', store)
    const later = await page()
    await judge(later, judgeable(later), HOLD)
    const branch = reviewBranch('iwata')
    const depth = github.depthOf(branch)

    // Act
    const sent = await sendShown(second.source)

    // Assert: the same pull request, one more commit on its branch, with both records.
    expect(sent).toMatchObject({ outcome: 'sent', branch, pull: { number: 1, opened: false } })
    expect(github.pulls).toHaveLength(1)
    expect(github.depthOf(branch)).toBe(depth + 1)
    const records = recordsOn(github, branch).join('\n')
    expect(records).toContain('"accept"')
    expect(records).toContain('"hold"')
  })

  test('after the branch moved commits nothing, and reading again names the affected judgement', async () => {
    // Arrange: a judgement held on `feature`, then the judged node edited on the branch by someone else.
    const github = repositoryWithMain()
    github.commitFiles('feature', fixture(), 'feature')
    const { source, store, told } = await openAsIwata(github, '/owner/repo/tree/feature')
    const node = await acceptOne()
    const files = github.filesOf('feature')
    const path = `argument/${node.file.split('/').at(-1) as string}`
    const text = decoder.decode(files.get(path))
    files.set(path, encoder.encode(text.replace(node.local.description, `${node.local.description} Edited.`)))
    const moved = github.commitFiles('feature', files, 'edit')
    const before = writes(github).length

    // Act
    const sent = await sendShown(source)
    await page()

    // Assert: nothing written, the branch where the other commit put it, the judgement named and still held.
    expect(sent).toEqual({ outcome: 'moved' })
    expect(writes(github).length).toBe(before)
    expect(github.refs.get('feature')).toBe(moved)
    expect((told.at(-1) as HeldState).affected.map((item) => item.target)).toEqual([node.id])
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })

  test('a branch no pull request is open from is not committed to: the reviewer’s branch and pull request into it are', async () => {
    // Arrange: `feature`, with no pull request, opened as a branch.
    const github = repositoryWithMain()
    const featureTip = github.commitFiles('feature', fixture(), 'feature')
    const { source } = await openAsIwata(github, '/owner/repo/tree/feature')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert: `feature` left alone; a branch of the reviewer's made from it, with a pull request into it.
    const branch = reviewBranch('iwata', 'feature')
    expect(branch).toBe('inka/iwata--on--feature')
    expect(sent).toMatchObject({ outcome: 'sent', branch, pull: { number: 1, opened: true } })
    expect(github.refs.get('feature')).toBe(featureTip)
    expect(github.commits.get(github.refs.get(branch) as string)?.parents).toEqual([featureTip])
    expect(github.pulls).toEqual([{ number: 1, head: branch, base: 'feature', title: 'review: iwata', state: 'open' }])
  })

  test('a branch opened as a branch takes the commit itself when a pull request is open from it', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source } = await openAsIwata(github, '/owner/repo/tree/feature')
    await acceptOne()
    const depth = github.depthOf('feature')

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature', pull: { number: 1, opened: false } })
    expect(github.depthOf('feature')).toBe(depth + 1)
  })

  test('the branch of a pull request since closed is not committed to: the reviewer’s branch for it is', async () => {
    // Arrange: the page opened as the pull request, which was closed since.
    const github = repositoryWithPull()
    ;(github.pulls[0] as { state: string }).state = 'closed'
    const featureTip = github.refs.get('feature')
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata--on--feature', pull: { opened: true } })
    expect(github.refs.get('feature')).toBe(featureTip)
  })

  test('with nothing held sends nothing', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await page()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toEqual({ outcome: 'failed', message: 'nothing is held' })
    expect(writes(github)).toHaveLength(0)
  })

  test('takes one token for the whole sending', async () => {
    // Arrange
    const github = repositoryWithMain()
    const opened = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()

    // Act
    await sendShown(opened.source)

    // Assert
    expect(opened.tokens()).toBe(1)
  })
})

describe('S1: the commit is made on the tip read, and the branch moves only from it', () => {
  test('a branch that advanced while the commit was made is not moved, and nothing is forgotten', async () => {
    // Arrange: someone pushes to `feature` after the sending looked at it, before it moves it.
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    let theirs: string | undefined
    github.onRequest = () => {
      const last = github.asked.at(-1) as Asked
      if (isMove(last) && theirs === undefined) theirs = github.commitFiles('feature', github.filesOf('feature'), 'theirs')
    }

    // Act
    const sent = await sendShown(source)

    // Assert: their commit is the tip, ours is on no branch, the work is held.
    expect(sent).toEqual({ outcome: 'moved' })
    expect(github.refs.get('feature')).toBe(theirs)
    expect(recordsOn(github, 'feature').join('\n')).not.toContain('"accept"')
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })

  test('a branch moved back to an earlier commit is not moved forward again', async () => {
    // Arrange: `feature` is rewound to the commit before the one read, which
    // the commit made still descends from.
    const github = repositoryWithMain()
    const earlier = github.commitFiles('feature', fixture(), 'earlier')
    github.commitFiles('feature', fixture(), 'read')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.onRequest = () => {
      if (isMove(github.asked.at(-1) as Asked)) github.refs.set('feature', earlier)
    }

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toEqual({ outcome: 'moved' })
    expect(github.refs.get('feature')).toBe(earlier)
  })

  test('the commit’s only parent is the tip read', async () => {
    // Arrange
    const github = repositoryWithPull()
    const tip = github.refs.get('feature')
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent.outcome).toBe('sent')
    expect(github.commits.get(github.refs.get('feature') as string)?.parents).toEqual([tip])
  })

  test('a reviewer’s branch made while the branch read advanced still rests on the tip read', async () => {
    // Arrange: `main` advances once the sending has asked where it is, as it looks for the reviewer's branch.
    const github = repositoryWithMain()
    const read = github.refs.get('main')
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()
    let theirs: string | undefined
    github.onRequest = () => {
      const last = github.asked.at(-1) as Asked
      if (theirs === undefined && last.url.endsWith(`/git/ref/heads/${encodeURIComponent('inka/iwata')}`)) {
        theirs = github.commitFiles('main', github.filesOf('main'), 'theirs')
      }
    }

    // Act
    const sent = await sendShown(source)

    // Assert: what was judged is committed on what was read, not on what came since.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata' })
    expect(theirs).toBeDefined()
    expect(github.commits.get(github.refs.get('inka/iwata') as string)?.parents).toEqual([read])
  })

  test('a move GitHub refuses by a rule is said as refused, with its reason, not as a branch that moved', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.refuseRefs = true

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toEqual({
      outcome: 'failed',
      message: 'GitHub refused to update feature: Repository rule violations found',
    })
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })
})

describe('S2: a reviewer’s branch is only made, never replaced nor taken up', () => {
  test('a name held by a branch without an open pull request is passed over, and that branch left as it is', async () => {
    // Arrange: `inka/iwata` is there, made by someone else, with no pull request.
    const github = repositoryWithMain()
    const theirs = github.commitFiles('inka/iwata', fixture(), 'theirs')
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata--2', pull: { opened: true } })
    expect(github.refs.get('inka/iwata')).toBe(theirs)
    expect(github.pulls.map((pull) => pull.head)).toEqual(['inka/iwata--2'])
  })

  test('a name taken while the commit was made is not written over: nothing is sent, and sending again takes the next', async () => {
    // Arrange: another device makes `inka/iwata` just before this sending does.
    const github = repositoryWithMain()
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()
    let theirs: string | undefined
    github.onRequest = () => {
      if (isMake(github.asked.at(-1) as Asked) && theirs === undefined) {
        theirs = github.commitFiles('inka/iwata', fixture(), 'theirs')
      }
    }

    // Act
    const sent = await sendShown(source)
    const again = await sendShown(source)

    // Assert
    expect(sent).toEqual({
      outcome: 'failed',
      message: "the reviewer's branch inka/iwata was made or moved by another sending meanwhile; send again",
    })
    expect(github.refs.get('inka/iwata')).toBe(theirs)
    expect(again).toMatchObject({ outcome: 'sent', branch: 'inka/iwata--2' })
    expect(await heldIn(store, MAIN())).toBeUndefined()
  })

  test('a reviewer’s branch another device added to meanwhile is not moved: nothing is sent', async () => {
    // Arrange: the reviewer's pull request is open; another device adds a commit to its branch mid-sending.
    const github = repositoryWithMain()
    const store = memoryStore()
    const first = await openAsIwata(github, '/owner/repo/tree/main', store)
    await acceptOne()
    await sendShown(first.source)
    forgetProject()
    const second = await openAsIwata(github, '/owner/repo/tree/main', store)
    const later = await page()
    await judge(later, judgeable(later), HOLD)
    let theirs: string | undefined
    github.onRequest = () => {
      if (isMove(github.asked.at(-1) as Asked) && theirs === undefined) {
        theirs = github.commitFiles('inka/iwata', github.filesOf('inka/iwata'), 'theirs')
      }
    }

    // Act
    const sent = await sendShown(second.source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'failed' })
    expect(github.refs.get('inka/iwata')).toBe(theirs)
    expect((await heldIn(store, MAIN()))?.items).toHaveLength(1)
  })

  test('no request of a sending forces a branch or deletes one', async () => {
    // Arrange
    const github = repositoryWithMain()
    github.commitFiles('inka/iwata', fixture(), 'theirs')
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()

    // Act
    await sendShown(source)

    // Assert
    for (const asked of writes(github)) {
      expect(asked.method).toBe('POST')
      expect(JSON.stringify(asked.body)).not.toContain('"force":true')
    }
  })

  test('two branches read never share a reviewer’s branch, and the name spells the reviewer and the branch back', () => {
    // Assert
    expect(reviewBranch('iwata', 'feature/x')).toBe('inka/iwata--on--feature_2Fx')
    expect(reviewBranch('iwata', 'feature-x')).toBe('inka/iwata--on--feature-x')
    expect(reviewBranch('a-on-b')).toBe('inka/a-on-b')
    expect(reviewBranch('a--on--b')).toBe('inka/a_2D_2Don_2D_2Db')
    expect(reviewBranch('iwata', 'feature', 3)).toBe('inka/iwata--on--feature--3')
    expect(reviewBranch('iwata', undefined, 2)).toBe('inka/iwata--2')
    expect(reviewBranch('iwata--2')).toBe('inka/iwata_2D_2D2')
    expect(reviewBranch('iwata-')).toBe('inka/iwata_2D')
    expect(reviewBranch('-iwata')).toBe('inka/_2Diwata')
    expect(reviewBranch('iwata_2D')).toBe('inka/iwata_5F2D')
    expect(reviewBranch('iwata', 'feature/-x')).toBe('inka/iwata--on--feature_2F-x')
    expect(reviewBranch('iwata', '日')).toBe('inka/iwata--on--_E6_97_A5')
  })

  test('an account’s name with a hyphen is in the branch’s name as it is, and the name holds nothing a URL spells otherwise', () => {
    // Arrange
    const names = [
      reviewBranch('shunsuke-shimomura'),
      reviewBranch('shunsuke-shimomura', undefined, 2),
      reviewBranch('shunsuke-shimomura', 'feat/日本語 x%y', 2),
    ]

    // Assert
    expect(names[0]).toBe('inka/shunsuke-shimomura')
    expect(names[1]).toBe('inka/shunsuke-shimomura--2')
    for (const name of names) {
      expect(name).toMatch(/^inka\/[A-Za-z0-9_-]+$/)
      expect(decodeURIComponent(name)).toBe(name)
      expect(name.split('/').map(encodeURIComponent).join('/')).toBe(name)
    }
  })
})

describe('S3: a record line the branch already holds is not added again', () => {
  test('work sent again, because the browser kept it, makes no commit', async () => {
    // Arrange: the sending reached GitHub but the browser did not forget the work.
    const github = repositoryWithPull()
    const store = memoryStore()
    const { source } = await openAsIwata(github, '/owner/repo/pull/1', store)
    await acceptOne()
    const again = await page()
    await judge(again, judgeable(again), RAISE)
    const work = (await heldIn(store, FEATURE())) as HeldWork
    const first = await sendShown(source)
    await store.keep<HeldWork>((await store.session()).generation, FEATURE(), () => work)
    forgetProject()
    const reopened = await openAsIwata(github, '/owner/repo/pull/1', store)
    await page()
    const depth = github.depthOf('feature')
    const lines = recordsOn(github, 'feature')
    const before = writes(github).length

    // Act
    const second = await sendShown(reopened.source)

    // Assert: nothing written, nothing twice, and now forgotten.
    expect(first.outcome).toBe('sent')
    expect(second).toMatchObject({ outcome: 'already', branch: 'feature', pull: { number: 1 } })
    expect(writes(github).length).toBe(before)
    expect(github.depthOf('feature')).toBe(depth)
    expect(recordsOn(github, 'feature')).toEqual(lines)
    expect(await heldIn(store, FEATURE())).toBeUndefined()
  })

  test('of lines partly there, only those not there are appended, each once', async () => {
    // Arrange
    const before = new Map([['records/iwata.jsonl', encoder.encode('one\ntwo\n')]])
    const item = (lines: string[]): HeldItem => ({
      id: lines.join(),
      made: '',
      what: 'decision',
      target: null,
      viewHash: null,
      side: null,
      label: 'accept',
      appends: { 'records/iwata.jsonl': lines },
      files: {},
      basis: {},
    })

    // Act
    const after = await filesOf(before, [item(['two', 'three']), item(['three', 'four', 'one'])], 'feature')

    // Assert
    expect(decoder.decode(after.get('records/iwata.jsonl'))).toBe('one\ntwo\nthree\nfour\n')
  })

  test('a file held whole that the branch changed since it was judged is not written over', async () => {
    // Arrange: a defeater raised on `feature`, whose argument file someone edits on the branch meanwhile.
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), RAISE)
    const { read } = { read: source.lastRead() }
    const files = github.filesOf('feature')
    files.set('argument/mission.inka', encoder.encode(`${decoder.decode(files.get('argument/mission.inka'))}\n`))
    // The sending is made on the reading the page shows, with the branch as it is now behind it.
    const edited = github.commitFiles('feature', files, 'edit')
    const work = (await heldIn(store, FEATURE())) as HeldWork

    // Act: as a sending whose reading is of the edited tip.
    const sent = await send(
      { ...(read as NonNullable<typeof read>), tip: { ...(read as NonNullable<typeof read>).tip, commit: edited } },
      work,
      'iwata',
      github.request,
    )

    // Assert
    expect(sent).toMatchObject({ outcome: 'failed' })
    expect((sent as { message: string }).message).toContain('`argument/mission.inka` was changed on feature')
    expect(github.refs.get('feature')).toBe(edited)
  })
})

describe('S4: the default branch is never chosen to commit onto', () => {
  test('the default branch read takes nothing, even when a pull request is open from it', async () => {
    // Arrange: `main` is the head of an open pull request into `release`.
    const github = repositoryWithMain()
    github.commitFiles('release', fixture(), 'release')
    github.pulls.push({ number: 1, head: 'main', base: 'release', title: 'main', state: 'open' })
    const mainTip = github.refs.get('main')
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata', pull: { opened: true } })
    expect(github.refs.get('main')).toBe(mainTip)
  })

  test('the default branch is not taken as the reviewer’s branch, whatever it is named', async () => {
    // Arrange: the default branch is named as the reviewer's branch for `feature`, and heads a pull request into it.
    const github = new Repository('owner', 'repo', 'inka/iwata--on--feature')
    github.commitFiles('inka/iwata--on--feature', fixture())
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'inka/iwata--on--feature', base: 'feature', title: 'x', state: 'open' })
    const defaultTip = github.refs.get('inka/iwata--on--feature')
    const { source } = await openAsIwata(github, '/owner/repo/tree/feature')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata--on--feature--2' })
    expect(github.refs.get('inka/iwata--on--feature')).toBe(defaultTip)
  })
})

/** `request`, each write of which waits until the test lets it go. */
function gated(request: Requesting): { request: Requesting; waiting: () => number; letGo: () => void } {
  const held: (() => void)[] = []
  return {
    request: async (url, init) => {
      if ((init?.method ?? 'GET') !== 'GET') await new Promise<void>((resolve) => held.push(resolve))
      return request(url, init)
    },
    waiting: () => held.length,
    letGo: () => held.shift()?.(),
  }
}

/** Lets every write go as it comes, until `done` settles. */
async function drain<T>(gate: { waiting: () => number; letGo: () => void }, done: Promise<T>): Promise<T> {
  let settled = false
  void done.finally(() => {
    settled = true
  })
  while (!settled) {
    gate.letGo()
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
  return done
}

const until = async (holds: () => boolean) => {
  for (let turn = 0; turn < 1000 && !holds(); turn += 1) await new Promise((resolve) => setTimeout(resolve, 0))
  expect(holds()).toBe(true)
}

describe('S5: in one browser, nothing else changes work while it is being sent', () => {
  test('an undo while the work is being sent undoes nothing, and says so', async () => {
    // Arrange: a sending stopped at its first write.
    const github = repositoryWithPull()
    const gate = gated(github.request)
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1', memoryStore(), {
      request: gate.request,
    })
    await acceptOne()
    const item = ((await heldIn(store, FEATURE())) as HeldWork).items[0] as HeldItem
    const sending = sendShown(source)
    await until(() => gate.waiting() > 0)

    // Act
    const undone = await source.undo(item.id)
    const sent = await drain(gate, sending)

    // Assert: still held while it was sent, and on the branch.
    expect(undone).toBe(SENDING_UNDO)
    expect(sent.outcome).toBe('sent')
    expect(recordsOn(github, 'feature').join('\n')).toContain('"accept"')
  })

  test('a judgement while the work is being sent is not held, and says so', async () => {
    // Arrange
    const github = repositoryWithPull()
    const gate = gated(github.request)
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1', memoryStore(), {
      request: gate.request,
    })
    const first = await acceptOne()
    const shown = await page()
    const sending = sendShown(source)
    await until(() => gate.waiting() > 0)

    // Act
    const outcome = await judging(shown, judgeable(shown, [first.id]), HOLD)
    const sent = await drain(gate, sending)

    // Assert: one item was sent and none is held; the judgement refused is nowhere.
    expect(outcome).toEqual({ outcome: 'failed', message: SENDING_HOLD })
    expect(sent.outcome).toBe('sent')
    expect(await heldIn(store, FEATURE())).toBeUndefined()
    expect(recordsOn(github, 'feature').join('\n')).not.toContain('"hold"')
  })

  test('a second sending while one runs, from another tab, does nothing: one commit is made', async () => {
    // Arrange: two tabs of one browser, sharing its store and its locks.
    const github = repositoryWithPull()
    const gate = gated(github.request)
    const store = memoryStore()
    const locks = new Locks()
    const tab = () => locks.tab(new Promise<never>(() => {})).trying
    const one = await openAsIwata(github, '/owner/repo/pull/1', store, { request: gate.request, trying: tab() })
    await acceptOne()
    const depth = github.depthOf('feature')
    const other = new BranchSource(
      openedBy('/owner/repo/pull/1') as never,
      () => Promise.resolve(core),
      github.request,
      () => {},
      () => Promise.resolve(core),
      { held: iwata(), session: new SessionAt(store, (await store.session()).generation), trying: tab() },
    )
    await other.readBranch()
    const sending = sendShown(one.source)
    await until(() => gate.waiting() > 0)

    // Act
    const second = await sendShown(other)
    const first = await drain(gate, sending)

    // Assert
    expect(second).toEqual({ outcome: 'busy' })
    expect(first.outcome).toBe('sent')
    expect(github.depthOf('feature')).toBe(depth + 1)
  })

  test('the lock is given up when the tab that sends is closed: the work can then be undone', async () => {
    // Arrange: a tab closed in the middle of its sending, a write of which GitHub never saw.
    const github = repositoryWithPull()
    const gate = gated(github.request)
    const store = memoryStore()
    const locks = new Locks()
    let close!: () => void
    const closed = new Promise<never>((_, reject) => {
      close = () => reject(new Error('the tab was closed'))
    })
    const one = await openAsIwata(github, '/owner/repo/pull/1', store, {
      request: gate.request,
      trying: locks.tab(closed).trying,
    })
    await acceptOne()
    const item = ((await heldIn(store, FEATURE())) as HeldWork).items[0] as HeldItem
    void sendShown(one.source)
    await until(() => gate.waiting() > 0)
    const other = new BranchSource(
      openedBy('/owner/repo/pull/1') as never,
      () => Promise.resolve(core),
      github.request,
      () => {},
      () => Promise.resolve(core),
      {
        held: iwata(),
        session: new SessionAt(store, (await store.session()).generation),
        trying: locks.tab(new Promise<never>(() => {})).trying,
      },
    )
    await other.readBranch()

    // Act
    const during = await other.undo(item.id)
    close()
    await until(() => !locks.isHeld(`inka-${FEATURE()}`))
    const after = await other.undo(item.id)

    // Assert
    expect(during).toBe(SENDING_UNDO)
    expect(after).toBeNull()
    expect(await heldIn(store, FEATURE())).toBeUndefined()
  })
})

/** `store`, whose next write of held work fails. */
function failingNextKeep(store: MemoryStore): Store {
  let failed = false
  return {
    ...store,
    keep: async <T>(expected: number, name: string, change: Keeping<T>) => {
      if (!failed) {
        failed = true
        throw new Error('the browser storage refused')
      }
      return store.keep(expected, name, change)
    },
  }
}

describe('S6: work is forgotten only once its commit is on the branch', () => {
  test('GitHub cannot be reached: nothing is sent, and the work is held', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.refusing = (asked) => asked.method !== 'GET'

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent.outcome).toBe('failed')
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })

  test('the answer to the move is lost, and the branch read again holds the commit: sent, and forgotten', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.losing = isMove

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature', commit: github.refs.get('feature') })
    expect(await heldIn(store, FEATURE())).toBeUndefined()
  })

  test('the answer to the move is lost, and commits were added on the branch since: sent all the same', async () => {
    // Arrange: someone pushes onto our commit before the branch is read again.
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.losing = isMove
    let pushed = false
    github.onRequest = () => {
      const last = github.asked.at(-1) as Asked
      if (!pushed && last.method === 'GET' && last.url.endsWith('/git/ref/heads/feature') && github.asked.some(isMove)) {
        pushed = true
        github.commitFiles('feature', github.filesOf('feature'), 'theirs')
      }
    }

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent.outcome).toBe('sent')
    expect(await heldIn(store, FEATURE())).toBeUndefined()
  })

  test('the move never reached GitHub, and the branch read again does not hold the commit: not known, and held', async () => {
    // Arrange
    const github = repositoryWithPull()
    const tip = github.refs.get('feature')
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.refusing = isMove

    // Act
    const sent = await sendShown(source)

    // Assert: a branch still where it was does not say that the write will not land.
    expect(sent).toMatchObject({ outcome: 'unknown', branch: 'feature' })
    expect((sent as { message: string }).message).toContain('feature does not hold the commit yet')
    expect(github.refs.get('feature')).toBe(tip)
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })

  test('the answer is lost and the branch cannot be read again: not known, held, and sending again is safe', async () => {
    // Arrange: the move is applied, its answer lost, and GitHub cannot be reached afterwards.
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    let moved = false
    github.losing = (asked) => {
      if (isMove(asked)) moved = true
      return isMove(asked)
    }
    github.refusing = (asked) => moved && !isMove(asked)

    // Act
    const sent = await sendShown(source)
    const held = await heldIn(store, FEATURE())
    github.losing = () => false
    github.refusing = () => false
    const lines = recordsOn(github, 'feature')
    await page()
    const again = await sendShown(source)

    // Assert: the page reads the branch again, with the commit on it, and the second sending adds nothing.
    expect(sent).toMatchObject({ outcome: 'unknown', branch: 'feature' })
    expect(held?.items).toHaveLength(1)
    expect(again).toMatchObject({ outcome: 'already', branch: 'feature' })
    expect(recordsOn(github, 'feature')).toEqual(lines)
    expect(await heldIn(store, FEATURE())).toBeUndefined()
  })

  test('the browser cannot forget work that was sent: said so, still listed, and sending again adds nothing', async () => {
    // Arrange
    const github = repositoryWithPull()
    const store = memoryStore()
    await logIn(store)
    const { source } = await openAsIwata(github, '/owner/repo/pull/1', store)
    await acceptOne()
    forgetProject()
    const flaky = await openAsIwata(github, '/owner/repo/pull/1', store, { through: failingNextKeep(store) })
    await page()

    // Act
    const sent = await sendShown(flaky.source)
    const held = await heldIn(store, FEATURE())
    await page()
    const depth = github.depthOf('feature')
    const again = await sendShown(flaky.source)

    // Assert
    expect(source).toBeDefined()
    expect(sent).toMatchObject({
      outcome: 'unforgotten',
      sent: { outcome: 'sent', branch: 'feature' },
      message: 'the browser storage refused',
    })
    expect(held?.items).toHaveLength(1)
    expect(again).toMatchObject({ outcome: 'already', branch: 'feature' })
    expect(github.depthOf('feature')).toBe(depth)
    expect(await heldIn(store, FEATURE())).toBeUndefined()
  })

  test('the pull request cannot be opened: the commit is on the reviewer’s branch, said with the page to open it at, and forgotten', async () => {
    // Arrange
    const github = repositoryWithMain()
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()
    github.refusePulls = true

    // Act
    const sent = await sendShown(source)

    // Assert: said once, with GitHub's page; no second request to open it.
    expect(sent).toEqual({
      outcome: 'unopened',
      commit: github.refs.get('inka/iwata'),
      branch: 'inka/iwata',
      items: 1,
      base: 'main',
      compare: 'https://github.com/owner/repo/compare/main...inka/iwata?expand=1',
      message: 'Validation Failed',
    })
    expect(github.asked.filter(isPull)).toHaveLength(1)
    expect(await heldIn(store, MAIN())).toBeUndefined()
    expect(compareUrl('o', 'r', 'feature/x', 'inka/iwata--on--feature_2Fx')).toBe(
      'https://github.com/o/r/compare/feature/x...inka/iwata--on--feature_2Fx?expand=1',
    )
  })

  test('after a pull request that was not opened, a later sending does not add to that branch: it takes the next name', async () => {
    // Arrange
    const github = repositoryWithMain()
    const store = memoryStore()
    const first = await openAsIwata(github, '/owner/repo/tree/main', store)
    await acceptOne()
    github.refusePulls = true
    await sendShown(first.source)
    github.refusePulls = false
    const left = github.refs.get('inka/iwata')
    forgetProject()
    const second = await openAsIwata(github, '/owner/repo/tree/main', store)
    const later = await page()
    await judge(later, judgeable(later), HOLD)

    // Act
    const sent = await sendShown(second.source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata--2', pull: { opened: true } })
    expect(github.refs.get('inka/iwata')).toBe(left)
  })
})

describe('a login that changed while the work was being sent', () => {
  test('before the branch is written: nothing is committed, and the page is told to ask for a reload', async () => {
    // Arrange: a logout in another tab once the commit is made, before the branch is moved.
    const github = repositoryWithPull()
    const tip = github.refs.get('feature')
    const { source, store, changes } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    let out: Promise<void> | undefined
    github.onRequest = () => {
      const last = github.asked.at(-1) as Asked
      if (last.method === 'POST' && last.url.endsWith('/git/commits')) out = logOutOf(store)
    }

    // Act
    const sent = await sendShown(source)
    await out

    // Assert
    expect(sent).toEqual({ outcome: 'failed', message: LOGIN_CHANGED_SEND })
    expect(github.refs.get('feature')).toBe(tip)
    expect(github.asked.some(isMove)).toBe(false)
    expect(changes()).toBe(1)
  })

  test('after the branch is written: the work is on GitHub, said so, and nothing is written for the login that ended', async () => {
    // Arrange: a logout in another tab as the branch is moved.
    const github = repositoryWithPull()
    const { source, store, changes } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    let out: Promise<void> | undefined
    github.onRequest = () => {
      if (isMove(github.asked.at(-1) as Asked)) out = logOutOf(store)
    }

    // Act
    const sent = await sendShown(source)
    await out

    // Assert
    expect(sent).toMatchObject({ outcome: 'unforgotten', sent: { outcome: 'sent', branch: 'feature' } })
    expect(recordsOn(github, 'feature').join('\n')).toContain('"accept"')
    expect(changes()).toBe(1)
    expect((await store.kept()).size).toBe(0)
  })
})

describe('what a sending refuses to write', () => {
  test('a record file that is a symbolic link on the branch is not written through, nor replaced', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    await page()
    const read = source.lastRead() as NonNullable<ReturnType<BranchSource['lastRead']>>
    const linked = github.linkOn('feature', 'records/iwata.jsonl', '../elsewhere')
    const work = (await heldIn(store, FEATURE())) as HeldWork

    // Act: as a sending whose reading is of the tip with the link.
    const sent = await send({ ...read, tip: { ...read.tip, commit: linked } }, work, 'iwata', github.request)

    // Assert
    expect(sent).toMatchObject({ outcome: 'failed' })
    expect((sent as { message: string }).message).toContain('`records/iwata.jsonl` is a symbolic link on feature')
    expect(github.refs.get('feature')).toBe(linked)
  })

  test('a tree GitHub lists only in part takes no commit', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    const tip = github.refs.get('feature') as string
    github.truncated.add(github.commits.get(tip)?.tree as string)

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'failed' })
    expect((sent as { message: string }).message).toContain('too large for GitHub to list whole')
    expect(github.refs.get('feature')).toBe(tip)
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })

  test('a pull request whose branch is in a fork is not sent to', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    const read = source.lastRead() as NonNullable<ReturnType<BranchSource['lastRead']>>
    const work = { base: read.tip.commit, items: [] }

    // Act
    const sent = await send({ ...read, branch: { ...read.branch, headRepo: 'fork/repo' } }, work, 'iwata', github.request)

    // Assert
    expect(sent).toEqual({
      outcome: 'failed',
      message: 'the branch of this pull request is in fork/repo; send from a branch of owner/repo',
    })
  })

  test('an account that cannot push is told so, before anything is written', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.push = false

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toEqual({ outcome: 'failed', message: 'this account cannot push to owner/repo' })
    expect(writes(github)).toHaveLength(0)
  })
})

describe('what a sending keeps of the branch', () => {
  test('a file keeps its mode: an executable argument file a defeater is written into stays executable', async () => {
    // Arrange
    const github = repositoryWithMain()
    github.executable.add('argument/mission.inka')
    github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    const shown = await page()
    await judge(shown, judgeable(shown), RAISE)

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent.outcome).toBe('sent')
    const tree = github.trees.get(github.commits.get(github.refs.get('feature') as string)?.tree as string) ?? []
    expect(tree.find((entry) => entry.path === 'argument/mission.inka')?.mode).toBe('100755')
    expect(tree.find((entry) => entry.path === 'records/iwata.jsonl')?.mode).toBe('100644')
  })

  test('the repository is the same however GitHub spells its name: the pull request’s branch takes the commit', async () => {
    // Arrange: GitHub answers `Owner/Repo` for a page opened as `owner/repo`.
    const github = repositoryWithPull()
    github.spelledAs = 'Owner/Repo'
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature' })
  })

  test('a request GitHub never answers ends in time, and nothing is sent', async () => {
    // Arrange: the repository is never answered for.
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    const read = source.lastRead() as NonNullable<ReturnType<BranchSource['lastRead']>>
    const work = (await heldIn(store, FEATURE())) as HeldWork
    const silent: Requesting = () => new Promise<Response>(() => {})

    // Act
    const sent = await send(read, work, 'iwata', silent, { within: 20 })

    // Assert
    expect(sent).toEqual({ outcome: 'failed', message: 'GitHub did not answer within 0.02 seconds' })
  })
})

/** A raise of a defeater named `id`. */
const raiseOf = (id: string): DecisionData => ({ ...RAISE, id })

/** Holds a raise of `id` on the first node the page now shown offers. */
async function raiseOne(id: string): Promise<void> {
  const shown = await page()
  await judge(shown, judgeable(shown), raiseOf(id))
}

/** Puts `work` back as held, as a browser that could not forget it holds it, and opens the page again. */
async function heldAgain(github: Repository, path: string, store: Store, name: string, work: HeldWork): Promise<Page1> {
  await store.keep<HeldWork>((await store.session()).generation, name, () => work)
  forgetProject()
  const reopened = await openAsIwata(github, path, store)
  await page()
  return reopened
}

const json = (value: unknown, status: number) =>
  new Response(JSON.stringify(value), { status, headers: { 'Content-Type': 'application/json' } })

describe('S3: raises in one argument file that the branch already holds are not sent again', () => {
  test.each([
    ['two raises', ['first_raise', 'second_raise'], false],
    ['three raises', ['first_raise', 'second_raise', 'third_raise'], false],
    ['a raise, a judgement, and a raise', ['first_raise', 'second_raise'], true],
  ])('%s, all on the branch: no commit, and forgotten', async (_name, ids, between) => {
    // Arrange: each raise rests on the one before, in the same argument file; all sent, then held again.
    const github = repositoryWithPull()
    const store = memoryStore()
    const { source } = await openAsIwata(github, '/owner/repo/pull/1', store)
    for (const [at, id] of ids.entries()) {
      await raiseOne(id)
      if (between && at === 0) await acceptOne()
    }
    const work = (await heldIn(store, FEATURE())) as HeldWork
    const changed = work.items.filter((item) => 'argument/mission.inka' in item.files)
    const first = await sendShown(source)
    const reopened = await heldAgain(github, '/owner/repo/pull/1', store, FEATURE(), work)
    const before = writes(github).length
    const tip = github.refs.get('feature')

    // Act
    const second = await sendShown(reopened.source)

    // Assert
    expect(changed).toHaveLength(ids.length)
    expect(first.outcome).toBe('sent')
    expect(second).toMatchObject({ outcome: 'already', branch: 'feature' })
    expect(writes(github).length).toBe(before)
    expect(github.refs.get('feature')).toBe(tip)
    expect(await heldIn(store, FEATURE())).toBeUndefined()
  })

  test('the first of two raises is on the branch: only the second is committed, on what the first made', async () => {
    // Arrange: one raise sent, then held again with a second one after it.
    const github = repositoryWithPull()
    const store = memoryStore()
    const { source } = await openAsIwata(github, '/owner/repo/pull/1', store)
    await raiseOne('first_raise')
    const one = (await heldIn(store, FEATURE())) as HeldWork
    await sendShown(source)
    const reopened = await heldAgain(github, '/owner/repo/pull/1', store, FEATURE(), one)
    await raiseOne('second_raise')
    const depth = github.depthOf('feature')

    // Act
    const sent = await sendShown(reopened.source)

    // Assert: one commit more, the file holding both defeaters, no record line twice.
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature' })
    expect(github.depthOf('feature')).toBe(depth + 1)
    const file = decoder.decode(github.filesOf('feature').get('argument/mission.inka'))
    expect(file).toContain('first_raise')
    expect(file).toContain('second_raise')
    const records = recordsOn(github, 'feature')
    expect(new Set(records).size).toBe(records.length)
  })

  test('a raise the branch holds is not taken back by sending the raise before it again', async () => {
    // Arrange
    const before = new Map([['argument/a.inka', encoder.encode('two')]])
    const raise = (id: string, content: string, basis: string): HeldItem => ({
      id,
      made: '',
      what: 'decision',
      target: null,
      viewHash: null,
      side: null,
      label: 'raise',
      appends: {},
      files: { 'argument/a.inka': Buffer.from(content).toString('base64') },
      basis: { 'argument/a.inka': basis },
    })
    const digestOf = async (text: string) =>
      [...new Uint8Array(await crypto.subtle.digest('SHA-256', encoder.encode(text)))]
        .map((byte) => byte.toString(16).padStart(2, '0'))
        .join('')
    const items = [raise('1', 'one', await digestOf('zero')), raise('2', 'two', await digestOf('one'))]

    // Act
    const after = await filesOf(before, items, 'feature')
    const stale = filesOf(new Map([['argument/a.inka', encoder.encode('other')]]), items, 'feature')

    // Assert: left at what the second made of it; and a file that is neither is refused.
    expect(decoder.decode(after.get('argument/a.inka'))).toBe('two')
    await expect(stale).rejects.toThrow('`argument/a.inka` was changed on feature since it was judged')
  })

  test('a stored view the branch already holds under its name is not asked what it was judged on', async () => {
    // Arrange: the view was not there when the item was held, and is there now.
    const path = 'records/views/abc.json'
    const item: HeldItem = {
      id: 'v',
      made: '',
      what: 'decision',
      target: null,
      viewHash: null,
      side: null,
      label: 'accept',
      appends: {},
      files: { [path]: Buffer.from('{}').toString('base64') },
      basis: { [path]: null },
    }

    // Act
    const after = await filesOf(new Map([[path, encoder.encode('{}')]]), [item], 'feature')

    // Assert
    expect(decoder.decode(after.get(path))).toBe('{}')
  })
})

describe('a record file is appended to as bytes', () => {
  const line = (text: string): HeldItem => ({
    id: text,
    made: '',
    what: 'decision',
    target: null,
    viewHash: null,
    side: null,
    label: 'accept',
    appends: { 'records/iwata.jsonl': [text] },
    files: {},
    basis: {},
  })

  test('what the branch holds is kept byte for byte: a byte order mark, CRLF, bytes that are not UTF-8', async () => {
    // Arrange
    const held = new Uint8Array([0xef, 0xbb, 0xbf, 0x61, 0x0d, 0x0a, 0xff, 0xfe, 0x0a])
    const before = new Map([['records/iwata.jsonl', held]])

    // Act
    const after = (await filesOf(before, [line('new')], 'feature')).get('records/iwata.jsonl') as Uint8Array

    // Assert
    expect([...after.subarray(0, held.length)]).toEqual([...held])
    expect(decoder.decode(after.subarray(held.length))).toBe('new\n')
  })

  test('a file that does not end in a newline is given one before the lines appended', async () => {
    // Arrange
    const before = new Map([['records/iwata.jsonl', encoder.encode('one')]])

    // Act
    const after = await filesOf(before, [line('two')], 'feature')

    // Assert
    expect(decoder.decode(after.get('records/iwata.jsonl'))).toBe('one\ntwo\n')
  })

  test('a line is there only when its bytes are: one that ends in a carriage return is another line', async () => {
    // Arrange
    const before = new Map([['records/iwata.jsonl', encoder.encode('one\r\n')]])

    // Act
    const after = await filesOf(before, [line('one')], 'feature')

    // Assert
    expect(decoder.decode(after.get('records/iwata.jsonl'))).toBe('one\r\none\n')
  })
})

describe('a write of the branch GitHub does not answer well', () => {
  test('the move is made and GitHub answers 502: the branch read again holds the commit, so it was sent', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.after = (asked) => (isMove(asked) ? json({ message: 'Bad Gateway' }, 502) : undefined)

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature', items: 1 })
    expect(await heldIn(store, FEATURE())).toBeUndefined()
  })

  test('the move is not made and GitHub answers 502: the branch read again does not hold the commit, so it is not known', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.instead = (asked) => (isMove(asked) ? json({ message: 'Bad Gateway' }, 502) : undefined)

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'unknown', branch: 'feature' })
    expect((sent as { message: string }).message).toContain('does not hold the commit yet')
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })

  test('the reviewer’s branch is made and GitHub answers 502: sent, and its pull request opened', async () => {
    // Arrange
    const github = repositoryWithMain()
    const { source, store } = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()
    github.after = (asked) => (isMake(asked) ? json({ message: 'Bad Gateway' }, 502) : undefined)

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata', pull: { opened: true } })
    expect(await heldIn(store, MAIN())).toBeUndefined()
  })

  test('GitHub answers the move with neither a result nor an error: read again, not taken as made', async () => {
    // Arrange: an answer of 200 that says nothing, the move not made.
    const github = repositoryWithPull()
    const tip = github.refs.get('feature')
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.instead = (asked) => (isMove(asked) ? json({}, 200) : undefined)

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent.outcome).toBe('unknown')
    expect((sent as { message: string }).message).toContain('neither a result nor an error')
    expect(github.refs.get('feature')).toBe(tip)
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })

  test('GitHub answers the move with a result that is not one: read again, and sent when the branch holds the commit', async () => {
    // Arrange: the move made, answered with `updateRefs: null`.
    const github = repositoryWithPull()
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.after = (asked) => (isMove(asked) ? json({ data: { updateRefs: null } }, 200) : undefined)

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature' })
  })

  test('GitHub forbids the move (403): nothing was sent, with GitHub’s reason, and the work is held', async () => {
    // Arrange
    const github = repositoryWithPull()
    const tip = github.refs.get('feature')
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.instead = (asked) => (isMove(asked) ? json({ message: 'Resource not accessible by integration' }, 403) : undefined)

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toEqual({ outcome: 'failed', message: 'Resource not accessible by integration' })
    expect(github.refs.get('feature')).toBe(tip)
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })

  test('a move that is made names the tip before and is not forced', async () => {
    // Arrange
    const github = repositoryWithPull()
    const tip = github.refs.get('feature')
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()

    // Act
    await sendShown(source)

    // Assert
    const move = github.asked.find(isMove) as Asked
    expect((move.body as { variables: { input: unknown } }).variables.input).toEqual({
      repositoryId: github.nodeId,
      refUpdates: [{ name: 'refs/heads/feature', beforeOid: tip, afterOid: github.refs.get('feature'), force: false }],
    })
  })
})

describe('where a sending goes', () => {
  test('the branch read is gone from GitHub: said so, and the work is held', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.refs.delete('feature')

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toEqual({
      outcome: 'failed',
      message: 'the branch feature no longer exists on GitHub; the work is still held here',
    })
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })

  test('a pull request open from a fork’s branch of the same name does not make the branch read take the commit', async () => {
    // Arrange: `feature` of this repository has no pull request; a fork's `feature` has one.
    const github = repositoryWithMain()
    const tip = github.commitFiles('feature', fixture(), 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'theirs', state: 'open', headRepo: 'fork/repo' })
    const { source } = await openAsIwata(github, '/owner/repo/tree/feature')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata--on--feature', pull: { opened: true } })
    expect(github.refs.get('feature')).toBe(tip)
  })

  test('the page of a pull request whose head is no longer this repository’s branch does not commit onto the branch', async () => {
    // Arrange: read as this repository's `feature`; by the sending, GitHub says the head is a fork's.
    const github = repositoryWithPull()
    const tip = github.refs.get('feature')
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    ;(github.pulls[0] as { headRepo?: string }).headRepo = 'fork/repo'

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata--on--feature' })
    expect(github.refs.get('feature')).toBe(tip)
  })

  test('the reviewer’s branch with a pull request open into another branch is not added to', async () => {
    // Arrange: `inka/iwata` is open into `release`, not into `main`, which is read.
    const github = repositoryWithMain()
    github.commitFiles('release', fixture(), 'release')
    const theirs = github.commitFiles('inka/iwata', fixture(), 'for release')
    github.pulls.push({ number: 1, head: 'inka/iwata', base: 'release', title: 'x', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'inka/iwata--2', pull: { opened: true } })
    expect(github.refs.get('inka/iwata')).toBe(theirs)
  })

  test('a second sending from `main` that changes a file the reviewer’s open pull request already changes goes there', async () => {
    // Arrange: a raise sent from `main` into the reviewer's pull request, then another raise made on `main`.
    const github = repositoryWithMain()
    const store = memoryStore()
    const first = await openAsIwata(github, '/owner/repo/tree/main', store)
    await raiseOne('first_raise')
    await sendShown(first.source)
    forgetProject()
    const second = await openAsIwata(github, '/owner/repo/tree/main', store)
    await raiseOne('second_raise')
    const tip = github.refs.get('inka/iwata')
    const before = writes(github).length

    // Act
    const sent = await sendShown(second.source)

    // Assert: nothing written; the page of the pull request named; the work held.
    expect(sent).toEqual({
      outcome: 'elsewhere',
      path: 'argument/mission.inka',
      branch: 'inka/iwata',
      pull: { number: 1, url: 'https://github.com/owner/repo/pull/1', opened: false },
      page: '/owner/repo/pull/1',
    })
    expect(writes(github).length).toBe(before)
    expect(github.refs.get('inka/iwata')).toBe(tip)
    expect((await heldIn(store, MAIN()))?.items).toHaveLength(1)
  })

  test('a project in a directory of the repository is committed under that directory', async () => {
    // Arrange
    const github = new Repository()
    const under = new Map([...fixture()].map(([path, bytes]) => [`project/${path}`, bytes]))
    github.commitFiles('main', under)
    github.commitFiles('feature', under, 'feature')
    github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    const { source } = await openAsIwata(github, '/owner/repo/tree/feature/project')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature' })
    const files = github.filesOf('feature')
    expect(decoder.decode(files.get('project/records/iwata.jsonl'))).toContain('"accept"')
    expect(files.has('records/iwata.jsonl')).toBe(false)
  })

  test('why a pull request was not opened is GitHub’s own reason, its details included', async () => {
    // Arrange
    const github = repositoryWithMain()
    const { source } = await openAsIwata(github, '/owner/repo/tree/main')
    await acceptOne()
    github.refusePulls = true
    github.pullRefusal = {
      message: 'Validation Failed',
      errors: [{ message: 'A pull request already exists for owner:inka/iwata.' }],
    }

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({
      outcome: 'unopened',
      items: 1,
      message: 'Validation Failed: A pull request already exists for owner:inka/iwata.',
    })
  })
})

describe('a sending sends what the page listed, and nothing else', () => {
  test('work another tab held since the page listed it is not sent: the page is told what is held now, and asks again', async () => {
    // Arrange: one item listed; then another held behind the page's back, as another tab holds one.
    const github = repositoryWithPull()
    const { source, store, told } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    const shown = listed.get(source) as string[]
    const again = await page()
    await judge(again, judgeable(again), HOLD)
    const tip = github.refs.get('feature')
    const before = writes(github).length

    // Act: the button of the page that listed one item, then the button of the list as it is now.
    const stale = await source.send(shown)
    const fresh = await sendShown(source)

    // Assert
    expect(shown).toHaveLength(1)
    expect(stale).toEqual({ outcome: 'changed' })
    expect(writes(github).length).toBeGreaterThan(before)
    expect(github.commits.get(github.refs.get('feature') as string)?.parents).toEqual([tip])
    expect((told.at(-2) as HeldState).work?.items).toHaveLength(2)
    expect(fresh).toMatchObject({ outcome: 'sent', items: 2 })
    expect(await heldIn(store, FEATURE())).toBeUndefined()
  })

  test('work another tab undid since the page listed it is not sent in its place', async () => {
    // Arrange: two items listed, the second undone behind the page's back.
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    const again = await page()
    await judge(again, judgeable(again), HOLD)
    const shown = listed.get(source) as string[]
    await source.undo(shown[1] as string)
    const before = writes(github).length

    // Act
    const sent = await source.send(shown)

    // Assert
    expect(sent).toEqual({ outcome: 'changed' })
    expect(writes(github).length).toBe(before)
    expect((await heldIn(store, FEATURE()))?.items).toHaveLength(1)
  })

  test('the page of a pull request whose head repository is gone sends nothing', async () => {
    // Arrange
    const github = repositoryWithPull()
    ;(github.pulls[0] as { headGone?: boolean }).headGone = true
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await page()

    // Act
    const sent = await source.send([])

    // Assert
    expect(sent).toEqual({ outcome: 'failed', message: HEAD_UNKNOWN })
    expect(writes(github)).toHaveLength(0)
  })
})

describe('an answer of GitHub that is no object', () => {
  test('a 502 whose body is JSON `null`, after the move was made: read again, and sent', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.after = (asked) => (isMove(asked) ? json(null, 502) : undefined)

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature' })
  })

  test('a 200 whose body is JSON `null`, after the move was made: read again, and sent', async () => {
    // Arrange
    const github = repositoryWithPull()
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    github.after = (asked) => (isMove(asked) ? json(null, 200) : undefined)

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature' })
  })
})

describe('where a sending goes, and what it refuses to replace', () => {
  test.each([
    ['a directory', 'tree' as const],
    ['a submodule', 'commit' as const],
  ])('%s where the record file would be is not replaced by a file: refused before anything is uploaded', async (what, type) => {
    // Arrange
    const github = repositoryWithPull()
    const { source, store } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()
    await page()
    const read = source.lastRead() as NonNullable<ReturnType<BranchSource['lastRead']>>
    const other = github.otherOn('feature', 'records/iwata.jsonl', type)
    const work = (await heldIn(store, FEATURE())) as HeldWork
    const before = writes(github).length

    // Act: as a sending whose reading is of the tip with it.
    const sent = await send({ ...read, tip: { ...read.tip, commit: other } }, work, 'iwata', github.request)

    // Assert
    expect(sent).toEqual({
      outcome: 'failed',
      message: `\`records/iwata.jsonl\` is ${what} on feature; inka writes no record or view in its place`,
    })
    expect(writes(github).length).toBe(before)
    expect(github.refs.get('feature')).toBe(other)
  })

  test('the page of a closed pull request sends onto its branch when another pull request is open from it', async () => {
    // Arrange: #1 from `feature` into `main` is closed; #2 from `feature` into `release` is open.
    const github = repositoryWithPull()
    ;(github.pulls[0] as { state: string }).state = 'closed'
    github.commitFiles('release', fixture(), 'release')
    github.pulls.push({ number: 2, head: 'feature', base: 'release', title: 'again', state: 'open' })
    const depth = github.depthOf('feature')
    const { source } = await openAsIwata(github, '/owner/repo/pull/1')
    await acceptOne()

    // Act
    const sent = await sendShown(source)

    // Assert
    expect(sent).toMatchObject({ outcome: 'sent', branch: 'feature', pull: { number: 2, opened: false } })
    expect(github.depthOf('feature')).toBe(depth + 1)
  })

  test('for a project in a directory, the page a second raise is sent to is the pull request’s branch and that directory', async () => {
    // Arrange: a raise sent from `main` into the reviewer's pull request, then another raise made on `main`.
    const github = new Repository()
    github.commitFiles('main', new Map([...fixture()].map(([path, bytes]) => [`project/${path}`, bytes])))
    const store = memoryStore()
    const first = await openAsIwata(github, '/owner/repo/tree/main/project', store)
    await raiseOne('first_raise')
    await sendShown(first.source)
    forgetProject()
    const second = await openAsIwata(github, '/owner/repo/tree/main/project', store)
    await raiseOne('second_raise')

    // Act
    const sent = await sendShown(second.source)

    // Assert: the route that reads the directory, each part of the branch's name encoded.
    expect(sent).toMatchObject({
      outcome: 'elsewhere',
      path: 'argument/mission.inka',
      branch: 'inka/iwata',
      page: '/owner/repo/tree/inka/iwata/project',
    })
    expect(openedBy((sent as { page: string }).page)).toEqual({
      kind: 'tree',
      owner: 'owner',
      repo: 'repo',
      rest: 'inka/iwata/project',
    })
  })
})
