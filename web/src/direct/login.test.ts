// The login of the application opened directly, held to what the design
// says of it (docs/en/design/web-ui.md, "The login in the browser"):
//
// - L1: the browser holds no login or one, written whole in one write;
// - L2: nothing begun under one generation of the login is written under
//   another, and that needs no lock;
// - L3: a tab acts on the login it loaded, and on no other;
// - L4: one tab at a time renews the tokens, and a refused request is made
//   once more;
// - L5: a logout deletes the login and starts a generation, in one write;
// - L6: another account's login replaces the record, with a key of its own.
//
// The issuer and GitHub are a stateful stand-in (`test/loginWorld.ts`), the
// store the browser's own on an IndexedDB with a transaction's semantics, and
// the core the test build, which trusts the test issuer keys. The last test
// runs two tabs' steps in many orders, with faults, and asks for L1, L2 and
// L5 after every step.

import { afterEach, beforeAll, beforeEach, describe, expect, test, vi } from 'vitest'

import type { Core } from '../model/core'
import { FakeIndexedDB } from '../test/fakeIndexedDB'
import { CONFIG, noLock, oneAtATime, Tab, World, type Asked } from '../test/loginWorld'
import { reissued } from '../test/reissue'
import { CERTIFICATE, testCore } from '../test/testCore'
import { countHeld } from './held'
import { accountOfSummary, CoreTooOld, held, logOut, LogoutRefused, MoreHeld } from './identity'
import { fingerprintOf } from './key'
import { openingState } from './login'
import { browserStore, LoginChanged, type Session, SESSION, SessionAt } from './store'
import { LoginNeeded, type Locking } from './tokens'

let core: Core
beforeAll(() => {
  core = testCore()
})

let browser: FakeIndexedDB
let world: World
/** The Web Locks of the browser, which its tabs share. */
let webLocks: Locking
beforeEach(() => {
  browser = new FakeIndexedDB()
  vi.stubGlobal('indexedDB', browser)
  world = new World(CERTIFICATE)
  webLocks = oneAtATime()
})
afterEach(() => {
  vi.unstubAllGlobals()
})

const tab = (name: string, locking: Locking = webLocks) =>
  new Tab(name, world, browserStore(), core, locking).load()

const session = () => browserStore().session()

const DAY_MS = 86_400_000

/** A request held until `release`; `arrived` settles once it is asked. */
function holding(path: string, of?: string) {
  let release!: () => void
  let arrive!: () => void
  const arrived = new Promise<void>((resolve) => {
    arrive = resolve
  })
  const released = new Promise<void>((resolve) => {
    release = resolve
  })
  const before = world.gate
  world.gate = async (asked) => {
    if (asked.path === path && (of === undefined || asked.tab === of)) {
      world.gate = before
      arrive()
      await released
    }
    await before(asked)
  }
  return { arrived, release }
}

/** Fails the next request of `path`, as a network that drops it does. */
function failing(path: string) {
  const before = world.gate
  world.gate = async (asked) => {
    if (asked.path === path) {
      world.gate = before
      throw new TypeError('the network is down')
    }
    await before(asked)
  }
}

/** L1 of `now`: a login held is one account's in every part. */
async function expectWhole(now: Session) {
  if (now.login === null) return
  const { account, tokens, key, certificate } = now.login
  const { summary } = held(core, certificate)
  expect(accountOfSummary(summary)).toBe(account)
  expect(summary.key_fingerprint).toBe(await fingerprintOf(key.publicKey))
  expect(`github:${world.access.get(tokens.access)}`).toBe(account)
}

describe('L1: the browser holds no login or one, written whole', () => {
  test('a login is written in one write, once every part of it is had', async () => {
    const a = await tab('A')
    const during: Session[] = []
    world.gate = async () => {
      during.push(await session())
    }
    const commits = browser.commits
    const finished = await a.logIn(1001)
    expect(world.asked.map((asked) => asked.path)).toEqual([
      '/github/web/token',
      '/user',
      '/challenge',
      '/certificate',
    ])
    // Nothing of it was kept while any of it was still asked for.
    expect(during).toEqual(during.map(() => ({ generation: 0, login: null })))
    expect(browser.commits).toBe(commits + 1)
    const now = await session()
    expect(now.generation).toBe(1)
    expect(finished.generation).toBe(1)
    expect(now.login?.account).toBe('github:1001')
    expect(now.login?.certificate).toBe(finished.held.certificate)
    await expectWhole(now)
    expect([...browser.values.keys()]).toEqual([SESSION])
  })

  test.each(['/github/web/token', '/user', '/challenge', '/certificate'])(
    'a login that fails at %s leaves the browser as it was',
    async (path) => {
      const a = await tab('A')
      // From no login, and from a login held.
      for (const held of [false, true]) {
        if (held) await a.logIn(1001)
        const before = await session()
        failing(path)
        await expect(a.logIn(2002)).rejects.toThrow()
        expect(await session()).toEqual(before)
      }
    },
  )

  test('a login whose write the browser gives up leaves the browser as it was', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const before = await session()
    const state = await a.begin()
    browser.failNextCommit()
    await expect(a.finish(2002, state)).rejects.toThrow(/disk is full/)
    expect(await session()).toEqual(before)
  })

  test('a certificate given for another account than the login is not written', async () => {
    const a = await tab('A')
    world.forgedAccount = 2002
    await expect(a.logIn(1001)).rejects.toThrow(/another account or key/)
    expect(await session()).toEqual({ generation: 0, login: null })
  })

  test('a certificate the core does not hold to an issuer key it trusts is not written', async () => {
    const a = await tab('A')
    world.signerSeed = 0x77
    await expect(a.logIn(1001)).rejects.toBeInstanceOf(CoreTooOld)
    expect(await session()).toEqual({ generation: 0, login: null })
  })
})

describe.each([
  ['with Web Locks', oneAtATime],
  ['with locks that exclude nothing', () => noLock],
])('L2: nothing begun under one generation is written under another, %s', (_name, locks) => {
  let locking: Locking
  beforeEach(() => {
    locking = locks()
  })

  test('a login begun before a logout in another tab writes nothing, and its code is not exchanged', async () => {
    const [a, b] = [await tab('A', locking), await tab('B', locking)]
    await b.logIn(1001)
    await a.load()
    const state = await a.begin()
    await b.logOut()
    const asked = world.asked.length
    await expect(a.finish(1001, state)).rejects.toBeInstanceOf(LoginChanged)
    expect(world.asked.length).toBe(asked)
    expect(await session()).toEqual({ generation: 2, login: null })
  })

  test.each(['/github/web/token', '/user', '/challenge', '/certificate'])(
    'a logout while a login waits at %s: the login writes nothing',
    async (path) => {
      const [a, b] = [await tab('A', locking), await tab('B', locking)]
      await b.logIn(1001)
      await a.load()
      const held = holding(path, 'A')
      const login = a.logIn(2002)
      await held.arrived
      await b.logOut()
      held.release()
      await expect(login).rejects.toBeInstanceOf(LoginChanged)
      expect(await session()).toEqual({ generation: 2, login: null })
    },
  )

  test('a login finished in another tab ends a login begun before it', async () => {
    const [a, b] = [await tab('A', locking), await tab('B', locking)]
    const held = holding('/certificate', 'A')
    const first = a.logIn(1001)
    await held.arrived
    await b.logIn(2002)
    held.release()
    await expect(first).rejects.toBeInstanceOf(LoginChanged)
    const now = await session()
    expect(now.login?.account).toBe('github:2002')
    await expectWhole(now)
  })

  test('two tabs that finish a login at once: one is kept whole, the other writes nothing', async () => {
    const [a, b] = [await tab('A', locking), await tab('B', locking)]
    const results = await Promise.allSettled([a.logIn(1001), b.logIn(2002)])
    expect(results.map((result) => result.status).sort()).toEqual(['fulfilled', 'rejected'])
    const now = await session()
    expect(now.generation).toBe(1)
    await expectWhole(now)
  })

  test.each([
    ['a logout', (b: Tab) => b.logOut()],
    ['another login', (b: Tab) => b.logIn(2002)],
  ])('tokens renewed for a login are not written after %s', async (_what, change) => {
    const [a, b] = [await tab('A', locking), await tab('B', locking)]
    await a.logIn(1001)
    await b.load()
    const held = holding('/github/web/refresh')
    const renewal = a.renewTokens()
    await held.arrived
    await change(b)
    const after = await session()
    held.release()
    await expect(renewal).rejects.toBeInstanceOf(LoginChanged)
    expect(await session()).toEqual(after)
  })

  test.each([
    ['a logout', (b: Tab) => b.logOut()],
    ['another login', (b: Tab) => b.logIn(2002)],
  ])('a certificate renewed for a login is not written after %s', async (_what, change) => {
    const [a, b] = [await tab('A', locking), await tab('B', locking)]
    await a.logIn(1001)
    await b.load()
    world.now += 25 * DAY_MS
    const held = holding('/renew')
    const renewal = a.renewCertificate()
    await held.arrived
    await change(b)
    const after = await session()
    held.release()
    await expect(renewal).rejects.toBeInstanceOf(LoginChanged)
    expect(await session()).toEqual(after)
  })

  test.each([
    ['a logout', (b: Tab) => b.logOut()],
    ['another login', (b: Tab) => b.logIn(2002)],
  ])('a renewal that fails after %s does not answer with the certificate read before', async (_what, change) => {
    const [a, b] = [await tab('A', locking), await tab('B', locking)]
    await a.logIn(1001)
    await b.load()
    world.now += 25 * DAY_MS
    // The renewal waits, and then fails, as when the issuer cannot be reached: there is nothing to write.
    let arrive!: () => void
    let fail!: () => void
    const arrived = new Promise<void>((resolve) => {
      arrive = resolve
    })
    const failed = new Promise<void>((resolve) => {
      fail = resolve
    })
    world.gate = async (asked) => {
      if (asked.path !== '/renew') return
      arrive()
      await failed
      throw new TypeError('the network is down')
    }
    const renewal = a.renewCertificate()
    await arrived
    await change(b)
    const after = await session()
    fail()
    await expect(renewal).rejects.toBeInstanceOf(LoginChanged)
    expect(await session()).toEqual(after)
  })

  test('renewed tokens and a renewed certificate, written at once, do not undo each other', async () => {
    const [a, b] = [await tab('A', locking), await tab('B', locking)]
    await a.logIn(1001)
    await b.load()
    const before = (await session()).login!
    world.now += 25 * DAY_MS
    await Promise.all([a.renewTokens(), b.renewCertificate()])
    const now = await session()
    expect(now.generation).toBe(1)
    expect(now.login?.tokens.access).not.toBe(before.tokens.access)
    expect(now.login?.certificate).not.toBe(before.certificate)
    await expectWhole(now)
  })
})

describe('L3: a tab acts on the login it loaded, and on no other', () => {
  test.each([
    ['a logout', (b: Tab) => b.logOut()],
    ['a login of the same account', (b: Tab) => b.logIn(1001)],
    ['a login of another account', (b: Tab) => b.logIn(2002)],
  ])('after %s in another tab, it reads no token, renews nothing and ends nothing', async (_what, change) => {
    const [a, b] = [await tab('A'), await tab('B')]
    await a.logIn(1001)
    await b.load()
    await change(b)
    const after = await session()
    const asked = world.asked.length
    await expect(a.begin()).rejects.toBeInstanceOf(LoginChanged)
    expect(a.storage.length).toBe(0)
    await expect(a.tokens().access()).rejects.toBeInstanceOf(LoginChanged)
    await expect(a.renewTokens()).rejects.toBeInstanceOf(LoginChanged)
    await expect(a.renewCertificate()).rejects.toBeInstanceOf(LoginChanged)
    await expect(openingState(a.of, new SessionAt(a.store, a.generation))).rejects.toBeInstanceOf(LoginChanged)
    await expect(a.logOut()).rejects.toBeInstanceOf(LoginChanged)
    await expect(a.logOut(true)).rejects.toBeInstanceOf(LoginChanged)
    // Nothing was asked of the issuer, the key was not stopped, and nothing was cleared.
    expect(world.asked.length).toBe(asked)
    expect(world.stopped.size).toBe(0)
    expect(await session()).toEqual(after)
  })
})

describe('L4: one tab at a time renews the tokens', () => {
  test('they are used as they are while the access token lasts', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const asked = world.asked.length
    expect(await a.tokens().access()).toBe((await session()).login?.tokens.access)
    expect(world.asked.length).toBe(asked)
  })

  test('they are renewed through the issuer as the access token nears its end, in the same login', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const before = (await session()).login!
    world.now += 28_800_000 - 60_000
    const access = await a.tokens().access()
    expect(access).not.toBe(before.tokens.access)
    const now = await session()
    expect(now.generation).toBe(1)
    expect(now.login?.tokens.access).toBe(access)
    expect(now.login?.key).toBe(before.key)
    await expectWhole(now)
  })

  test('two tabs that renew at once spend the refresh token once, and both use what one of them got', async () => {
    const [a, b] = [await tab('A'), await tab('B')]
    await a.logIn(1001)
    await b.load()
    const [first, second] = await Promise.all([a.renewTokens(), b.renewTokens()])
    expect(first).toBe(second)
    expect(world.asked.filter((asked) => asked.path === '/github/web/refresh')).toHaveLength(1)
    expect(world.respent).toBe(0)
    expect((await session()).login?.tokens.access).toBe(first)
  })

  test('a request refused with a token is made once more with the renewed one', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const old = (await session()).login!.tokens.access
    const made: string[] = []
    const response = await a.tokens().authorized(async (token) => {
      made.push(token)
      return new Response(null, { status: token === old ? 401 : 200 })
    })
    expect(response.status).toBe(200)
    expect(made).toEqual([old, (await session()).login?.tokens.access])
    // Refused again, it is not made a third time.
    let calls = 0
    const again = await a.tokens().authorized(async () => {
      calls += 1
      return new Response(null, { status: 401 })
    })
    expect(again.status).toBe(401)
    expect(calls).toBe(2)
  })

  test('the login is over once the refresh token has expired or GitHub no longer takes it', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const before = await session()
    world.refresh.clear()
    await expect(a.renewTokens()).rejects.toBeInstanceOf(LoginNeeded)
    world.now += 15_811_200_000
    await expect(a.tokens().access()).rejects.toBeInstanceOf(LoginNeeded)
    // Nothing is deleted for that: the page asks for a login again.
    expect(await session()).toEqual(before)
    const visitor = await tab('V')
    await visitor.logOut()
    await expect(visitor.tokens().access()).rejects.toBeInstanceOf(LoginNeeded)
  })
})

describe('L5: a logout deletes the login and starts a generation, in one write', () => {
  test('the login, the key, the certificate and the work not sent are gone at once', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    browser.values.set('held:work', ['a judgement'])
    const commits = browser.commits
    expect(await a.logOut()).toEqual({ generation: 2 })
    expect(browser.commits).toBe(commits + 1)
    expect([...browser.values.keys()]).toEqual([SESSION])
    expect(await session()).toEqual({ generation: 2, login: null })
    expect(world.asked.some((asked) => asked.path === '/stop')).toBe(false)
  })

  test('the work held for every branch and user goes with it, when the user was told how much', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    await a.hold()
    await a.hold()
    browser.values.set('held:another/branch:someone', { base: 'tip', items: [{ id: 'x' }] })
    expect(countHeld(await browserStore().kept())).toBe(3)
    expect(await a.logOut(false, 3)).toEqual({ generation: 2 })
    expect([...browser.values.keys()]).toEqual([SESSION])
  })

  test('it deletes no more work than the user was told of: nothing is cleared, and the key is not stopped', async () => {
    const [a, b] = [await tab('A'), await tab('B')]
    await a.logIn(1001)
    await b.load()
    await a.hold()
    const told = countHeld(await browserStore().kept())
    // Another tab holds one more after the user was asked.
    await b.hold()
    const before = await session()
    const refused = await a.logOut(true, told).catch((error: unknown) => error)
    expect(refused).toBeInstanceOf(MoreHeld)
    expect((refused as MoreHeld).held).toBe(2)
    expect((refused as MoreHeld).stop).toBeUndefined()
    expect(world.asked.some((asked) => asked.path === '/stop')).toBe(false)
    expect(await session()).toEqual(before)
    expect(countHeld(await browserStore().kept())).toBe(2)
  })

  test('work held while the issuer stops the key is not deleted either, and how the stop went is said', async () => {
    const [a, b] = [await tab('A'), await tab('B')]
    await a.logIn(1001)
    await b.load()
    await a.hold()
    const before = await session()
    const stop = holding('/stop', 'A')
    const logout = a.logOut(true, 1).catch((error: unknown) => error)
    await stop.arrived
    // The count was right when the issuer was asked; one more is held before the write that clears.
    await b.hold()
    stop.release()
    const refused = await logout
    expect(refused).toBeInstanceOf(MoreHeld)
    expect((refused as MoreHeld).held).toBe(2)
    expect((refused as MoreHeld).stop).toEqual({})
    expect(world.stopped.size).toBe(1)
    expect(await session()).toEqual(before)
    expect(countHeld(await browserStore().kept())).toBe(2)
  })

  test('a logout the browser gives up as it commits deletes nothing', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    browser.values.set('held:work', ['a judgement'])
    const before = await session()
    browser.failNextCommit()
    await expect(a.logOut()).rejects.toThrow(/disk is full/)
    expect(await session()).toEqual(before)
    expect(browser.values.get('held:work')).toEqual(['a judgement'])
  })

  test("on a device that is not the user's, the login's key is stopped first, with the login's token", async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const { tokens, key } = (await session()).login!
    const fingerprint = await fingerprintOf(key.publicKey)
    expect(await a.logOut(true)).toEqual({ generation: 2 })
    expect(world.asked.at(-1)).toEqual({
      tab: 'A',
      path: '/stop',
      body: { login: { provider: 'github-web', access_token: tokens.access }, key_fingerprint: fingerprint },
    })
    expect(world.stopped).toEqual(new Set([fingerprint]))
    expect(await session()).toEqual({ generation: 2, login: null })
  })

  test.each<[string, (world: World) => void, RegExp]>([
    ['the issuer cannot be reached', () => failing('/stop'), /could not be reached/],
    ['the issuer refuses', (w) => w.certified.clear(), /not_your_key/],
    ['the login to GitHub cannot be renewed', (w) => void (w.now += 15_811_200_000), /expired/],
  ])('the browser is cleared though the key could not be stopped: %s', async (_why, arrange, message) => {
    const a = await tab('A')
    await a.logIn(1001)
    arrange(world)
    const result = await a.logOut(true)
    expect(result.generation).toBe(2)
    expect(result.stopFailure).toMatch(message)
    expect(world.stopped.size).toBe(0)
    expect(await session()).toEqual({ generation: 2, login: null })
  })

  test('L4: a stop the issuer refuses the token for is asked once more with the renewed token', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const { tokens, key } = (await session()).login!
    // GitHub no longer takes the access token, though it has not expired.
    world.access.delete(tokens.access)
    expect(await a.logOut(true)).toEqual({ generation: 2 })
    const stops = world.asked.filter((asked) => asked.path === '/stop')
    expect(stops).toHaveLength(2)
    const used = stops.map((asked) => (asked.body as { login: { access_token: string } }).login.access_token)
    expect(used[0]).toBe(tokens.access)
    expect(used[1]).not.toBe(tokens.access)
    expect(world.stopped).toEqual(new Set([await fingerprintOf(key.publicKey)]))
    expect(await session()).toEqual({ generation: 2, login: null })
  })

  test('L4: a stop refused with the renewed token too is not asked a third time, and is a stop that failed', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    world.gate = async (asked) => {
      if (asked.path === '/stop') world.access.clear()
    }
    const result = await a.logOut(true)
    expect(result.stopFailure).toMatch(/login_refused/)
    expect(world.asked.filter((asked) => asked.path === '/stop')).toHaveLength(2)
    expect(world.stopped.size).toBe(0)
    expect(await session()).toEqual({ generation: 2, login: null })
  })

  test.each<[string, (world: World) => void, object]>([
    ['stopped the key', () => undefined, {}],
    ['refused to stop it', (w) => w.certified.clear(), { failure: expect.stringMatching(/not_your_key/) as unknown }],
  ])(
    'L3: a logout refused after the issuer %s still says how the stop went, and clears nothing',
    async (_how, arrange, stop) => {
      const [a, b] = [await tab('A'), await tab('B')]
      await a.logIn(1001)
      await b.load()
      arrange(world)
      const held = holding('/stop', 'A')
      const logout = a.logOut(true)
      await held.arrived
      // Another tab logs out meanwhile: the logout of the login A shows is refused.
      await b.logOut()
      const after = await session()
      held.release()
      const refusal = await logout.catch((error: unknown) => error)
      expect(refusal).toBeInstanceOf(LogoutRefused)
      expect(refusal).toBeInstanceOf(LoginChanged)
      expect((refusal as LogoutRefused).stop).toEqual(stop)
      expect(await session()).toEqual(after)
    },
  )

  test('a logout needs no core', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const { config, fetcher, now, locking } = a.of
    expect(await logOut({ config, fetcher, now, locking }, new SessionAt(a.store, a.generation), true)).toEqual({
      generation: 2,
    })
    expect(world.stopped.size).toBe(1)
  })

  test('the issuer must name the key it stopped', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const answering = a.of.fetcher
    a.of.fetcher = (async (input: RequestInfo | URL, init?: RequestInit) =>
      new URL(String(input)).pathname === '/stop'
        ? new Response(JSON.stringify({ row: { kind: 'stop', key_fingerprint: 'SHA256:another' } }), {
            headers: { 'Content-Type': 'application/json' },
          })
        : answering(input, init)) as typeof fetch
    expect((await a.logOut(true)).stopFailure).toMatch(/did not say it stopped this browser's key SHA256:/)
    expect(await session()).toEqual({ generation: 2, login: null })
  })

  test('with no login, there is no key to stop, and the browser is cleared', async () => {
    const a = await tab('A')
    browser.values.set('held:work', ['a judgement'])
    expect(await a.logOut(true)).toEqual({ generation: 1, stopFailure: 'this browser holds no key to stop' })
    expect([...browser.values.keys()]).toEqual([SESSION])
  })
})

describe("L6: another account's login replaces the record, with a key of its own", () => {
  test('a login of the same account keeps its key, and starts a generation', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const before = (await session()).login!
    await a.logIn(1001)
    const now = await session()
    expect(now.generation).toBe(2)
    expect(now.login?.key).toBe(before.key)
    expect(now.login?.tokens.access).not.toBe(before.tokens.access)
    await expectWhole(now)
  })

  test('a login of another account gets a new key, and the first key is never certified for it', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const first = (await session()).login!
    const firstKey = await fingerprintOf(first.key.publicKey)
    await a.logIn(2002)
    const now = await session()
    expect(now.login?.account).toBe('github:2002')
    const secondKey = await fingerprintOf(now.login!.key.publicKey)
    expect(secondKey).not.toBe(firstKey)
    expect(world.certified.get(firstKey)).toEqual(new Set([1001]))
    expect(world.certified.get(secondKey)).toEqual(new Set([2002]))
    // Nothing of the first login is left beside the second.
    expect(now.login?.tokens).not.toEqual(first.tokens)
    await expectWhole(now)
  })

  test('a key its owner stopped is replaced by a new one, in the same login', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const stoppedKey = await fingerprintOf((await session()).login!.key.publicKey)
    world.stopped.add(stoppedKey)
    await a.logIn(1001)
    const now = await session()
    expect(await fingerprintOf(now.login!.key.publicKey)).not.toBe(stoppedKey)
    expect(world.asked.filter((asked) => asked.path === '/certificate')).toHaveLength(3)
    await expectWhole(now)
  })
})

describe('H: the work held and not sent', () => {
  test('H1: is held and undone only under the login the tab shows', async () => {
    const [a, b] = [await tab('A'), await tab('B')]
    await a.logIn(1001)
    await b.load()
    const first = await b.hold()
    await a.logOut(false)
    await a.logIn(1001)
    // B still shows the login before the logout: it holds nothing, and undoes nothing.
    await expect(b.hold()).rejects.toBeInstanceOf(LoginChanged)
    await expect(b.undoLast()).rejects.toBeInstanceOf(LoginChanged)
    expect(first).toBeDefined()
    expect(countHeld(await browserStore().kept())).toBe(0)
  })

  test.each([
    ['a logout', async (a: Tab) => void (await a.logOut(false, 1))],
    ["another account's login", async (a: Tab) => void (await a.logIn(2002))],
  ])('H1: %s between what a tab read and its write of held work: the write itself is refused', async (_what, change) => {
    const [a, b] = [await tab('A'), await tab('B')]
    await a.logIn(1001)
    await b.load()
    await b.hold()
    // B has read the login and what is held, and is about to write.
    for (const act of [() => b.hold(), () => b.undoLast()]) {
      await b.load()
      const paused = holding('local:pause', 'B')
      const writing = act()
      await paused.arrived
      await change(a)
      const before = await browserStore().kept()
      paused.release()
      await expect(writing).rejects.toBeInstanceOf(LoginChanged)
      expect(await browserStore().kept()).toEqual(before)
      // The login is A's again, with one item held, for the next write.
      await a.logOut(false, countHeld(before))
      await a.logIn(1001)
      await a.hold()
    }
  })

  test('H2: of two tabs that hold on what they both read, one holds and the other is told it changed', async () => {
    const [a, b] = [await tab('A'), await tab('B')]
    await a.logIn(1001)
    await b.load()
    const held = await Promise.all([a.hold(), b.hold()])
    expect(held.filter((id) => id !== undefined)).toHaveLength(1)
    expect(countHeld(await browserStore().kept())).toBe(1)
  })

  test("H3: another account's login leaves it as it is, under its own approver", async () => {
    const a = await tab('A')
    await a.logIn(1001)
    await a.hold()
    const name = (await a.heldName())!
    const before = (await browserStore().kept()).get(name)
    await a.logIn(2002)
    expect((await browserStore().kept()).get(name)).toEqual(before)
    expect(await a.heldName()).not.toBe(name)
    // What the new account holds is beside it, not in it.
    await a.hold()
    expect((await browserStore().kept()).get(name)).toEqual(before)
    expect(countHeld(await browserStore().kept())).toBe(2)
  })
})

describe('the certificate of the login', () => {
  test('is renewed with the login key alone when fewer than 7 days are left', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const before = (await session()).login!
    expect((await a.renewCertificate())?.certificate).toBe(before.certificate)
    world.now += 25 * DAY_MS
    const asked = world.asked.length
    const renewed = await a.renewCertificate()
    expect(world.asked.slice(asked).map((request) => request.path)).toEqual(['/challenge', '/renew'])
    expect(world.asked.at(-1)?.body).toMatchObject({ certificate: before.certificate })
    expect(JSON.stringify(world.asked.at(-1)?.body)).not.toContain(before.tokens.access)
    const now = await session()
    expect(now.login?.certificate).toBe(renewed?.certificate)
    expect(now.login?.certificate).not.toBe(before.certificate)
    expect(now.login?.key).toBe(before.key)
    await expectWhole(now)
  })

  test.each<[string, (world: World, key: string) => void]>([
    ['the issuer refuses', (w, key) => void w.stopped.add(key)],
    [
      'the issuer cannot be reached',
      (w) => {
        w.gate = async (asked) => {
          if (asked.path === '/renew') throw new TypeError('the network is down')
        }
      },
    ],
    ['the renewed one is for another account', (w) => void (w.forgedAccount = 2002)],
  ])('is used to its end, and replaced by nothing, when %s', async (_why, arrange) => {
    const a = await tab('A')
    await a.logIn(1001)
    const before = await session()
    arrange(world, await fingerprintOf(before.login!.key.publicKey))
    world.now += 25 * DAY_MS
    expect((await a.renewCertificate())?.certificate).toBe(before.login?.certificate)
    expect(await session()).toEqual(before)
    // Past its end the user logs in again; nothing is deleted for that.
    world.now += 6 * DAY_MS
    expect(await a.renewCertificate()).toBeUndefined()
    expect(await session()).toEqual(before)
    expect(await openingState(a.of, new SessionAt(a.store, a.generation))).toMatchObject({ status: 'login-again' })
  })

  test('renewed under an issuer key newer than the page, is used to its end, then asks for a reload', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const before = await session()
    world.signerSeed = 0x77
    world.now += 25 * DAY_MS
    expect((await a.renewCertificate())?.certificate).toBe(before.login?.certificate)
    expect(await session()).toEqual(before)
    // Past its end, a reload has the core that reads the renewed one; nothing is deleted.
    world.now += 6 * DAY_MS
    await expect(a.renewCertificate()).rejects.toBeInstanceOf(CoreTooOld)
    expect(await session()).toEqual(before)
    expect(await openingState(a.of, new SessionAt(a.store, a.generation))).toEqual({ status: 'reload' })
    expect(await session()).toEqual(before)
  })

  test('written by a newer page under an issuer key this page does not trust, asks for a reload', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    // A tab with the newer core renewed: its certificate is in the login.
    world.signerSeed = 0x77
    world.now += 25 * DAY_MS
    const login = (await session()).login!
    const newer = await world.renewed(login.certificate)
    await browserStore().commit(a.generation, (now) => now && { ...now, certificate: newer })
    const before = await session()
    await expect(a.renewCertificate()).rejects.toBeInstanceOf(CoreTooOld)
    expect(await openingState(a.of, new SessionAt(a.store, a.generation))).toEqual({ status: 'reload' })
    expect(await session()).toEqual(before)
  })

  test('of an issuer key the core trusts that does not verify asks for a login again, not a reload', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const login = (await session()).login!
    // An inverted validity fails in the core as an unknown issuer does, by the same message.
    const from = Math.floor(world.now / 1000)
    const invalid = await reissued(CERTIFICATE, login.key.publicKey, login.account, { validity: [from, from - 1] })
    expect(() => core.certificateSummary(invalid)).toThrow(/under any of the issuer keys inka trusts/)
    await browserStore().commit(a.generation, (now) => now && { ...now, certificate: invalid })
    expect(await a.renewCertificate()).toBeUndefined()
    expect(await openingState(a.of, new SessionAt(a.store, a.generation))).toMatchObject({ status: 'login-again' })
  })

  test('the core names the failure of an unknown issuer key, and no other', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const login = (await session()).login!
    const nameOf = (certificate: string) => {
      try {
        core.certificateSummary(certificate)
        return 'none'
      } catch (error) {
        return (error as Error).name
      }
    }
    const unknown = await reissued(CERTIFICATE, login.key.publicKey, login.account, { signerSeed: 0x77 })
    const from = Math.floor(world.now / 1000)
    const invalid = await reissued(CERTIFICATE, login.key.publicKey, login.account, { validity: [from, from - 1] })
    expect(nameOf(login.certificate)).toBe('none')
    expect(nameOf(unknown)).toBe('UnknownIssuerKey')
    expect(nameOf(invalid)).toBe('Error')
    expect(nameOf('not a certificate')).toBe('Error')
  })

  test('that does not read as a certificate at all asks for a login again, not a reload', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    await browserStore().commit(a.generation, (now) => now && { ...now, certificate: 'not a certificate' })
    expect(await a.renewCertificate()).toBeUndefined()
    expect(await openingState(a.of, new SessionAt(a.store, a.generation))).toMatchObject({ status: 'login-again' })
  })

  test('is not used past its end when the issuer answers after it, by the clock then', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    world.now += 30 * DAY_MS - 60_000
    const before = world.gate
    world.gate = async (asked: Asked) => {
      if (asked.path === '/renew') {
        world.now += 120_000
        throw new TypeError('the network is down')
      }
      await before(asked)
    }
    expect(await a.renewCertificate()).toBeUndefined()
  })

  test('is renewed while the login is younger than 90 days, then used to its end, then the user logs in', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const day = (await a.renewCertificate())!.summary.logged_in
    // Renewed on days 25, 50 and 75: each renewal keeps the day of the login.
    for (let renewals = 1; renewals <= 3; renewals += 1) {
      world.now += 25 * DAY_MS
      const renewed = await a.renewCertificate()
      expect(renewed?.summary.logged_in).toBe(day)
      expect(world.asked.filter((asked) => asked.path === '/renew')).toHaveLength(renewals)
    }
    // Day 100: the login is 90 days old or more. What is held is used, and not renewed.
    world.now += 25 * DAY_MS
    const asked = world.asked.length
    expect((await a.renewCertificate())?.certificate).toBe((await session()).login?.certificate)
    // Day 106: it has ended, and the user logs in again.
    world.now += 6 * DAY_MS
    expect(await a.renewCertificate()).toBeUndefined()
    expect(world.asked.length).toBe(asked)
  })
})

describe('the page as it opens', () => {
  const opening = (a: Tab) => openingState(a.of, new SessionAt(a.store, a.generation))

  test('is read-only for a visitor, and where no review app is set up', async () => {
    const a = await tab('A')
    expect(await opening(a)).toEqual({ status: 'visitor' })
    a.of.config = { ...CONFIG, githubClientId: '' }
    expect(await opening(a)).toEqual({ status: 'unavailable' })
  })

  test('is signed in with the certificate of the login, renewed first when it is due', async () => {
    const a = await tab('A')
    const finished = await a.logIn(1001)
    expect(await opening(a)).toEqual({ status: 'signed-in', held: finished.held })
    world.now += 25 * DAY_MS
    const state = await opening(a)
    expect(state).toMatchObject({ status: 'signed-in' })
    expect(state).not.toEqual({ status: 'signed-in', held: finished.held })
  })

  test('asks for a login again once the login to GitHub has expired, and deletes nothing', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    const before = await session()
    world.now = before.login!.tokens.refreshExpiresAt
    const asked = world.asked.length
    expect(await opening(a)).toEqual({ status: 'login-again', reason: 'the login to GitHub has expired' })
    expect(world.asked.length).toBe(asked)
    expect(await session()).toEqual(before)
  })

  test('says the clock is behind when the certificate is not valid yet', async () => {
    const a = await tab('A')
    await a.logIn(1001)
    world.now -= 3_600_000
    expect(await opening(a)).toMatchObject({ status: 'clock-behind' })
  })
})

// A small generator of the same numbers for the same seed (mulberry32).
function numbers(seed: number): () => number {
  let state = seed >>> 0
  return () => {
    state = (state + 0x6d2b79f5) >>> 0
    let t = state
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296
  }
}

const STEPS = [
  'login 1001',
  'login 2002',
  'renew tokens',
  'renew certificate',
  'log out',
  'stop and log out',
  'hold',
  'hold',
  'undo',
] as const

/** What one run of two tabs did, for the test to see that the runs were not all alike. */
interface Seen {
  logins: number
  logouts: number
  renewals: number
  refusals: number
  failures: number
  closed: number
  holds: number
  undone: number
  asked: number
}

/**
 * Two tabs of one browser each do a few steps; the requests they make are
 * answered one at a time in an order `seed` picks, and, with `faults`, some
 * fail and some are never answered because their tab was closed. After every
 * request, what the browser holds is held to L1, L2 and L5, and the work held
 * and not sent to H1 (none of it was held under a login a later logout
 * ended), H3 (each item is under its account) and H4 (no logout deleted more
 * than it was told). A tab pauses between what it read and its write of held
 * work, so the other tab can come between.
 */
async function interleaved(seed: number, faults: boolean, seen: Seen): Promise<void> {
  const random = numbers(seed)
  const pick = <T>(of: readonly T[]) => of[Math.floor(random() * of.length)]!
  const locking = oneAtATime()
  // Certificates of 6 days are always due for a renewal.
  world.validDays = 6
  const tabs = await Promise.all(['A', 'B'].map((name) => tab(name, locking)))
  const plans = tabs.map(() => Array.from({ length: 6 }, () => pick(STEPS)))
  const waiting: { asked: Asked; answer: () => void; fail: (error: Error) => void }[] = []
  world.gate = (asked) =>
    new Promise<void>((answer, fail) => {
      waiting.push({ asked, answer, fail })
    })
  const closed = new Set<string>()
  const done = new Set<string>()
  // What the browser must hold at a generation, once a step said what it started.
  const started = new Map<number, string | null>()
  // The generation each judgement was held under, by its id.
  const heldAt = new Map<string, number>()
  // The ids held as the steps that ended say: held, not undone, not logged out of.
  const ledger = new Set<string>()
  // The account each judgement was held for, by its id.
  const accountOf = new Map<string, string>()
  const accountIn = (name: string | undefined) => (name ?? '').split(':').slice(-2).join(':')

  const step = async (of: Tab, what: (typeof STEPS)[number]) => {
    switch (what) {
      case 'login 1001':
      case 'login 2002': {
        const finished = await of.logIn(Number(what.split(' ')[1]))
        started.set(finished.generation, `github:${what.split(' ')[1]}`)
        seen.logins += 1
        return
      }
      case 'renew tokens':
        await of.renewTokens()
        seen.renewals += 1
        return
      case 'renew certificate':
        if ((await of.renewCertificate()) !== undefined) seen.renewals += 1
        return
      case 'hold': {
        const under = of.generation
        const account = accountIn(await of.heldName())
        const id = await of.hold()
        if (id === undefined) return
        heldAt.set(id, under)
        accountOf.set(id, account)
        ledger.add(id)
        seen.holds += 1
        return
      }
      case 'undo': {
        const account = accountIn(await of.heldName())
        const left = await of.undoLast()
        if (left === undefined) return
        // Of the account's ids, only those left are held.
        for (const id of [...ledger]) {
          if (accountOf.get(id) === account && !left.includes(id)) ledger.delete(id)
        }
        seen.undone += 1
        return
      }
      default: {
        // The user is asked again each time more is held than they were told.
        for (;;) {
          try {
            const result = await of.logOut(what === 'stop and log out')
            started.set(result.generation, null)
            ledger.clear()
            seen.logouts += 1
            return
          } catch (error) {
            if (!(error instanceof MoreHeld)) throw error
            seen.asked += 1
          }
        }
      }
    }
  }
  tabs.forEach((of, index) => {
    void (async () => {
      for (const what of plans[index]!) {
        if (closed.has(of.name)) return
        try {
          await step(of, what)
        } catch (error) {
          if (closed.has(of.name)) return
          if (error instanceof LoginChanged) {
            // The page asks for a reload, and the user reloads it.
            seen.refusals += 1
            await of.load()
          } else {
            seen.failures += 1
          }
        }
      }
      done.add(of.name)
    })()
  })

  let generation = 0
  const identities = new Map<number, string | null>()
  const check = async () => {
    const now = await session()
    // L1: a login held is whole, and one account's.
    await expectWhole(now)
    // L2: the generation only grows, and what a generation holds is one login's or none's for good.
    expect(now.generation).toBeGreaterThanOrEqual(generation)
    generation = now.generation
    const identity =
      now.login === null ? null : `${now.login.account} ${await fingerprintOf(now.login.key.publicKey)}`
    if (identities.has(now.generation)) expect(identity).toBe(identities.get(now.generation))
    identities.set(now.generation, identity)
    // L5, L6: a generation a logout started holds no login; one a login started holds that account's.
    if (started.has(now.generation)) expect(now.login?.account ?? null).toBe(started.get(now.generation))
    // L4: no refresh token is spent twice.
    expect(world.respent).toBe(0)
    // H4: no logout deleted more held items than it was told.
    expect(world.broken).toEqual([])
    // H1: nothing is held that was held under a generation a logout has ended since.
    const logouts = [...started].filter(([, account]) => account === null).map(([at]) => at)
    const lastLogout = logouts.filter((at) => at <= now.generation).reduce((a, b) => Math.max(a, b), 0)
    for (const [name, value] of await browserStore().kept()) {
      for (const item of (value as { items: { id: string }[] }).items) {
        const under = heldAt.get(item.id)
        if (under !== undefined) expect(under, `${item.id} under ${name}`).toBeGreaterThanOrEqual(lastLogout)
        // H3: it is held under the account that was logged in when it was held.
        const account = accountOf.get(item.id)
        if (account !== undefined) expect(name.endsWith(`:${account}`)).toBe(true)
      }
    }
  }

  const idle = () => tabs.every((of) => done.has(of.name) || closed.has(of.name))
  for (;;) {
    for (let turns = 0; waiting.length === 0 && !idle(); turns += 1) {
      if (turns > 5000) throw new Error(`seed ${seed}: the tabs neither ask nor end (${plans.join(' | ')})`)
      await new Promise((resolve) => setTimeout(resolve, 0))
    }
    if (waiting.length === 0) break
    const [request] = waiting.splice(Math.floor(random() * waiting.length), 1)
    const fault = faults ? random() : 1
    if (closed.has(request!.asked.tab)) {
      // Its tab is gone: the request is never answered.
    } else if (fault < 0.06) {
      closed.add(request!.asked.tab)
      tabs.find((of) => of.name === request!.asked.tab)!.closeNow()
      seen.closed += 1
    } else if (fault < 0.16) {
      request!.fail(new TypeError('the network is down'))
    } else {
      request!.answer()
    }
    await new Promise((resolve) => setTimeout(resolve, 0))
    await check()
  }
  await check()
  // With no tab closed in the middle of a step, what is held is what the steps say they left held.
  if (closed.size === 0) {
    const held = [...(await browserStore().kept()).values()].flatMap((value) =>
      (value as { items: { id: string }[] }).items.map((item) => item.id),
    )
    expect(held.sort()).toEqual([...ledger].sort())
  }
}

describe('the tabs of the tests', () => {
  test('a tab that was closed reads and writes nothing afterwards, whatever it was doing', async () => {
    const [a, b] = [await tab('A'), await tab('B')]
    await a.logIn(1001)
    await b.load()
    const before = await session()
    // It is closed while the issuer is asked to stop the key; the answer comes afterwards, as that of a
    // request that only timed out would, and the logout would go on to clear the browser.
    const held = holding('/stop', 'A')
    void a.logOut(true).catch(() => undefined)
    await held.arrived
    a.closeNow()
    held.release()
    await new Promise((resolve) => setTimeout(resolve, 30))
    expect(await session()).toEqual(before)
    // The other tab goes on.
    expect((await b.renewTokens()).startsWith('ghu_')).toBe(true)
  })
})

describe('two tabs, their steps in many orders', () => {
  const none = (): Seen => ({
    logins: 0,
    logouts: 0,
    renewals: 0,
    refusals: 0,
    failures: 0,
    closed: 0,
    holds: 0,
    undone: 0,
    asked: 0,
  })

  test('L1, L2, L5 and H1, H3, H4 hold after every step, whatever the order', async () => {
    const seen = none()
    for (let seed = 1; seed <= 200; seed += 1) {
      browser = new FakeIndexedDB()
      vi.stubGlobal('indexedDB', browser)
      world = new World(CERTIFICATE)
      await interleaved(seed, false, seen)
    }
    // The runs did log in, log out, renew, and refuse writes of an older login.
    expect(seen.logins).toBeGreaterThan(50)
    expect(seen.logouts).toBeGreaterThan(50)
    expect(seen.renewals).toBeGreaterThan(50)
    expect(seen.refusals).toBeGreaterThan(50)
    // They held work, undid some, and a logout was asked again for work held meanwhile.
    expect(seen.holds).toBeGreaterThan(50)
    expect(seen.undone).toBeGreaterThan(5)
    expect(seen.asked).toBeGreaterThan(0)
  }, 120_000)

  test('they hold too when a request fails, or its tab is closed before the answer', async () => {
    const seen = none()
    for (let seed = 1001; seed <= 1200; seed += 1) {
      browser = new FakeIndexedDB()
      vi.stubGlobal('indexedDB', browser)
      world = new World(CERTIFICATE)
      await interleaved(seed, true, seen)
    }
    expect(seen.logins).toBeGreaterThan(30)
    expect(seen.failures).toBeGreaterThan(30)
    expect(seen.closed).toBeGreaterThan(30)
    expect(seen.refusals).toBeGreaterThan(30)
  }, 120_000)
})
