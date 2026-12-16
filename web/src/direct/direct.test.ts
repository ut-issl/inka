// The parts of the application opened directly that hold nothing: its
// settings, the redirect of the login with PKCE, a request to the issuer and
// its deadline, and what is read of a certificate's dates. What the browser
// holds of a login is in `store.test.ts` and `login.test.ts`.

import { afterEach, describe, expect, test, vi } from 'vitest'

import { CONFIG, TabStorage } from '../test/loginWorld'
import { CERTIFICATE, testCore } from '../test/testCore'
import { CONFIG_TIMEOUT_MS, directConfig, parseConfig } from './config'
import { due, held, type Held, type Summary } from './identity'
import { post } from './issuer'
import { fingerprintOf } from './key'
import { beginLogin, finishLogin, returnToOf, signedInAt } from './login'
import { authorizeUrl, challengeOf, keepPending, takePending } from './pkce'
import { LoginChanged, memoryStore, SessionAt } from './store'
import { NoWebLocks, webLocks } from './tokens'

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

describe('the redirect of the login', () => {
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

  test('keeps, in the tab alone, where the user was and the generation of the login the page shows', async () => {
    const store = memoryStore()
    await store.commit(0, () => null, { advance: true })
    await store.commit(1, () => null, { advance: true })
    const storage = new TabStorage()
    let went = ''
    await beginLogin(
      CONFIG,
      new SessionAt(store, 2),
      (url) => {
        went = url
      },
      storage,
      '/o/r/tree/main',
    )
    expect(went).toMatch(/^https:\/\/github\.com\/login\/oauth\/authorize\?/)
    const state = new URL(went).searchParams.get('state')
    expect(takePending(state, storage)).toMatchObject({ returnTo: '/o/r/tree/main', generation: 2 })
  })

  test('L3: is not started from a page that shows another login than the browser holds', async () => {
    const store = memoryStore()
    await store.commit(0, () => null, { advance: true })
    const storage = new TabStorage()
    let went = ''
    await expect(
      beginLogin(
        CONFIG,
        new SessionAt(store, 0),
        (url) => {
          went = url
        },
        storage,
        '/',
      ),
    ).rejects.toBeInstanceOf(LoginChanged)
    // The user is not sent to GitHub, and nothing is kept to finish.
    expect(went).toBe('')
    expect(storage.length).toBe(0)
  })

  test('is finished once, by the tab that started it, with its state', async () => {
    const storage = new TabStorage()
    const pending = { verifier: 'v'.repeat(43), state: 'S', returnTo: '/a/b', generation: 0 }
    keepPending(pending, storage)
    // Another state, or none, is not this login's, and takes nothing out.
    expect(takePending('OTHER', storage)).toBeNull()
    expect(takePending(null, storage)).toBeNull()
    expect(takePending('S', storage)).toEqual(pending)
    expect(takePending('S', storage)).toBeNull()
  })

  test('a redirect that is not this login\'s uses nothing up, whatever it says', async () => {
    const storage = new TabStorage()
    const asked: string[] = []
    const fetcher = (async (input: RequestInfo | URL) => {
      asked.push(String(input))
      return new Response('{}')
    }) as typeof fetch
    const of = { config: CONFIG, core: testCore(), fetcher, now: Date.now, locking: webLocks }
    const store = memoryStore()
    const pending = { verifier: 'v'.repeat(43), state: 'S', returnTo: '/', generation: 0 }
    keepPending(pending, storage)
    // Another state, no state, and an error GitHub is said to have sent with another state.
    for (const query of ['code=c&state=OTHER', 'code=c', 'error=access_denied&state=OTHER', 'error=access_denied']) {
      const refusal = finishLogin(new URL(`https://app.example/auth/callback?${query}`), of, store, storage)
      await expect(refusal).rejects.toThrow(/not started from this tab/)
      await expect(refusal).rejects.not.toThrow(/access_denied/)
    }
    // The login this tab started is still there to finish.
    expect(takePending('S', storage)).toEqual(pending)
    expect(asked).toEqual([])
    expect(await store.session()).toEqual({ generation: 0, login: null })
  })

  test('a redirect of this login that GitHub refused, or that has no code, says so and uses the login up', async () => {
    const storage = new TabStorage()
    const of = { config: CONFIG, core: testCore(), fetcher: fetch, now: Date.now, locking: webLocks }
    const store = memoryStore()
    for (const [query, message] of [
      ['error=access_denied&state=S', /GitHub did not log you in: access_denied/],
      ['state=S', /GitHub sent no code back/],
    ] as const) {
      keepPending({ verifier: 'v'.repeat(43), state: 'S', returnTo: '/', generation: 0 }, storage)
      await expect(
        finishLogin(new URL(`https://app.example/auth/callback?${query}`), of, store, storage),
      ).rejects.toThrow(message)
      expect(takePending('S', storage)).toBeNull()
    }
    // A redirect no tab asked for.
    await expect(
      finishLogin(new URL('https://app.example/auth/callback?code=c&state=S'), of, store, storage),
    ).rejects.toThrow(/not started from this tab/)
    expect(await store.session()).toEqual({ generation: 0, login: null })
  })

  test('comes back to the start, not to a callback that was used, with or without its query', () => {
    expect(returnToOf('/auth/callback')).toBe('/')
    expect(returnToOf('/auth/callback?code=OLD&state=OLD')).toBe('/')
    expect(returnToOf('/o/r/tree/main?x=1')).toBe('/o/r/tree/main?x=1')
  })

  test('comes back to a path of this origin, never to another host a path beginning with // names', () => {
    for (const here of ['//', '//unknown', '//unknown/o/r?x=1', '/.//evil.example/x', '///evil.example']) {
      const back = returnToOf(here)
      expect(back.startsWith('//')).toBe(false)
      expect(new URL(back, 'https://app.example').origin).toBe('https://app.example')
    }
    expect(returnToOf('//unknown/o/r?x=1')).toBe('/unknown/o/r?x=1')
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

  test('says what the issuer refused with, and that it could not be reached', async () => {
    const refusing = (async () =>
      new Response(JSON.stringify({ error: 'key_stopped', message: 'the key was stopped' }), {
        status: 400,
      })) as typeof fetch
    await expect(post('https://issuer.invalid', '/certificate', {}, refusing)).rejects.toMatchObject({
      status: 400,
      code: 'key_stopped',
    })
    const down = (async () => {
      throw new TypeError('the network is down')
    }) as typeof fetch
    await expect(post('https://issuer.invalid', '/challenge', {}, down)).rejects.toMatchObject({
      code: 'unreachable',
    })
  })
})

describe('what is read of a certificate', () => {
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

  test('it is renewed when fewer than 7 days are left, and the login is younger than 90 days', () => {
    expect(due(summary(now + 8 * day, '2026-12-01'), now)).toBe('none')
    expect(due(summary(now + 6 * day, '2026-12-01'), now)).toBe('renewal')
    expect(due(summary(now - 1, '2026-12-01'), now)).toBe('renewal')
    // The login is 90 days old: what is left is used, then the user logs in.
    expect(due(summary(now + 6 * day, '2026-09-16'), now)).toBe('none')
    expect(due(summary(now - 1, '2026-09-16'), now)).toBe('login')
    expect(due(summary(now - 1, null), now)).toBe('login')
  })

  const heldFrom = (validAfter: number): Held => ({
    certificate: 'c',
    summary: { ...summary(validAfter + 30 * day, '2026-12-01'), valid_after: validAfter },
  })

  test('a clock behind its start is said to be behind, instead of signing in', () => {
    expect(signedInAt(heldFrom(1000), 999)).toEqual({ status: 'clock-behind', validAfter: 1000 })
    expect(signedInAt(heldFrom(1000), 1000).status).toBe('signed-in')
  })

  test('it signs in up to its end, which it is not valid at', () => {
    const end = 1000 + 30 * day
    expect(signedInAt(heldFrom(1000), end - 1).status).toBe('signed-in')
    expect(signedInAt(heldFrom(1000), end)).toEqual({ status: 'login-again', reason: 'the certificate has expired' })
  })

  test('its key is named by the fingerprint OpenSSH and the issuer write', async () => {
    // The test certificate is of the key of the seed of 32 bytes `3`.
    const pkcs8 = new Uint8Array([
      0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
      ...new Array<number>(32).fill(3),
    ])
    const key = await crypto.subtle.importKey('pkcs8', pkcs8, { name: 'Ed25519' }, true, ['sign'])
    const publicKey = new Uint8Array(Buffer.from((await crypto.subtle.exportKey('jwk', key)).x!, 'base64url'))
    expect(await fingerprintOf(publicKey)).toBe(held(testCore(), CERTIFICATE).summary.key_fingerprint)
  })
})

describe('a browser without Web Locks', () => {
  test('renews no token: the lock is refused', async () => {
    const locks = Object.getOwnPropertyDescriptor(navigator, 'locks')
    Object.defineProperty(navigator, 'locks', { configurable: true, value: undefined })
    try {
      let ran = false
      await expect(
        webLocks('inka-tokens', async () => {
          ran = true
        }),
      ).rejects.toBeInstanceOf(NoWebLocks)
      expect(ran).toBe(false)
    } finally {
      if (locks) Object.defineProperty(navigator, 'locks', locks)
    }
  })
})
