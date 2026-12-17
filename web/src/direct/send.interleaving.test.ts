// Two tabs of one browser holding, undoing, sending and logging out, in
// orders drawn at random, against the repository on GitHub held in memory,
// with one thing going wrong at a time: a request that fails, an answer that
// is lost, a write the browser's storage refuses, a tab that is closed. The
// tabs share the browser's store and its Web Locks (`locks.ts`), which give
// each name to one holder at a time. Every write of GitHub waits until the
// run lets it go, and so does every write of held work, between what its tab
// read and the write (`local:pause`): the other tab acts in between.
//
// After every step, what a sending guarantees is checked on what GitHub and
// the browser then hold (docs/en/design/web-ui.md, "Sending the work held"):
// - S1: a branch moved only to a commit whose parent is the tip it was at;
// - S2: a reviewer's branch is made on the tip read, and never replaced;
// - S3: no branch holds a record line twice;
// - S4: the default branch is where it was;
// - S5: while a sending runs, the work it sends is as it was when it began,
//   and whatever else was asked of that work did nothing;
// - S6: work the browser no longer holds, and that was neither undone nor
//   cleared by a logout, is on a branch.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { afterEach, beforeAll, describe, expect, test } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import type { DecisionData } from '../generated/DecisionData'
import type { NodeData } from '../generated/NodeData'
import type { Page } from '../generated/Page'
import { type Core, provideCore } from '../model/core'
import { computePage, decide, forgetProject, readFrom } from '../model/project'
import { filesUnder, Repository } from '../test/githubRepository'
import { Locks } from '../test/locks'
import { BranchSource, type SentHeld } from './branchSource'
import { openedBy, type Requesting } from './github'
import { heldIn, type HeldWork } from './held'
import type { Held, Summary } from './identity'
import type { KeptKey } from './key'
import { type Keeping, type Login, memoryStore, SessionAt, type Store } from './store'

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
let key: KeptKey
beforeAll(async () => {
  wasm.initSync({
    module: readFileSync(join(repository, 'crate/inka-core-wasm/pkg-test/inka_core_wasm_bg.wasm')),
  })
  core = wasm as unknown as Core
  provideCore(core)
  const pkcs8 = new Uint8Array([
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
    ...new Array<number>(32).fill(3),
  ])
  const privateKey = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, false, ['sign'])
  const exportable = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, true, ['sign'])
  const jwk = await crypto.subtle.exportKey('jwk', exportable)
  key = { privateKey, publicKey: new Uint8Array(Buffer.from(jwk.x as string, 'base64url')) }
})

afterEach(() => {
  forgetProject()
})

/** A generator of numbers in [0, 1) from `seed`: the same run for the same seed. */
function random(seed: number): () => number {
  let state = seed >>> 0
  return () => {
    state = (state + 0x6d2b79f5) >>> 0
    let mixed = state
    mixed = Math.imul(mixed ^ (mixed >>> 15), mixed | 1)
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61)
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296
  }
}

/** Waits until `github` has been asked nothing new for a while: what was let go has run as far as it can. */
const settled = async (github: Repository) => {
  let quiet = 0
  let asked = github.asked.length
  for (let turn = 0; turn < 400 && quiet < 6; turn += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0))
    quiet = github.asked.length === asked ? quiet + 1 : 0
    asked = github.asked.length
  }
}

/** How a write that waits is let go. */
type Fate = 'answered' | 'refused' | 'lost' | 'closed-unseen' | 'closed-applied'

/** A write of GitHub, or of the browser's store, that waits for the test to let it go. */
interface Waiting {
  go(fate: Fate): void
}

/** One tab: its page of the branch, its writes that wait, and what it is doing. */
interface Tab {
  source: BranchSource
  /** The writes it asked for — of GitHub, and of held work in the store — that the test has not let go. */
  waiting: Waiting[]
  /** What it is doing, until that has ended. */
  acting: 'hold' | 'undo' | 'send' | null
  /** The sending it runs, with the work as it was when the sending began. */
  sending: { held: string[]; generation: number } | null
  /** The generation of the login it was opened on. */
  generation: number
  /** The held items its page lists: what it was last told of. */
  listed: string[]
  close(): void
  closed: boolean
}

class World {
  readonly github = new Repository()
  readonly store: Store = memoryStore()
  readonly locks = new Locks()
  name = ''
  /** By item, the record lines it appends. */
  readonly lines = new Map<string, string[]>()
  /** The items undone, and those a logout cleared. */
  readonly gone = new Set<string>()
  /** What a tab's act answered that it must not have, or a rejection: none in a sound run. */
  readonly wrong: string[] = []
  /** How many times a write of held work waited between what its tab read and the write. */
  pauses = 0
  /** How many judgements were drawn: each raise is named by it. */
  private raised = 0
  /** How many sendings ended with the work on GitHub, and how many were sent to the reviewer's pull request instead. */
  delivered = 0
  elsewhere = 0
  /** The branches as they were after the step before. */
  private refs = new Map<string, string>()
  private readonly mainTip: string
  readonly tabs: Tab[] = []

  constructor(
    readonly path: string,
    private readonly next: () => number,
  ) {
    const fixture = filesUnder(join(repository, 'tests/fixtures/review-loop'))
    this.mainTip = this.github.commitFiles('main', fixture)
    this.github.commitFiles('feature', fixture, 'feature')
    this.github.pulls.push({ number: 1, head: 'feature', base: 'main', title: 'feature', state: 'open' })
    this.refs = new Map(this.github.refs)
  }

  async logIn(): Promise<void> {
    const login: Login = {
      account: 'github:1001',
      tokens: { access: 'ghu_1', accessExpiresAt: 1, refresh: 'ghr_1', refreshExpiresAt: 2 },
      key,
      certificate: CERTIFICATE,
    }
    const { generation } = await this.store.session()
    await this.store.commit(generation, () => login, { advance: true })
  }

  /** A tab opened now, on the login the browser holds. */
  async open(): Promise<Tab> {
    let close!: () => void
    const closed = new Promise<never>((_, reject) => {
      close = () => reject(new Error('the tab was closed'))
    })
    const tab: Tab = { waiting: [], acting: null, sending: null, closed: false, listed: [] } as unknown as Tab
    const request: Requesting = (url, init) => {
      if ((init?.method ?? 'GET') === 'GET') return this.github.request(url, init)
      return new Promise<Response>((resolve, reject) => {
        const gone = () => reject(new TypeError('Failed to fetch'))
        tab.waiting.push({
          go: (fate) => {
            if (fate === 'refused') return gone()
            if (fate === 'closed-unseen') return
            const answer = this.github.request(url, init)
            if (fate === 'answered') resolve(answer)
            else if (fate === 'lost') gone()
          },
        })
      })
    }
    // The tab's store: a write of held work waits between what the tab read
    // and the write (`local:pause`), so that the other tab can act in between.
    const through: Store = {
      ...this.store,
      keep: <T>(expected: number, name: string, change: Keeping<T>) =>
        new Promise<T | undefined>((resolve, reject) => {
          this.pauses += 1
          tab.waiting.push({
            go: (fate) => {
              if (fate === 'closed-unseen' || fate === 'closed-applied') return
              if (fate !== 'answered') return reject(new Error('the browser storage refused'))
              const acting = tab.acting
              this.store
                .keep<T>(expected, name, (kept) => {
                  const after = change(kept)
                  this.kept(acting, kept as HeldWork | undefined, after as HeldWork | undefined)
                  return after
                })
                .then(resolve, reject)
            },
          })
        }),
    }
    tab.generation = (await this.store.session()).generation
    const held: Held = { certificate: CERTIFICATE, summary: JSON.parse(core.certificateSummary(CERTIFICATE)) as Summary }
    tab.source = new BranchSource(
      openedBy(this.path) as never,
      () => Promise.resolve(core),
      request,
      () => {},
      () => Promise.resolve(core),
      {
        held,
        session: new SessionAt(through, tab.generation),
        bound: async () => request,
        trying: this.locks.tab(closed).trying,
      },
      (state) => {
        tab.listed = (state.work?.items ?? []).map((item) => item.id)
      },
    )
    tab.close = () => {
      tab.closed = true
      close()
    }
    const read = await tab.source.readBranch()
    this.name = tab.source.name(read)
    return tab
  }

  /** Notes what a write of held work changed: what was held, and what an undo took away. */
  private kept(acting: Tab['acting'], before: HeldWork | undefined, after: HeldWork | undefined): void {
    const was = before?.items ?? []
    const now = after?.items ?? []
    for (const item of now) this.lines.set(item.id, Object.values(item.appends).flat())
    if (acting === 'undo') {
      for (const item of was) if (!now.some((one) => one.id === item.id)) this.gone.add(item.id)
    }
  }

  private pick<T>(of: readonly T[]): T {
    return of[Math.floor(this.next() * of.length)] as T
  }

  private async ids(): Promise<string[]> {
    return ((await heldIn(this.store, this.name))?.items ?? []).map((item) => item.id)
  }

  /** Runs `act` as what `tab` is doing, until it has ended. */
  private acts(tab: Tab, acting: NonNullable<Tab['acting']>, act: () => Promise<unknown>): void {
    tab.acting = acting
    void act().then(
      () => {
        tab.acting = null
        tab.sending = null
      },
      (error: unknown) => {
        tab.acting = null
        tab.sending = null
        this.wrong.push(`${acting} threw: ${String(error)}`)
      },
    )
  }

  /** Has `tab` judge a node of the page it reads now. */
  private async hold(tab: Tab): Promise<void> {
    readFrom(tab.source)
    const shown: Page = await computePage(undefined)
    if (shown.kind !== 'argument') throw new Error('the page was rejected')
    const held = new Set((await heldIn(this.store, this.name))?.items.map((item) => item.target))
    const node = shown.nodes.find(
      (candidate: NodeData) =>
        candidate.review !== null && candidate.view_hash !== null && candidate.side !== null && !held.has(candidate.id),
    )
    if (node === undefined) return
    // An acceptance, a hold, or a defeater raised: a raise writes the argument file whole, and one
    // after another in the same file rests on the one before.
    const drawn = this.next()
    this.raised += 1
    const decision: DecisionData =
      drawn < 0.35
        ? { label: 'accept', comment: null }
        : drawn < 0.6
          ? { label: 'hold', comment: 'not yet' }
          : { label: 'raise', id: `raised_${this.raised}`, description: 'Raised in a run', until: null, from_hold: null }
    this.acts(tab, 'hold', async () => {
      const outcome = await decide(
        { approver: 'iwata', display_name: null, token: '', certificate: CERTIFICATE },
        { target: node.id, view_hash: node.view_hash, ...(node.side === null ? {} : { side: node.side }), decision },
        shown,
      )
      // Held, refused by the core, told the page changed, or told why not: never anything else.
      if (!['recorded', 'refused', 'changed', 'failed'].includes(outcome.outcome)) {
        this.wrong.push(`a judgement answered ${JSON.stringify(outcome)}`)
      }
    })
  }

  /** Has `tab` undo the item held last. */
  private async undo(tab: Tab): Promise<void> {
    const last = (await this.ids()).at(-1)
    if (last === undefined) return
    this.acts(tab, 'undo', () => tab.source.undo(last))
  }

  /** Has `tab` begin a sending, which runs until its writes are let go. */
  private async send(tab: Tab): Promise<void> {
    const taken = this.locks.isHeld(`inka-${this.name}`)
    const began = { held: await this.ids(), generation: (await this.store.session()).generation }
    // The page sends what it lists: most often what is held now, at times a list the other tab has changed since.
    const shown = this.next() < 0.8 ? began.held : tab.listed
    const same = shown.join() === began.held.join()
    // A sending that finds the lock taken ends at once, and sends nothing.
    if (!taken) tab.sending = began
    this.acts(tab, 'send', async () => {
      const sent: SentHeld = await tab.source.send(shown)
      // A page that lists other items than are held sends nothing.
      if (!taken && !same && sent.outcome !== 'changed' && sent.outcome !== 'failed') {
        this.wrong.push(`sent what the page did not list: ${JSON.stringify(sent)}`)
      }
      // S5: a sending of work that is being sent, held or undone does nothing.
      if (taken && sent.outcome !== 'busy') this.wrong.push(`sent while the work was changing: ${JSON.stringify(sent)}`)
      if (sent.outcome === 'sent' || sent.outcome === 'already' || sent.outcome === 'unopened') this.delivered += 1
      if (sent.outcome === 'elsewhere') this.elsewhere += 1
    })
  }

  /** Logs out, as another tab would, and in again. */
  private async logOut(): Promise<void> {
    for (const id of await this.ids()) this.gone.add(id)
    const { generation } = await this.store.session()
    await this.store.commit(generation, () => null, { advance: true, clear: true })
    await this.logIn()
  }

  /** One step: a tab acts, or a write that waits is let go, well or badly. */
  async step(faults: boolean): Promise<void> {
    // A tab that shows a login since replaced is reloaded, as its page asks.
    const { generation } = await this.store.session()
    for (let at = 0; at < this.tabs.length; at += 1) {
      const tab = this.tabs[at] as Tab
      if (tab.acting === null && !tab.closed && tab.generation !== generation) this.tabs[at] = await this.open()
    }
    const waiting = this.tabs.flatMap((tab) => (tab.closed ? [] : tab.waiting.map((write) => ({ tab, write }))))
    const idle = this.tabs.filter((tab) => tab.acting === null && !tab.closed)
    if (waiting.length > 0 && (idle.length === 0 || this.next() < 0.6)) {
      const { tab, write } = this.pick(waiting)
      tab.waiting.splice(tab.waiting.indexOf(write), 1)
      const drawn = this.next()
      const fate: Fate =
        !faults || drawn < 0.64
          ? 'answered'
          : drawn < 0.76
            ? 'refused'
            : drawn < 0.88
              ? 'lost'
              : drawn < 0.94
                ? 'closed-unseen'
                : 'closed-applied'
      write.go(fate)
      if (fate === 'closed-unseen' || fate === 'closed-applied') {
        // The tab is gone: its lock is given up, nothing it did goes on, and a new tab takes its place.
        tab.close()
        tab.waiting.length = 0
        this.tabs[this.tabs.indexOf(tab)] = await this.open()
      }
    } else if (idle.length > 0) {
      const tab = this.pick(idle)
      const drawn = this.next()
      // One judgement at a time: the page being judged is the application's one page.
      const judging = this.tabs.some((other) => other.acting === 'hold' && !other.closed)
      if (drawn < 0.45 && !judging) await this.hold(tab)
      else if (drawn < 0.6) await this.undo(tab)
      else if (drawn < 0.93) await this.send(tab)
      else await this.logOut()
    }
    await settled(this.github)
    await this.check()
  }

  /** Lets every write that waits go, answered, until none is left. */
  async finish(): Promise<void> {
    for (let turn = 0; turn < 200; turn += 1) {
      const live = this.tabs.filter((tab) => !tab.closed)
      if (live.every((tab) => tab.waiting.length === 0 && tab.acting === null)) break
      for (const tab of live) tab.waiting.shift()?.go('answered')
      await settled(this.github)
    }
    // Every tab that is open has ended what it was doing: the run did not stop on one that stalled.
    for (const tab of this.tabs.filter((one) => !one.closed)) {
      expect(tab.waiting).toHaveLength(0)
      expect(tab.acting).toBeNull()
    }
    await this.check()
  }

  private recordsOn(branch: string): string[] {
    return decoder
      .decode(this.github.filesOf(branch).get('records/iwata.jsonl') ?? new Uint8Array())
      .split('\n')
      .filter((line) => line !== '')
  }

  /** What holds after every step. */
  async check(): Promise<void> {
    expect(this.wrong).toEqual([])
    const { github } = this
    // S4: the default branch is where it was.
    expect(github.refs.get('main')).toBe(this.mainTip)
    for (const [name, tip] of github.refs) {
      const was = this.refs.get(name)
      const parents = github.commits.get(tip)?.parents ?? []
      if (was === undefined) {
        // S2: a branch made is a reviewer's, on the tip of the branch read.
        expect(name.startsWith('inka/iwata')).toBe(true)
        expect(parents).toEqual([github.refs.get(this.path.endsWith('/pull/1') ? 'feature' : 'main')])
      } else if (was !== tip) {
        // S1, S2: a branch moved only to a commit made on the tip it was at.
        expect(parents).toEqual([was])
        // A reviewer's branch is added to only while its pull request is open.
        if (name.startsWith('inka/')) {
          expect(github.pulls.some((pull) => pull.head === name && pull.state === 'open')).toBe(true)
        }
      }
      // S3: no record line twice on a branch.
      const records = this.recordsOn(name)
      expect(new Set(records).size).toBe(records.length)
    }
    this.refs = new Map(github.refs)
    // One open pull request for a head and a base.
    const open = github.pulls.filter((pull) => pull.state === 'open').map((pull) => `${pull.head}>${pull.base}`)
    expect(new Set(open).size).toBe(open.length)
    const held = await this.ids()
    const generation = (await this.store.session()).generation
    // S5: the work a running sending sends is as it was when the sending began.
    for (const tab of this.tabs) {
      if (tab.sending !== null && !tab.closed && tab.sending.generation === generation) {
        expect(held).toEqual(tab.sending.held)
      }
    }
    // S6: what is no longer held, and was neither undone nor cleared, is on a branch.
    const published = new Set([...github.refs.keys()].flatMap((name) => this.recordsOn(name)))
    for (const [id, lines] of this.lines) {
      if (held.includes(id) || this.gone.has(id)) continue
      for (const line of lines) expect(published.has(line)).toBe(true)
    }
  }
}

async function run(seed: number, path: string, faults: boolean): Promise<World> {
  const next = random(seed)
  const world = new World(path, next)
  await world.logIn()
  world.tabs.push(await world.open(), await world.open())
  for (let step = 0; step < 16; step += 1) await world.step(faults)
  await world.finish()
  forgetProject()
  return world
}

describe('two tabs holding, undoing, sending and logging out in any order keep S1–S6', () => {
  test('onto a pull request’s branch, with nothing going wrong', async () => {
    let commits = 0
    let pauses = 0
    let raises = 0
    for (let seed = 1; seed <= 60; seed += 1) {
      const world = await run(seed, '/owner/repo/pull/1', false)
      commits += world.github.depthOf('feature') - 1
      pauses += world.pauses
      const argument = decoder.decode(world.github.filesOf('feature').get('argument/mission.inka'))
      raises += argument.split('raised_').length - 1
    }
    // The runs do send, and their writes of held work do wait: the checks above were not made on nothing.
    expect(commits).toBeGreaterThan(30)
    expect(pauses).toBeGreaterThan(100)
    // Raises are among what is sent: the argument file of the branch holds some.
    expect(raises).toBeGreaterThan(10)
  }, 120_000)

  test('onto the reviewer’s branch from `main`, with nothing going wrong', async () => {
    let branches = 0
    for (let seed = 101; seed <= 160; seed += 1) {
      const world = await run(seed, '/owner/repo/tree/main', false)
      branches += [...world.github.refs.keys()].filter((name) => name.startsWith('inka/')).length
    }
    expect(branches).toBeGreaterThan(30)
  }, 120_000)

  test('onto a pull request’s branch, with requests failing, answers lost and tabs closed', async () => {
    let commits = 0
    for (let seed = 201; seed <= 280; seed += 1) {
      const world = await run(seed, '/owner/repo/pull/1', true)
      commits += world.github.depthOf('feature') - 1
    }
    expect(commits).toBeGreaterThan(20)
  }, 180_000)

  test('onto the reviewer’s branch from `main`, with requests failing, answers lost and tabs closed', async () => {
    let branches = 0
    for (let seed = 301; seed <= 380; seed += 1) {
      const world = await run(seed, '/owner/repo/tree/main', true)
      branches += [...world.github.refs.keys()].filter((name) => name.startsWith('inka/')).length
    }
    expect(branches).toBeGreaterThan(10)
  }, 180_000)
})
