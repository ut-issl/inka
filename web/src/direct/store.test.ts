// The browser's store, on an IndexedDB with a transaction's semantics
// (`test/fakeIndexedDB.ts`; jsdom has none): the login is one record written
// whole (L1), and no write lands under another generation than its writer
// saw (L2). The store in memory the other tests use is held to the same.

import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'

import { FakeIndexedDB } from '../test/fakeIndexedDB'
import { browserStore, type Login, LoginChanged, memoryStore, SESSION, SessionAt, type Store } from './store'

const login = (account: string, access = 'ghu_1'): Login => ({
  account,
  tokens: { access, accessExpiresAt: 1, refresh: 'ghr_1', refreshExpiresAt: 2 },
  key: { privateKey: null as unknown as CryptoKey, publicKey: new Uint8Array(32) },
  certificate: `certificate of ${account}`,
})

let browser: FakeIndexedDB
beforeEach(() => {
  browser = new FakeIndexedDB()
  vi.stubGlobal('indexedDB', browser)
})
afterEach(() => {
  vi.unstubAllGlobals()
})

/** Each store a test is held to: the browser's, and the one in memory. */
const stores: [string, () => { store: Store; put: (name: string, value: unknown) => void; names: () => string[] }][] = [
  [
    'in IndexedDB',
    () => ({
      store: browserStore(),
      put: (name, value) => void browser.values.set(name, value),
      names: () => [...browser.values.keys()],
    }),
  ],
  [
    'in memory',
    () => {
      const store = memoryStore()
      return { store, put: (name, value) => void store.values.set(name, value), names: () => [...store.values.keys()] }
    },
  ],
]

describe.each(stores)('the store %s', (_name, make) => {
  test('holds no login, at generation 0, in a browser that never held one', async () => {
    expect(await make().store.session()).toEqual({ generation: 0, login: null })
  })

  test('L1: a login is one record, read back whole', async () => {
    const { store, names } = make()
    const written = await store.commit(0, () => login('github:1001'), { advance: true })
    expect(written).toEqual({ generation: 1, login: login('github:1001') })
    expect(await store.session()).toEqual(written)
    expect(names()).toEqual([SESSION])
  })

  test('L2: a write under another generation than the one held is refused, and writes nothing', async () => {
    const { store } = make()
    await store.commit(0, () => login('github:1001'), { advance: true })
    const before = await store.session()
    await expect(store.commit(0, () => login('github:2002'), { advance: true })).rejects.toBeInstanceOf(LoginChanged)
    await expect(store.commit(2, () => null, { advance: true, clear: true })).rejects.toBeInstanceOf(LoginChanged)
    expect(await store.session()).toEqual(before)
  })

  test('work kept beside the session is read back by name, and the session is not among it', async () => {
    const { store } = make()
    await store.commit(0, () => login('github:1001'), { advance: true })
    expect(await store.keep<string[]>(1, 'held:a', () => ['one'])).toEqual(['one'])
    expect(await store.kept()).toEqual(new Map([['held:a', ['one']]]))
  })

  test('L2: work is kept only under the generation its writer saw, and nothing is written otherwise', async () => {
    const { store } = make()
    await store.commit(0, () => login('github:1001'), { advance: true })
    await store.keep<string[]>(1, 'held:a', () => ['one'])
    await store.commit(1, () => login('github:2002'), { advance: true })
    await expect(store.keep<string[]>(1, 'held:a', (held) => [...(held ?? []), 'two'])).rejects.toBeInstanceOf(
      LoginChanged,
    )
    await expect(store.keep<string[]>(1, 'held:a', () => undefined)).rejects.toBeInstanceOf(LoginChanged)
    expect(await store.kept()).toEqual(new Map([['held:a', ['one']]]))
  })

  test('work kept is made of what is held when it is written: two writers both add', async () => {
    const { store } = make()
    await Promise.all([
      store.keep<string[]>(0, 'held:a', (held) => [...(held ?? []), 'one']),
      store.keep<string[]>(0, 'held:a', (held) => [...(held ?? []), 'two']),
    ])
    expect(((await store.kept()).get('held:a') as string[]).sort()).toEqual(['one', 'two'])
  })

  test('keeping nothing under a name deletes it, and keeping what is there writes nothing', async () => {
    const { store, names } = make()
    await store.keep<string[]>(0, 'held:a', () => ['one'])
    expect(await store.keep<string[]>(0, 'held:a', (held) => held)).toEqual(['one'])
    expect(await store.keep<string[]>(0, 'held:a', () => undefined)).toBeUndefined()
    expect(names()).toEqual([])
  })

  test("a login leaves the work kept as it is, and a logout deletes it in the write that starts the generation", async () => {
    const { store, names } = make()
    await store.keep<string[]>(0, 'held:a', () => ['one'])
    await store.commit(0, () => login('github:1001'), { advance: true })
    expect(await store.kept()).toEqual(new Map([['held:a', ['one']]]))
    await store.commit(1, () => null, { advance: true, clear: true })
    expect(names()).toEqual([SESSION])
  })

  test('a commit refused for what is kept writes nothing, and is asked with what is kept as it writes', async () => {
    const { store } = make()
    await store.commit(0, () => login('github:1001'), { advance: true })
    await store.keep<string[]>(1, 'held:a', () => ['one'])
    const before = await store.session()
    const seen: unknown[] = []
    await expect(
      store.commit(1, () => null, {
        advance: true,
        clear: true,
        refuse: (kept) => {
          seen.push([...kept])
          return new Error('more is held')
        },
      }),
    ).rejects.toThrow('more is held')
    expect(seen).toEqual([[['held:a', ['one']]]])
    expect(await store.session()).toEqual(before)
    expect(await store.kept()).toEqual(new Map([['held:a', ['one']]]))
  })

  test('L2: a change is made of the login held when it is written, not of one read before', async () => {
    const { store } = make()
    await store.commit(0, () => login('github:1001'), { advance: true })
    // Two writers of one generation, each changing its own part: neither undoes the other.
    await Promise.all([
      store.commit(1, (held) => held && { ...held, certificate: 'renewed' }),
      store.commit(1, (held) => held && { ...held, tokens: { ...held.tokens, access: 'ghu_2' } }),
    ])
    const { login: held } = await store.session()
    expect(held?.certificate).toBe('renewed')
    expect(held?.tokens.access).toBe('ghu_2')
  })

  test('L2: a commit that changes nothing writes nothing, and still refuses another generation', async () => {
    const { store } = make()
    await store.commit(0, () => login('github:1001'), { advance: true })
    const before = await store.session()
    const commits = browser.commits
    expect(await store.commit(1, (held) => held)).toEqual(before)
    expect(browser.commits).toBe(commits)
    expect(await store.session()).toEqual(before)
    await expect(store.commit(0, (held) => held)).rejects.toBeInstanceOf(LoginChanged)
    // A page reads the login it shows the same way: of its generation, or not at all.
    expect((await new SessionAt(store, 1).login())?.account).toBe('github:1001')
    await expect(new SessionAt(store, 0).login()).rejects.toBeInstanceOf(LoginChanged)
  })

  test('L5: a logout deletes the login and everything else, and starts a generation, in one write', async () => {
    const { store, put, names } = make()
    await store.commit(0, () => login('github:1001'), { advance: true })
    put('held:work', ['a judgement'])
    const commits = browser.commits
    expect(await store.commit(1, () => null, { advance: true, clear: true })).toEqual({ generation: 2, login: null })
    expect(names()).toEqual([SESSION])
    expect(await store.session()).toEqual({ generation: 2, login: null })
    if (make === stores[0]![1]) expect(browser.commits).toBe(commits + 1)
  })

  test('a change that throws writes nothing, and its error is the refusal', async () => {
    const { store } = make()
    await expect(
      store.commit(0, () => {
        throw new Error('no login to write')
      }),
    ).rejects.toThrow('no login to write')
    expect(await store.session()).toEqual({ generation: 0, login: null })
  })
})

describe('the store in IndexedDB', () => {
  test('L1: a write the browser gives up as it commits keeps nothing of it, and is refused', async () => {
    const store = browserStore()
    await store.commit(0, () => login('github:1001'), { advance: true })
    browser.values.set('held:work', ['a judgement'])
    browser.failNextCommit('the disk is full')
    await expect(store.commit(1, () => null, { advance: true, clear: true })).rejects.toThrow(/disk is full/)
    // Neither the clearing nor the new generation: all or none.
    expect(browser.values.get('held:work')).toEqual(['a judgement'])
    expect(await store.session()).toEqual({ generation: 1, login: login('github:1001') })
  })

  test('L1: a tab closed before its write commits leaves the login as it was', async () => {
    const store = browserStore()
    await store.commit(0, () => login('github:1001'), { advance: true })
    browser.closeTabAtNextCommit()
    void store.commit(1, () => login('github:2002'), { advance: true })
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(await browserStore().session()).toEqual({ generation: 1, login: login('github:1001') })
  })

  test('L2: of two tabs that write a login under one generation, one is kept whole and the other refused', async () => {
    const [a, b] = [browserStore(), browserStore()]
    const results = await Promise.allSettled([
      a.commit(0, () => login('github:1001'), { advance: true }),
      b.commit(0, () => login('github:2002'), { advance: true }),
    ])
    expect(results.map((result) => result.status).sort()).toEqual(['fulfilled', 'rejected'])
    expect(results.find((result) => result.status === 'rejected')).toMatchObject({
      reason: expect.any(LoginChanged) as unknown,
    })
    const session = await a.session()
    expect(session.generation).toBe(1)
    expect([login('github:1001'), login('github:2002')]).toContainEqual(session.login)
  })

  test('L2: a write begun before a logout is refused after it, though the logout cleared the store', async () => {
    const [tab, other] = [browserStore(), browserStore()]
    await tab.commit(0, () => login('github:1001'), { advance: true })
    await other.commit(1, () => null, { advance: true, clear: true })
    await expect(tab.commit(1, (held) => held && { ...held, certificate: 'renewed' })).rejects.toBeInstanceOf(
      LoginChanged,
    )
    expect(await tab.session()).toEqual({ generation: 2, login: null })
  })

  test('what is kept under the name of the session and is not one is read as no login', async () => {
    browser.values.set(SESSION, 'not a session')
    expect(await browserStore().session()).toEqual({ generation: 0, login: null })
  })
})
