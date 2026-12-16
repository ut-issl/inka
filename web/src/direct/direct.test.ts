// The application opened directly: its settings, the login with PKCE, the
// tokens and their renewal, the browser's key and its certificate, and
// logging out — the issuer played by a stubbed `fetch`, the core the test
// build of `crate/inka-core-wasm`, which trusts the test issuer keys.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { afterEach, beforeAll, describe, expect, test, vi } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import type { Core } from '../model/core'
import { CONFIG_TIMEOUT_MS, directConfig, parseConfig, type DirectConfig } from './config'
import { CoreTooOld, due, issue, LoginChanged, logOut, renewIfDue, type Held, type Summary } from './identity'
import { ISSUER_TIMEOUT_MS, IssuerError, post } from './issuer'
import { fingerprintOf } from './key'
import { beginLogin, finishLogin, openingState, returnToOf, signedInAt } from './login'
import { authorizeUrl, challengeOf, keepPending, takePending } from './pkce'
import { generationOf, LoggedOut, memoryStore, NAMES, type Store } from './store'
import { keyOfLine, type Reissue, reissued } from '../test/reissue'
import { LoginNeeded, NoWebLocks, TokenKeeper, webLocks, type Locking } from './tokens'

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
})

const CONFIG: DirectConfig = {
  issuer: 'https://issuer.example',
  githubClientId: 'Iv23liReview',
  origin: 'https://app.example',
}

/** The answer of GitHub's `GET /user` for the account of the test certificate. */
const USER_1001 = () => json(200, { id: 1001, login: 'iwata' })

/**
 * A `fetch` that answers each path of the issuer with `answers[path]`, and
 * keeps what it was asked; GitHub's `GET /user` is answered with `user`,
 * the account of the test certificate unless given, and not kept.
 */
function issuer(
  answers: Record<string, (body: unknown) => [number, unknown] | Promise<[number, unknown]>>,
  user: () => Response = USER_1001,
) {
  const asked: { path: string; body: unknown }[] = []
  const fetcher = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input))
    if (url.origin === 'https://api.github.com' && url.pathname === '/user') return user()
    const path = url.pathname
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    asked.push({ path, body })
    const answer = answers[path]
    const [status, json] = answer ? await answer(body) : [404, { error: 'not_found', message: 'no route' }]
    return new Response(JSON.stringify(json), { status, headers: { 'Content-Type': 'application/json' } })
  }) as typeof fetch
  return { fetcher, asked }
}

/**
 * The issuer's answer to `POST /certificate`: the test certificate given
 * again to the key asked for, for `account`, as the issuer certifies the
 * key it is sent.
 */
const certifying =
  (account = 'github:1001') =>
  async (body: unknown): Promise<[number, unknown]> => [
    200,
    { certificate: await reissued(CERTIFICATE, keyOfLine((body as { public_key: string }).public_key), account) },
  ]

/** The public key the browser keeps. */
const publicKeyOf = async (store: Store) => (await store.get<{ publicKey: Uint8Array }>(NAMES.key))!.publicKey

/** Whether the certificate kept is of the key kept, so that the two can be used together. */
async function certificateOfKeptKey(store: Store): Promise<boolean> {
  const certificate = await store.get<string>(NAMES.certificate)
  const key = await store.get<{ publicKey: Uint8Array }>(NAMES.key)
  if (certificate === undefined || key === undefined) return false
  const summary = JSON.parse(core.certificateSummary(certificate)) as Summary
  return summary.key_fingerprint === (await fingerprintOf(key.publicKey))
}

const tokensAnswer = (access: string, refresh: string) => () =>
  [200, { access_token: access, expires_in: 28_800, refresh_token: refresh, refresh_token_expires_in: 15_811_200 }] as [
    number,
    unknown,
  ]

/** Runs at once, as a browser without Web Locks does. */
const noLock: Locking = (_name, act) => act()

/** Runs one act at a time for each name, as Web Locks do across the tabs of an origin. */
function oneAtATime(): Locking {
  const tails = new Map<string, Promise<unknown>>()
  return <T>(name: string, act: () => Promise<T>): Promise<T> => {
    const run = (tails.get(name) ?? Promise.resolve()).then(act, act)
    tails.set(
      name,
      run.catch(() => undefined),
    )
    return run
  }
}

/** A promise and the function that settles it. */
function gate(): { opened: Promise<void>; open: () => void } {
  let open!: () => void
  const opened = new Promise<void>((resolve) => {
    open = resolve
  })
  return { opened, open }
}

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

const freshTokens = () => ({
  access: 'ghu_1',
  accessExpiresAt: Date.now() + 3_600_000,
  refresh: 'ghr_1',
  refreshExpiresAt: Date.now() + 3_600_000,
})

/** The key of the seed of 32 bytes `seed`, kept in `store` as the browser keeps one. */
async function keepKeyOf(store: Store, seed: number, account?: string): Promise<void> {
  const pkcs8 = new Uint8Array([
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
    ...new Array<number>(32).fill(seed),
  ])
  const privateKey = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, false, ['sign'])
  const exportable = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, true, ['sign'])
  const jwk = await crypto.subtle.exportKey('jwk', exportable)
  const publicKey = new Uint8Array(Buffer.from(jwk.x!, 'base64url'))
  await store.put(NAMES.key, { privateKey, publicKey })
  // The account the key was certified for, when a test has it certified.
  if (account !== undefined) await store.put(NAMES.keyAccount, account)
}

describe('the settings', () => {
  test('are read only when they name https origins', () => {
    expect(
      parseConfig('{"issuer":"https://issuer.example","github_client_id":"Iv23li","origin":"https://app.example"}'),
    ).toEqual({ issuer: 'https://issuer.example', githubClientId: 'Iv23li', origin: 'https://app.example' })
    expect(parseConfig('{"issuer":"http://issuer.example","github_client_id":"","origin":"https://a.b"}')).toBeNull()
    expect(parseConfig('{"issuer":"https://i.e","github_client_id":"a/b","origin":"https://a.b"}')).toBeNull()
    expect(parseConfig('<!doctype html>')).toBeNull()
  })

  test('are not there under `inka serve`, which answers its page for an unknown name', async () => {
    const html = (async () =>
      new Response('<!doctype html>', { headers: { 'Content-Type': 'text/html' } })) as unknown as typeof fetch
    expect(await directConfig(html)).toBeNull()
    const missing = (async () => new Response('', { status: 404 })) as unknown as typeof fetch
    expect(await directConfig(missing)).toBeNull()
  })

  test('are taken as not there when their body breaks off, so that a page is shown', async () => {
    const broken = (async () => ({
      ok: true,
      headers: new Headers({ 'Content-Type': 'application/json' }),
      text: () => Promise.reject(new Error('the connection was reset')),
    })) as unknown as typeof fetch
    expect(await directConfig(broken)).toBeNull()
  })

  test('are taken as not there when they are not read in time, body and all, so that a page is shown', async () => {
    vi.useFakeTimers()
    try {
      let aborted = false
      const stalled = ((_input: RequestInfo | URL, init?: RequestInit) => {
        init?.signal?.addEventListener('abort', () => {
          aborted = true
        })
        return new Promise<Response>(() => undefined)
      }) as typeof fetch
      const reading = directConfig(stalled)
      await vi.advanceTimersByTimeAsync(CONFIG_TIMEOUT_MS)
      expect(await reading).toBeNull()
      expect(aborted).toBe(true)

      const slowBody = (async () => ({
        ok: true,
        headers: new Headers({ 'Content-Type': 'application/json' }),
        text: () => new Promise<string>(() => undefined),
      })) as unknown as typeof fetch
      const body = directConfig(slowBody)
      await vi.advanceTimersByTimeAsync(CONFIG_TIMEOUT_MS)
      expect(await body).toBeNull()
    } finally {
      vi.useRealTimers()
    }
  })
})

describe('the login', () => {
  test('sends the S256 challenge of its verifier, as RFC 7636 computes it', async () => {
    expect(await challengeOf('dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk')).toBe(
      'E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM',
    )
    const url = new URL(authorizeUrl(CONFIG, 'CHALLENGE', 'STATE'))
    expect(url.origin + url.pathname).toBe('https://github.com/login/oauth/authorize')
    expect(Object.fromEntries(url.searchParams)).toEqual({
      client_id: 'Iv23liReview',
      redirect_uri: 'https://app.example/auth/callback',
      state: 'STATE',
      code_challenge: 'CHALLENGE',
      code_challenge_method: 'S256',
    })
  })

  test('is finished once, by the tab that started it, with its state', async () => {
    const storage = window.sessionStorage
    keepPending({ verifier: 'v'.repeat(43), state: 'S', returnTo: '/a/b', generation: 0 }, storage)
    expect(takePending(storage)).toEqual({ verifier: 'v'.repeat(43), state: 'S', returnTo: '/a/b', generation: 0 })
    expect(takePending(storage)).toBeNull()

    const store = memoryStore()
    const { fetcher, asked } = issuer({})
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    keepPending({ verifier: 'v'.repeat(43), state: 'S', returnTo: '/', generation: 0 }, storage)
    await expect(
      finishLogin(new URL('https://app.example/auth/callback?code=c&state=OTHER'), CONFIG, core, store, tokens, fetcher, storage),
    ).rejects.toThrow(/not started from this tab/)
    expect(asked).toEqual([])
  })

  test('keeps the generation of the login with the login it starts', async () => {
    const store = memoryStore()
    await store.put(NAMES.generation, 2)
    const storage = window.sessionStorage
    let went = ''
    await beginLogin(CONFIG, store, (url) => {
      went = url
    }, storage, '/o/r/tree/main')
    expect(went).toMatch(/^https:\/\/github\.com\/login\/oauth\/authorize\?/)
    expect(takePending(storage)).toMatchObject({ returnTo: '/o/r/tree/main', generation: 2 })
  })

  test('a login started before a logout in another tab keeps nothing, and its code is not exchanged', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3)
    const { fetcher, asked } = issuer({
      '/github/web/token': tokensAnswer('ghu_1', 'ghr_1'),
      '/challenge': () => [200, { challenge: 'ab'.repeat(32), expires_at: 1 }],
      '/certificate': () => [200, { certificate: CERTIFICATE }],
    })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    keepPending({ verifier: 'v'.repeat(43), state: 'S', returnTo: '/', generation: 0 }, window.sessionStorage)
    // Another tab logs out while this one is at GitHub.
    await logOut(CONFIG, store, tokens, false, undefined, fetcher, noLock, () => undefined)
    await expect(
      finishLogin(new URL('https://app.example/auth/callback?code=CODE&state=S'), CONFIG, core, store, tokens, fetcher),
    ).rejects.toBeInstanceOf(LoggedOut)
    expect(asked).toEqual([])
    expect(await store.get(NAMES.tokens)).toBeUndefined()
    expect(await store.get(NAMES.certificate)).toBeUndefined()
  })

  test('a login started before a logout keeps no key or certificate though its tokens came first', async () => {
    const store = memoryStore()
    await store.put(NAMES.tokens, freshTokens())
    await store.put(NAMES.generation, 1)
    const { fetcher, asked } = issuer({
      '/challenge': () => [200, { challenge: 'ab'.repeat(32), expires_at: 1 }],
      '/certificate': () => [200, { certificate: CERTIFICATE }],
    })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    await expect(
      issue(CONFIG, core, store, tokens, fetcher, noLock, { token: 'ghu_1', generation: 0 }),
    ).rejects.toBeInstanceOf(LoggedOut)
    expect(asked).toEqual([])
    expect(await store.get(NAMES.certificate)).toBeUndefined()
  })

  test('exchanges the code, has the browser key certified, and keeps both', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3)
    const { fetcher, asked } = issuer({
      '/github/web/token': tokensAnswer('ghu_1', 'ghr_1'),
      '/challenge': () => [200, { challenge: 'ab'.repeat(32), expires_at: 1 }],
      '/certificate': certifying(),
    })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    keepPending({ verifier: 'v'.repeat(43), state: 'S', returnTo: '/o/r/tree/main', generation: 0 }, window.sessionStorage)
    let told = 0
    const { returnTo, held, generation } = await finishLogin(
      new URL('https://app.example/auth/callback?code=CODE&state=S'),
      CONFIG,
      core,
      store,
      tokens,
      fetcher,
      window.sessionStorage,
      () => {
        // Told once the tokens are kept, before the certificate is asked for.
        told += 1
        expect(asked.map(({ path }) => path)).toEqual(['/github/web/token'])
      },
    )
    expect(told).toBe(1)
    expect(generation).toBe(1)
    expect(returnTo).toBe('/o/r/tree/main')
    expect(held.summary.reviewer).toBe('iwata')
    expect(asked.map(({ path }) => path)).toEqual(['/github/web/token', '/challenge', '/certificate'])
    expect(asked[0]?.body).toEqual({ code: 'CODE', code_verifier: 'v'.repeat(43) })
    const request = asked[2]?.body as Record<string, unknown>
    expect(request.login).toEqual({ provider: 'github-web', access_token: 'ghu_1' })
    expect(request.challenge).toBe('ab'.repeat(32))
    expect(request.public_key).toMatch(/^ssh-ed25519 /)
    // The sshsig is a real one: its binary form starts with the magic.
    expect(Buffer.from(String(request.signature), 'base64').subarray(0, 6).toString('latin1')).toBe('SSHSIG')
    expect(await store.get(NAMES.certificate)).toBe(held.certificate)
    expect(await certificateOfKeptKey(store)).toBe(true)
    expect((await store.get<{ access: string }>(NAMES.tokens))?.access).toBe('ghu_1')
  })

  test('replaces a key its owner stopped with a new one, in the same login', async () => {
    const store = memoryStore()
    // The key certified for the login's account, so that the login uses it first.
    await keepKeyOf(store, 3, 'github:1001')
    const before = (await store.get<{ publicKey: Uint8Array }>(NAMES.key))!.publicKey
    let count = 0
    const { fetcher, asked } = issuer({
      '/challenge': () => [200, { challenge: 'cd'.repeat(32), expires_at: 1 }],
      '/certificate': (body) =>
        count++ === 0 ? [403, { error: 'key_stopped', message: 'the key was stopped' }] : certifying()(body),
    })
    await store.put(NAMES.tokens, {
      access: 'ghu_1',
      accessExpiresAt: Date.now() + 3_600_000,
      refresh: 'ghr_1',
      refreshExpiresAt: Date.now() + 3_600_000,
    })
    await issue(CONFIG, core, store, new TokenKeeper(store, CONFIG.issuer, fetcher, noLock), fetcher)
    const after = (await store.get<{ publicKey: Uint8Array }>(NAMES.key))!.publicKey
    expect(Buffer.from(after).equals(Buffer.from(before))).toBe(false)
    expect(count).toBe(2)
    // The first request is for the key the browser held, the second for its replacement.
    const keys = asked.filter(({ path }) => path === '/certificate').map(({ body }) => (body as { public_key: string }).public_key)
    expect(keys).toEqual([core.publicKeyLine(before), core.publicKeyLine(after)])
    expect(await certificateOfKeptKey(store)).toBe(true)
  })
})

describe('the tokens', () => {
  const now = 1_000_000_000_000
  const keptTokens = (accessLeftMs: number, refreshLeftMs = 3_600_000) => ({
    access: 'ghu_old',
    accessExpiresAt: now + accessLeftMs,
    refresh: 'ghr_old',
    refreshExpiresAt: now + refreshLeftMs,
  })

  test('are used as they are while the access token lasts', async () => {
    const store = memoryStore()
    await store.put(NAMES.tokens, keptTokens(3_600_000))
    const { fetcher, asked } = issuer({})
    const keeper = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock, () => now)
    expect(await keeper.access()).toBe('ghu_old')
    expect(asked).toEqual([])
  })

  test('are renewed through the issuer as the access token nears its end', async () => {
    const store = memoryStore()
    await store.put(NAMES.tokens, keptTokens(60_000))
    const { fetcher, asked } = issuer({ '/github/web/refresh': tokensAnswer('ghu_new', 'ghr_new') })
    const keeper = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock, () => now)
    expect(await keeper.access()).toBe('ghu_new')
    expect(asked).toEqual([{ path: '/github/web/refresh', body: { refresh_token: 'ghr_old' } }])
    expect((await store.get<{ refresh: string }>(NAMES.tokens))?.refresh).toBe('ghr_new')
  })

  test('renewed by another tab while this one waited for the lock are taken as they are', async () => {
    const store = memoryStore()
    await store.put(NAMES.tokens, keptTokens(60_000))
    const { fetcher, asked } = issuer({ '/github/web/refresh': tokensAnswer('ghu_mine', 'ghr_mine') })
    // The other tab holds the lock first, and renews.
    const otherTabFirst: Locking = async (_name, act) => {
      await store.put(NAMES.tokens, { ...keptTokens(3_600_000), access: 'ghu_theirs', refresh: 'ghr_theirs' })
      return act()
    }
    const keeper = new TokenKeeper(store, CONFIG.issuer, fetcher, otherTabFirst, () => now)
    expect(await keeper.access()).toBe('ghu_theirs')
    expect(asked).toEqual([])
  })

  test('a request refused with a token is made once more with the renewed one', async () => {
    const store = memoryStore()
    await store.put(NAMES.tokens, keptTokens(3_600_000))
    const { fetcher } = issuer({ '/github/web/refresh': tokensAnswer('ghu_new', 'ghr_new') })
    const keeper = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock, () => now)
    const used: string[] = []
    const response = await keeper.authorized(async (token) => {
      used.push(token)
      return new Response('', { status: used.length === 1 ? 401 : 200 })
    })
    expect(response.status).toBe(200)
    expect(used).toEqual(['ghu_old', 'ghu_new'])
  })

  test('end the login once the refresh token expired or GitHub no longer takes it', async () => {
    const store = memoryStore()
    await store.put(NAMES.tokens, keptTokens(-1, -1))
    const { fetcher } = issuer({})
    await expect(new TokenKeeper(store, CONFIG.issuer, fetcher, noLock, () => now).access()).rejects.toBeInstanceOf(
      LoginNeeded,
    )
    await store.put(NAMES.tokens, keptTokens(-1))
    const refused = issuer({ '/github/web/refresh': () => [401, { error: 'login_refused', message: 'no' }] })
    await expect(
      new TokenKeeper(store, CONFIG.issuer, refused.fetcher, noLock, () => now).access(),
    ).rejects.toBeInstanceOf(LoginNeeded)
    await expect(new TokenKeeper(memoryStore(), CONFIG.issuer, fetcher, noLock).access()).rejects.toBeInstanceOf(
      LoginNeeded,
    )
  })
})

describe('the certificate', () => {
  const day = 24 * 60 * 60
  const summary = (validBefore: number, loggedIn: string | null): Summary => ({
    reviewer: 'iwata',
    display_name: 'Iwata',
    provider: 'github',
    account: '1001',
    key_fingerprint: 'SHA256:x',
    valid_after: 0,
    valid_before: validBefore,
    logged_in: loggedIn,
  })
  // 2026-12-15T00:00:00Z.
  const now = 1_797_292_800

  test('is renewed when fewer than 7 days are left, and the login is younger than 90 days', () => {
    expect(due(summary(now + 8 * day, '2026-12-01'), now)).toBe('none')
    expect(due(summary(now + 6 * day, '2026-12-01'), now)).toBe('renewal')
    expect(due(summary(now - 1, '2026-12-01'), now)).toBe('renewal')
    // The login is 90 days old: what is left is used, then the user logs in.
    expect(due(summary(now + 6 * day, '2026-09-16'), now)).toBe('none')
    expect(due(summary(now - 1, '2026-09-16'), now)).toBe('login')
    expect(due(summary(now - 1, null), now)).toBe('login')
  })

  test('is renewed with the browser key alone', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3)
    await store.put(NAMES.certificate, 'old')
    const { fetcher, asked } = issuer({
      '/challenge': () => [200, { challenge: 'ef'.repeat(32), expires_at: 1 }],
      '/renew': () => [200, { certificate: CERTIFICATE }],
    })
    const current = { certificate: 'old', summary: summary(now + day, '2026-12-01') }
    const renewed = await renewIfDue(CONFIG, core, store, current, fetcher, () => now)
    expect(renewed?.certificate).toBe(CERTIFICATE)
    const body = asked[1]?.body as Record<string, unknown>
    expect(asked[1]?.path).toBe('/renew')
    expect(body.certificate).toBe('old')
    expect(body).not.toHaveProperty('login')
    expect(await store.get(NAMES.certificate)).toBe(CERTIFICATE)
  })

  test('a renewed certificate the core does not trust replaces nothing', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3)
    await store.put(NAMES.certificate, 'old')
    const untrusted = `${CERTIFICATE.slice(0, -8)}AAAAAAAA`
    const { fetcher } = issuer({
      '/challenge': () => [200, { challenge: 'ef'.repeat(32), expires_at: 1 }],
      '/renew': () => [200, { certificate: untrusted }],
    })
    const current = { certificate: 'old', summary: summary(now + day, '2026-12-01') }
    expect(await renewIfDue(CONFIG, core, store, current, fetcher, () => now)).toBe(current)
    expect(await store.get(NAMES.certificate)).toBe('old')
  })

  test('the issuer will not renew is used to its end, then dropped', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3)
    await store.put(NAMES.certificate, 'old')
    const { fetcher } = issuer({
      '/challenge': () => [200, { challenge: 'ef'.repeat(32), expires_at: 1 }],
      '/renew': () => [403, { error: 'key_stopped', message: 'stopped' }],
    })
    const current = { certificate: 'old', summary: summary(now + day, '2026-12-01') }
    expect(await renewIfDue(CONFIG, core, store, current, fetcher, () => now)).toBe(current)
    const expired = { certificate: 'old', summary: summary(now - 1, '2026-12-01') }
    expect(await renewIfDue(CONFIG, core, store, expired, fetcher, () => now)).toBeUndefined()
    expect(await store.get(NAMES.certificate)).toBeUndefined()
  })
})

describe('logging out', () => {
  test('deletes the tokens, the key, the certificate and the work not sent', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3)
    await store.put(NAMES.certificate, CERTIFICATE)
    await store.put('held:o/r/main/iwata', ['a judgement'])
    const { fetcher, asked } = issuer({})
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    await logOut(CONFIG, store, tokens, false, undefined, fetcher)
    for (const name of [NAMES.key, NAMES.certificate, NAMES.tokens, 'held:o/r/main/iwata']) {
      expect(await store.get(name)).toBeUndefined()
    }
    expect(asked).toEqual([])
  })

  test("on a device that is not the user's, stops the key first", async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3, 'github:1001')
    await store.put(NAMES.tokens, {
      access: 'ghu_1',
      accessExpiresAt: Date.now() + 3_600_000,
      refresh: 'ghr_1',
      refreshExpiresAt: Date.now() + 3_600_000,
    })
    const { fetcher, asked } = issuer({ '/stop': (body) => [200, { row: { kind: 'stop', key_fingerprint: (body as { key_fingerprint: string }).key_fingerprint } }] })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const held = { certificate: CERTIFICATE, summary: JSON.parse(core.certificateSummary(CERTIFICATE)) as Summary }
    const result = await logOut(CONFIG, store, tokens, true, held, fetcher)
    expect(result.stopFailure).toBeUndefined()
    expect(asked).toEqual([
      {
        path: '/stop',
        body: {
          login: { provider: 'github-web', access_token: 'ghu_1' },
          key_fingerprint: held.summary.key_fingerprint,
        },
      },
    ])
    expect(await store.get(NAMES.tokens)).toBeUndefined()
  })
})

describe('the page as it opens', () => {
  test('is read-only for a visitor, and when no review app is set up', async () => {
    const store = memoryStore()
    const { fetcher } = issuer({})
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    expect(await openingState(CONFIG, core, store, tokens, fetcher)).toEqual({ status: 'visitor' })
    expect(await openingState({ ...CONFIG, githubClientId: '' }, core, store, tokens, fetcher)).toEqual({
      status: 'unavailable',
    })
  })

  test('is signed in with a certificate that holds, and asks for a login without one', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3)
    await store.put(NAMES.certificate, CERTIFICATE)
    const { fetcher } = issuer({})
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const state = await openingState(CONFIG, core, store, tokens, fetcher)
    expect(state.status).toBe('signed-in')
    await store.delete(NAMES.certificate)
    await store.put(NAMES.tokens, { access: 'a', accessExpiresAt: 0, refresh: 'r', refreshExpiresAt: 0 })
    expect((await openingState(CONFIG, core, store, tokens, fetcher)).status).toBe('login-again')
  })
})

describe('the login across tabs and logouts', () => {
  test('comes back to the start, not to a callback that was used, with or without its query', () => {
    expect(returnToOf('/auth/callback')).toBe('/')
    expect(returnToOf('/auth/callback?code=OLD&state=OLD')).toBe('/')
    expect(returnToOf('/o/r/tree/main?x=1')).toBe('/o/r/tree/main?x=1')
  })

  test('comes back to a path of this origin, never to another host a path beginning with // names', () => {
    expect(returnToOf('//unknown')).toBe('/')
    expect(returnToOf('//unknown/o/r?x=1')).toBe('/o/r?x=1')
    expect(returnToOf('/.//evil.example/x')).toBe('/evil.example/x')
    for (const here of ['//unknown', '/.//evil.example/x']) {
      expect(new URL(returnToOf(here), 'https://app.example').origin).toBe('https://app.example')
    }
  })

  test('a renewal finds no certificate a newer login removed, and renews none beside its tokens', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3, 'github:1001')
    // The page read this certificate, renewable and nearly over; then another
    // tab's login kept its tokens and removed it, and its own certificate is
    // not had yet.
    const now = Math.floor(Date.now() / 1000)
    const renewable = await reissued(CERTIFICATE, await publicKeyOf(store), 'github:1001', {
      validity: [now - 86_400, now + 86_400],
      loggedIn: new Date(now * 1000).toISOString().slice(0, 10),
    })
    const current = { certificate: renewable, summary: JSON.parse(core.certificateSummary(renewable)) as Summary }
    await store.putAll({ [NAMES.tokens]: { ...freshTokens(), generation: 1 }, [NAMES.generation]: 1 })
    const { fetcher, asked } = issuer({
      '/challenge': () => [200, { challenge: 'ef'.repeat(32), expires_at: 1 }],
      '/renew': () => [200, { certificate: renewable }],
    })
    const soon = current.summary.valid_before - 60
    // What is checked is the renewal, not a login over.
    expect(due(current.summary, soon)).toBe('renewal')
    expect(await renewIfDue(CONFIG, core, store, current, fetcher, () => soon, noLock)).toBeUndefined()
    expect(asked).toEqual([])
    expect(await store.get(NAMES.certificate)).toBeUndefined()
  })

  test('two tabs that finish a login at once keep one key, and its certificate', async () => {
    const store = memoryStore()
    await store.put(NAMES.tokens, freshTokens())
    const keys: unknown[] = []
    const fetcher = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const path = new URL(String(input)).pathname
      if (path === '/user') return USER_1001()
      if (path === '/challenge') return json(200, { challenge: 'ab'.repeat(32), expires_at: 1 })
      const [status, body] = await certifying()(JSON.parse(String(init?.body)))
      keys.push((JSON.parse(String(init?.body)) as { public_key: string }).public_key)
      return json(status, body)
    }) as typeof fetch
    const locking = oneAtATime()
    const tab = () => issue(CONFIG, core, store, new TokenKeeper(store, CONFIG.issuer, fetcher, noLock), fetcher, locking)
    await Promise.all([tab(), tab()])
    // The second tab found the first's key: both asked for the same one, and
    // the certificate kept is of the key kept.
    expect(keys).toHaveLength(2)
    expect(keys[0]).toBe(keys[1])
    expect(await certificateOfKeptKey(store)).toBe(true)
  })

  test('a browser without Web Locks writes nothing of the login', async () => {
    const locks = Object.getOwnPropertyDescriptor(navigator, 'locks')
    Object.defineProperty(navigator, 'locks', { configurable: true, value: undefined })
    try {
      const store = memoryStore()
      const { fetcher, asked } = issuer({ '/github/web/token': tokensAnswer('ghu_1', 'ghr_1') })
      await expect(new TokenKeeper(store, CONFIG.issuer, fetcher, webLocks).exchange('CODE', 'v')).rejects.toBeInstanceOf(
        NoWebLocks,
      )
      expect(asked.map(({ path }) => path)).toEqual(['/github/web/token'])
      expect(await store.get(NAMES.tokens)).toBeUndefined()
    } finally {
      if (locks) Object.defineProperty(navigator, 'locks', locks)
    }
  })

  test('a logout while another tab exchanges a code keeps none of the tokens it gets', async () => {
    const store = memoryStore()
    const asked = gate()
    const answered = gate()
    const fetcher = (async () => {
      asked.open()
      await answered.opened
      return json(200, {
        access_token: 'ghu_late',
        expires_in: 28_800,
        refresh_token: 'ghr_late',
        refresh_token_expires_in: 15_811_200,
      })
    }) as typeof fetch
    const exchanging = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock).exchange('CODE', 'v'.repeat(43))
    await asked.opened
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    await logOut(CONFIG, store, tokens, false, undefined, fetcher, noLock, () => undefined)
    answered.open()
    await expect(exchanging).rejects.toBeInstanceOf(LoggedOut)
    expect(await store.get(NAMES.tokens)).toBeUndefined()
  })

  test('a logout while another tab has the key certified keeps no key or certificate', async () => {
    const store = memoryStore()
    await store.put(NAMES.tokens, freshTokens())
    const asked = gate()
    const answered = gate()
    const fetcher = (async (input: RequestInfo | URL) => {
      const path = new URL(String(input)).pathname
      if (path === '/user') return USER_1001()
      if (path === '/challenge') return json(200, { challenge: 'ab'.repeat(32), expires_at: 1 })
      asked.open()
      await answered.opened
      return json(200, { certificate: CERTIFICATE })
    }) as typeof fetch
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const issuing = issue(CONFIG, core, store, tokens, fetcher, noLock)
    await asked.opened
    await logOut(CONFIG, store, tokens, false, undefined, fetcher, noLock, () => undefined)
    answered.open()
    await expect(issuing).rejects.toBeInstanceOf(LoggedOut)
    expect(await store.get(NAMES.certificate)).toBeUndefined()
    expect(await generationOf(store)).toBe(1)
  })

  test('a logout waits for a stalled issuance only until the issuer request times out', async () => {
    vi.useFakeTimers()
    const store = memoryStore()
    await store.put(NAMES.tokens, freshTokens())
    const asked = gate()
    // The issuer hands out a challenge, then never answers the certificate.
    const fetcher = (async (input: RequestInfo | URL) => {
      const path = new URL(String(input)).pathname
      if (path === '/user') return USER_1001()
      if (path === '/challenge') return json(200, { challenge: 'ab'.repeat(32), expires_at: 1 })
      asked.open()
      return new Promise<Response>(() => undefined)
    }) as typeof fetch
    const locking = oneAtATime()
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const issuing = issue(CONFIG, core, store, tokens, fetcher, locking)
    issuing.catch(() => undefined)
    await asked.opened
    let loggedOut = false
    const leaving = logOut(CONFIG, store, tokens, false, undefined, fetcher, locking, () => undefined).then(() => {
      loggedOut = true
    })
    await vi.advanceTimersByTimeAsync(ISSUER_TIMEOUT_MS - 1)
    expect(loggedOut).toBe(false)
    await vi.advanceTimersByTimeAsync(2)
    await leaving
    expect(loggedOut).toBe(true)
    await expect(issuing).rejects.toBeInstanceOf(IssuerError)
    expect(await store.get(NAMES.tokens)).toBeUndefined()
    expect(await store.get(NAMES.certificate)).toBeUndefined()
    vi.useRealTimers()
  })

  test("clears the browser when the key of a device that is not the user's cannot be stopped", async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3, 'github:1001')
    await store.put(NAMES.tokens, freshTokens())
    await store.put(NAMES.certificate, CERTIFICATE)
    await store.put('held:o/r/main/iwata', ['a judgement'])
    const { fetcher } = issuer({ '/stop': () => [503, { error: 'unavailable', message: 'the issuer is down' }] })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const held = { certificate: CERTIFICATE, summary: JSON.parse(core.certificateSummary(CERTIFICATE)) as Summary }
    let told = 0
    const result = await logOut(CONFIG, store, tokens, true, held, fetcher, noLock, () => {
      told += 1
    })
    expect(result.stopFailure).toMatch(/issuer is down/)
    for (const name of [NAMES.tokens, NAMES.certificate, 'held:o/r/main/iwata']) {
      expect(await store.get(name)).toBeUndefined()
    }
    expect(told).toBe(1)
  })

  test('a renewal that fails past the end of the certificate drops it, by the clock after the answer', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3)
    await store.put(NAMES.certificate, 'old')
    const start = 1_797_292_800
    let time = start
    const fetcher = (async (input: RequestInfo | URL) => {
      const path = new URL(String(input)).pathname
      if (path === '/challenge') return json(200, { challenge: 'ef'.repeat(32), expires_at: 1 })
      time = start + 2
      return json(503, { error: 'unavailable', message: 'down' })
    }) as typeof fetch
    const current = {
      certificate: 'old',
      summary: {
        reviewer: 'iwata',
        display_name: 'Iwata',
        provider: 'github',
        account: '1001',
        key_fingerprint: 'SHA256:x',
        valid_after: 0,
        valid_before: start + 1,
        logged_in: '2026-12-01',
      },
    }
    expect(await renewIfDue(CONFIG, core, store, current, fetcher, () => time, noLock)).toBeUndefined()
    expect(await store.get(NAMES.certificate)).toBeUndefined()
  })
})

describe('a request to the issuer', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  test('gives up after its deadline, waiting for an answer or for its body', async () => {
    vi.useFakeTimers()
    const silent = (async () => new Promise<Response>(() => undefined)) as typeof fetch
    const asking = post('https://issuer.invalid', '/challenge', {}, silent, 1000)
    const asked = expect(asking).rejects.toMatchObject({ code: 'timeout' })
    await vi.advanceTimersByTimeAsync(1001)
    await asked
    const stalled = (async () =>
      ({ ok: true, status: 200, json: () => new Promise(() => undefined) }) as unknown as Response) as typeof fetch
    const reading = post('https://issuer.invalid', '/challenge', {}, stalled, 1000)
    const read = expect(reading).rejects.toMatchObject({ code: 'timeout' })
    await vi.advanceTimersByTimeAsync(1001)
    await read
  })

  test('answers within the deadline as before', async () => {
    const quick = (async () => new Response(JSON.stringify({ challenge: 'c' }), { status: 200 })) as typeof fetch
    expect(await post<{ challenge: string }>('https://issuer.invalid', '/challenge', {}, quick, 1000)).toEqual({
      challenge: 'c',
    })
  })
})

describe('a certificate not valid yet by the browser', () => {
  const held = (validAfter: number): Held => ({
    certificate: 'c',
    summary: {
      reviewer: 'iwata',
      display_name: 'Iwata Satoru',
      provider: 'github',
      account: '1001',
      key_fingerprint: 'SHA256:x',
      valid_after: validAfter,
      valid_before: validAfter + 30 * 86_400,
      logged_in: '2026-12-01',
    },
  })

  test('says the clock is behind instead of signing in, and signs in once it holds', () => {
    expect(signedInAt(held(1000), 999)).toEqual({ status: 'clock-behind', validAfter: 1000 })
    expect(signedInAt(held(1000), 1000).status).toBe('signed-in')
  })

  test('is signed in up to the end of the certificate, which it is not valid at', () => {
    const end = 1000 + 30 * 86_400
    expect(signedInAt(held(1000), end - 1).status).toBe('signed-in')
    expect(signedInAt(held(1000), end)).toEqual({ status: 'login-again', reason: 'the certificate has expired' })
  })
})

describe('a certificate under an issuer key newer than the page', () => {
  /** The test certificate, given again under an issuer key the test core does not trust. */
  const newerIssuer = async (store: Store, changes: Reissue = {}) =>
    reissued(CERTIFICATE, await publicKeyOf(store), 'github:1001', { signerSeed: 0x17, ...changes })

  test('opens as a page to reload, and nothing is deleted', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3, 'github:1001')
    const certificate = await newerIssuer(store)
    await store.putAll({ [NAMES.certificate]: certificate, [NAMES.tokens]: freshTokens() })
    const tokens = new TokenKeeper(store, CONFIG.issuer, issuer({}).fetcher, noLock)
    expect(await openingState(CONFIG, core, store, tokens, issuer({}).fetcher)).toEqual({ status: 'reload' })
    expect(await store.get(NAMES.certificate)).toBe(certificate)
  })

  test('given at a renewal once what is held has ended, asks for a reload and deletes nothing', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3, 'github:1001')
    const now = Math.floor(Date.now() / 1000)
    const day = new Date(now * 1000).toISOString().slice(0, 10)
    const held = await reissued(CERTIFICATE, await publicKeyOf(store), 'github:1001', {
      validity: [now - 86_400, now + 60],
      loggedIn: day,
    })
    const renewed = await newerIssuer(store, { validity: [now - 60, now + 30 * 86_400], loggedIn: day })
    await store.put(NAMES.certificate, held)
    const current = { certificate: held, summary: JSON.parse(core.certificateSummary(held)) as Summary }
    const { fetcher } = issuer({
      '/challenge': () => [200, { challenge: 'ef'.repeat(32), expires_at: 1 }],
      '/renew': () => [200, { certificate: renewed }],
    })
    // Asked before the end: what is held is used to its end.
    let clock = now
    expect(await renewIfDue(CONFIG, core, store, current, fetcher, () => clock, noLock)).toEqual(current)
    // Answered after it: the page is reloaded to trust the new key.
    const ticking = () => {
      const at = clock
      clock = now + 120
      return at
    }
    await expect(renewIfDue(CONFIG, core, store, current, fetcher, ticking, noLock)).rejects.toBeInstanceOf(CoreTooOld)
    expect(await store.get(NAMES.certificate)).toBe(held)
  })
})

describe('one login at a time', () => {
  const answers = {
    '/challenge': () => [200, { challenge: 'ab'.repeat(32), expires_at: 1 }] as [number, unknown],
    '/certificate': certifying(),
  }

  test('a login of the account the key was certified for keeps the key', async () => {
    const store = memoryStore()
    const { fetcher } = issuer(answers)
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    await issue(CONFIG, core, store, tokens, fetcher, noLock, { token: 'ghu_1', generation: 0 })
    const first = await publicKeyOf(store)
    expect(await store.get(NAMES.keyAccount)).toBe('github:1001')
    await issue(CONFIG, core, store, tokens, fetcher, noLock, { token: 'ghu_2', generation: 0 })
    expect(Buffer.from(await publicKeyOf(store)).equals(Buffer.from(first))).toBe(true)
    expect(await certificateOfKeptKey(store)).toBe(true)
  })

  test('a login of another account gets a new key, never the one certified for the first', async () => {
    const store = memoryStore()
    const first = issuer(answers)
    const tokens = new TokenKeeper(store, CONFIG.issuer, first.fetcher, noLock)
    await issue(CONFIG, core, store, tokens, first.fetcher, noLock, { token: 'ghu_1', generation: 0 })
    const before = await publicKeyOf(store)
    // The issuer certifies the new key for the second account.
    const other = issuer(
      {
        ...answers,
        '/certificate': () => [200, { certificate: second }] as [number, unknown],
      },
      () => json(200, { id: 2002, login: 'someone-else' }),
    )
    let second = ''
    const otherFetcher = (async (input: RequestInfo | URL, init?: RequestInit) => {
      if (new URL(String(input)).pathname === '/certificate') {
        const body = JSON.parse(String(init?.body)) as { public_key: string }
        second = await reissued(CERTIFICATE, keyOfLine(body.public_key), 'github:2002')
      }
      return other.fetcher(input, init)
    }) as typeof fetch
    const got = await issue(CONFIG, core, store, tokens, otherFetcher, noLock, { token: 'ghu_other', generation: 0 })
    const after = await publicKeyOf(store)
    expect(Buffer.from(after).equals(Buffer.from(before))).toBe(false)
    const asked = other.asked.find(({ path }) => path === '/certificate')?.body as { public_key: string }
    expect(asked.public_key).toBe(core.publicKeyLine(after))
    expect(got.summary.account).toBe('2002')
    expect(await store.get(NAMES.keyAccount)).toBe('github:2002')
  })

  test('a key whose account is not known is not used for a login', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3)
    const before = await publicKeyOf(store)
    const { fetcher } = issuer(answers)
    await issue(CONFIG, core, store, new TokenKeeper(store, CONFIG.issuer, fetcher, noLock), fetcher, noLock, {
      token: 'ghu_1',
      generation: 0,
    })
    expect(Buffer.from(await publicKeyOf(store)).equals(Buffer.from(before))).toBe(false)
    expect(await certificateOfKeptKey(store)).toBe(true)
  })

  test('a login has its certificate asked for with its own token, not with the tokens kept', async () => {
    const store = memoryStore()
    await store.put(NAMES.tokens, { ...freshTokens(), access: 'ghu_kept' })
    const { fetcher, asked } = issuer(answers)
    await issue(CONFIG, core, store, new TokenKeeper(store, CONFIG.issuer, fetcher, noLock), fetcher, noLock, {
      token: 'ghu_callback',
      generation: 0,
    })
    const request = asked.find(({ path }) => path === '/certificate')?.body as { login: unknown }
    expect(request.login).toEqual({ provider: 'github-web', access_token: 'ghu_callback' })
  })

  test('a finished login starts a generation of its own, which ends a login begun before it', async () => {
    const store = memoryStore()
    const { fetcher } = issuer({ '/github/web/token': tokensAnswer('ghu_1', 'ghr_1') })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const first = await tokens.exchange('CODE1', 'v'.repeat(43), 0)
    expect(first.generation).toBe(1)
    expect(await generationOf(store)).toBe(1)
    expect((await tokens.kept())?.generation).toBe(1)
    // A second tab began its login at generation 0, before the first finished.
    await expect(tokens.exchange('CODE2', 'v'.repeat(43), 0)).rejects.toBeInstanceOf(LoggedOut)
    expect((await tokens.kept())?.access).toBe('ghu_1')
  })

  test('a finished login drops the certificate of the login before in the same write, and keeps the key', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3, 'github:1001')
    await store.put(NAMES.certificate, CERTIFICATE)
    const { fetcher } = issuer({ '/github/web/token': tokensAnswer('ghu_2', 'ghr_2') })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    await tokens.exchange('CODE', 'v'.repeat(43), 0)
    // Were the account lookup to fail now, no certificate of the login before is left beside the new tokens.
    expect(await store.get(NAMES.certificate)).toBeUndefined()
    expect((await tokens.kept())?.access).toBe('ghu_2')
    expect(await store.get(NAMES.key)).toBeDefined()
    expect(await store.get(NAMES.keyAccount)).toBe('github:1001')
    expect((await openingState(CONFIG, core, store, tokens, fetcher)).status).toBe('login-again')
  })

  test('a renewal of an older login does not replace the tokens of a newer one', async () => {
    const store = memoryStore()
    await store.putAll({ [NAMES.tokens]: { ...freshTokens(), accessExpiresAt: 0, generation: 0 } })
    const asked = gate()
    const answered = gate()
    const fetcher = (async (input: RequestInfo | URL) => {
      const path = new URL(String(input)).pathname
      if (path === '/github/web/refresh') {
        asked.open()
        await answered.opened
        return json(200, {
          access_token: 'ghu_old',
          expires_in: 28_800,
          refresh_token: 'ghr_old',
          refresh_token_expires_in: 1,
        })
      }
      return json(200, {
        access_token: 'ghu_new',
        expires_in: 28_800,
        refresh_token: 'ghr_new',
        refresh_token_expires_in: 15_811_200,
      })
    }) as typeof fetch
    const renewing = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock).access()
    await asked.opened
    // Meanwhile a new login finishes in another tab.
    await new TokenKeeper(store, CONFIG.issuer, fetcher, noLock).exchange('CODE', 'v'.repeat(43), 0)
    answered.open()
    await expect(renewing).rejects.toBeInstanceOf(LoggedOut)
    expect((await store.get<{ access: string }>(NAMES.tokens))?.access).toBe('ghu_new')
  })

  test('a logout clears the browser and starts the next generation in one write', async () => {
    const store = memoryStore()
    await store.put(NAMES.generation, 4)
    await store.put(NAMES.tokens, freshTokens())
    const writes: string[] = []
    const clearTo = store.clearTo.bind(store)
    store.clearTo = async (values) => {
      writes.push(`clearTo ${JSON.stringify(values)}`)
      await clearTo(values)
    }
    store.clear = async () => {
      writes.push('clear')
    }
    const put = store.put.bind(store)
    store.put = async (name, value) => {
      writes.push(`put ${name}`)
      await put(name, value)
    }
    const { fetcher } = issuer({})
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    await logOut(CONFIG, store, tokens, false, undefined, fetcher, noLock, () => undefined)
    expect(writes).toEqual(['clearTo {"generation":5}'])
    expect(await store.get(NAMES.tokens)).toBeUndefined()
  })
})

describe("stopping the key of a device that is not the user's", () => {
  const signedIn = (): Held => ({
    certificate: CERTIFICATE,
    summary: JSON.parse(core.certificateSummary(CERTIFICATE)) as Summary,
  })
  const acknowledging = (body: unknown): [number, unknown] => [
    200,
    { row: { kind: 'stop', key_fingerprint: (body as { key_fingerprint: string }).key_fingerprint } },
  ]

  test('names the key by its fingerprint as OpenSSH and the issuer write it', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3)
    expect(await fingerprintOf((await store.get<{ publicKey: Uint8Array }>(NAMES.key))!.publicKey)).toBe(
      signedIn().summary.key_fingerprint,
    )
  })

  test('stops the key the browser holds as it clears it, though another tab replaced the one shown', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 4, 'github:1001')
    await store.put(NAMES.tokens, freshTokens())
    const replacement = await fingerprintOf((await store.get<{ publicKey: Uint8Array }>(NAMES.key))!.publicKey)
    const { fetcher, asked } = issuer({ '/stop': acknowledging })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const result = await logOut(CONFIG, store, tokens, true, signedIn(), fetcher, noLock, () => undefined)
    expect(result.stopFailure).toBeUndefined()
    expect((asked[0]?.body as { key_fingerprint: string }).key_fingerprint).toBe(replacement)
    expect(await store.get(NAMES.key)).toBeUndefined()
  })

  test('warns when the issuer acknowledges another key than the one cleared', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3, 'github:1001')
    await store.put(NAMES.tokens, freshTokens())
    const { fetcher } = issuer({ '/stop': () => [200, { row: { kind: 'stop', key_fingerprint: 'SHA256:other' } }] })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const result = await logOut(CONFIG, store, tokens, true, signedIn(), fetcher, noLock, () => undefined)
    expect(result.stopFailure).toMatch(/did not say it stopped this browser's key/)
    expect(await store.get(NAMES.key)).toBeUndefined()
  })

  test("does not ask the issuer to stop a key with another account's login, and says so", async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3, 'github:1001')
    await store.put(NAMES.tokens, freshTokens())
    // The tokens are of another account, whose login has not replaced the key yet.
    const { fetcher, asked } = issuer({ '/stop': acknowledging }, () => json(200, { id: 2002, login: 'someone-else' }))
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const result = await logOut(CONFIG, store, tokens, true, signedIn(), fetcher, noLock, () => undefined)
    expect(asked).toEqual([])
    expect(result.stopFailure).toMatch(/github:2002, not of github:1001/)
    expect(await store.get(NAMES.key)).toBeUndefined()
  })

  test('says the key could not be stopped when another tab cleared it first, and asks the issuer nothing', async () => {
    const store = memoryStore()
    await store.put(NAMES.tokens, freshTokens())
    // Another tab logged out after this page showed its login: no key is left.
    const { fetcher, asked } = issuer({ '/stop': acknowledging })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const result = await logOut(CONFIG, store, tokens, true, signedIn(), fetcher, noLock, () => undefined)
    expect(asked).toEqual([])
    expect(result.stopFailure).toMatch(/held no key to stop/)
    expect(await store.get(NAMES.tokens)).toBeUndefined()
  })

  test('stops nothing and clears nothing when the login is not the one the page showed', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3, 'github:1001')
    await store.put(NAMES.certificate, CERTIFICATE)
    await store.put(NAMES.tokens, freshTokens())
    // The page showed the login of generation 0; another tab's login made it 1.
    await store.put(NAMES.generation, 1)
    const { fetcher, asked } = issuer({ '/stop': acknowledging })
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    let told = 0
    for (const stop of [true, false]) {
      await expect(
        logOut(CONFIG, store, tokens, stop, signedIn(), fetcher, noLock, () => {
          told += 1
        }, 0),
      ).rejects.toBeInstanceOf(LoginChanged)
    }
    expect(asked).toEqual([])
    expect(told).toBe(0)
    expect(await store.get(NAMES.certificate)).toBe(CERTIFICATE)
    expect(await store.get(NAMES.key)).toBeDefined()
    expect(await generationOf(store)).toBe(1)
    // The login the page shows is ended as before.
    expect((await logOut(CONFIG, store, tokens, false, undefined, fetcher, noLock, () => undefined, 1)).stopFailure).toBeUndefined()
    expect(await store.get(NAMES.certificate)).toBeUndefined()
  })

  test('no other tab replaces the key between its stop and the clearing', async () => {
    const store = memoryStore()
    await keepKeyOf(store, 3, 'github:1001')
    await store.put(NAMES.tokens, freshTokens())
    const stopping = gate()
    const stopped = gate()
    const fetcher = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const path = new URL(String(input)).pathname
      if (path === '/user') return USER_1001()
      if (path === '/stop') {
        stopping.open()
        await stopped.opened
        const [status, body] = acknowledging(JSON.parse(String(init?.body)))
        return json(status, body)
      }
      if (path === '/challenge') return json(200, { challenge: 'ab'.repeat(32), expires_at: 1 })
      return json(200, { certificate: CERTIFICATE })
    }) as typeof fetch
    const locking = oneAtATime()
    const tokens = new TokenKeeper(store, CONFIG.issuer, fetcher, noLock)
    const leaving = logOut(CONFIG, store, tokens, true, signedIn(), fetcher, locking, () => undefined)
    await stopping.opened
    // Another tab has a key certified while the stop is on its way: it waits for the lock.
    const issuing = issue(CONFIG, core, store, tokens, fetcher, locking)
    stopped.open()
    expect((await leaving).stopFailure).toBeUndefined()
    // It then finds the logout's generation, and keeps nothing.
    await expect(issuing).rejects.toBeInstanceOf(LoggedOut)
    expect(await store.get(NAMES.key)).toBeUndefined()
  })
})
