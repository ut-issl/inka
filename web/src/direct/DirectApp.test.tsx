// The page of the application opened directly, as a visitor, as a user signed
// in, and where no review app is set up.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeAll, expect, test, vi } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import { type Core, provideCore } from '../model/core'
import { DirectApp } from './DirectApp'
import { keepPending } from './pkce'
import { memoryStore, NAMES } from './store'
import { reissued } from '../test/reissue'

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

beforeAll(() => {
  wasm.initSync({
    module: readFileSync(join(repository, 'crate/inka-core-wasm/pkg-test/inka_core_wasm_bg.wasm')),
  })
  provideCore(wasm as unknown as Core)
})

const CONFIG = { issuer: 'https://issuer.example', githubClientId: 'Iv23liReview', origin: 'https://app.example' }

test('a visitor gets a read-only page and a login', async () => {
  render(<DirectApp config={CONFIG} store={memoryStore()} />)
  expect(await screen.findByText(/This page is read-only/)).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Log in with GitHub' })).toBeInTheDocument()
})

test('without a review app, no one is offered a login', async () => {
  render(<DirectApp config={{ ...CONFIG, githubClientId: '' }} store={memoryStore()} />)
  expect(await screen.findByText(/not set up yet/)).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Log in with GitHub' })).not.toBeInTheDocument()
})

test('a user signed in sees who they record as, and the ways out', async () => {
  const store = memoryStore()
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.put(NAMES.certificate, certificate)
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Log out' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: /not my device/ })).toBeInTheDocument()
})

afterEach(() => {
  vi.restoreAllMocks()
  window.history.replaceState(null, '', '/')
})

test('a login that cannot start says why', async () => {
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('the storage is full')
  })
  render(<DirectApp config={CONFIG} store={memoryStore()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Log in with GitHub' }))
  expect(await screen.findByText(/The login could not start: the storage is full/)).toBeInTheDocument()
})

test('a failure where no review app is set up offers no login', async () => {
  window.history.replaceState(null, '', '/auth/callback?code=c&state=s')
  render(<DirectApp config={{ ...CONFIG, githubClientId: '' }} store={memoryStore()} />)
  expect(await screen.findByText(/not started from this tab/)).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Log in with GitHub' })).not.toBeInTheDocument()
})

test('a login that is over can still be cleared from the browser, without logging in', async () => {
  const store = memoryStore()
  await store.put(NAMES.tokens, { access: 'a', accessExpiresAt: 0, refresh: 'r', refreshExpiresAt: 0 })
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/Your login is over/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: "Clear this browser's login" }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect(await store.get(NAMES.tokens)).toBeUndefined()
})

test('a failed login and a page with no review app offer to clear the browser too', async () => {
  window.history.replaceState(null, '', '/auth/callback?code=c&state=s')
  const store = memoryStore()
  await store.put(NAMES.tokens, { access: 'a', accessExpiresAt: 0, refresh: 'r', refreshExpiresAt: 0 })
  const { unmount } = render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/not started from this tab/)).toBeInTheDocument()
  expect(screen.getByRole('button', { name: "Clear this browser's login" })).toBeInTheDocument()
  unmount()
  window.history.replaceState(null, '', '/')
  render(<DirectApp config={{ ...CONFIG, githubClientId: '' }} store={store} />)
  fireEvent.click(await screen.findByRole('button', { name: "Clear this browser's login" }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect(await store.get(NAMES.tokens)).toBeUndefined()
})

test('an opening that ends after another tab logged out does not show the old login', async () => {
  const channels: BroadcastChannel[] = []
  const Real = globalThis.BroadcastChannel
  class Recorded extends Real {
    constructor(name: string) {
      super(name)
      channels.push(this)
    }
  }
  vi.stubGlobal('BroadcastChannel', Recorded)
  const store = memoryStore()
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.put(NAMES.certificate, certificate)
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  // The opening is held at its first read of the store until the logout came.
  let release!: () => void
  const blocked = new Promise<void>((resolve) => {
    release = resolve
  })
  const get = store.get.bind(store)
  let first = true
  store.get = (async (name: string) => {
    if (first) {
      first = false
      await blocked
    }
    return get(name)
  }) as typeof store.get
  render(<DirectApp config={CONFIG} store={store} />)
  await vi.waitFor(() => expect(channels.length).toBeGreaterThan(0))
  channels[0]!.onmessage?.(new MessageEvent('message', { data: 'logged-out' }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  release()
  await new Promise((resolve) => setTimeout(resolve, 50))
  expect(screen.queryByText(/Recording as ✓/)).not.toBeInTheDocument()
  vi.unstubAllGlobals()
})

test("this page's own logout does not hide that the key could not be stopped", async () => {
  const store = memoryStore()
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.put(NAMES.certificate, certificate)
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  render(<DirectApp config={CONFIG} store={store} />)
  // No tokens are held, so the key cannot be stopped.
  fireEvent.click(await screen.findByRole('button', { name: /not my device/ }))
  expect(await screen.findByText(/the key could not be stopped/)).toBeInTheDocument()
  // The page's announcement of its own logout reaches its listener, if at all, after this.
  await new Promise((resolve) => setTimeout(resolve, 50))
  expect(screen.getByText(/the key could not be stopped/)).toBeInTheDocument()
})

test('a browser without Web Locks is told it cannot hold a login, and offered none', async () => {
  const locks = Object.getOwnPropertyDescriptor(navigator, 'locks')
  Object.defineProperty(navigator, 'locks', { configurable: true, value: undefined })
  try {
    render(<DirectApp config={CONFIG} store={memoryStore()} />)
    expect(await screen.findByText(/This browser cannot hold a login/)).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Log in with GitHub' })).not.toBeInTheDocument()
  } finally {
    if (locks) Object.defineProperty(navigator, 'locks', locks)
  }
})

test('clearing the browser on a callback that failed leaves the callback for the start', async () => {
  window.history.replaceState(null, '', '/auth/callback?code=c&state=s')
  render(<DirectApp config={CONFIG} store={memoryStore()} />)
  expect(await screen.findByText(/not started from this tab/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: "Clear this browser's login" }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect(window.location.pathname + window.location.search).toBe('/')
})

test('a login another tab finished is shown here too', async () => {
  const channels: BroadcastChannel[] = []
  const Real = globalThis.BroadcastChannel
  class Recorded extends Real {
    constructor(name: string) {
      super(name)
      channels.push(this)
    }
  }
  vi.stubGlobal('BroadcastChannel', Recorded)
  const store = memoryStore()
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  // Another tab finishes a login: the browser now holds its certificate.
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.put(NAMES.certificate, certificate)
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  channels[0]!.onmessage?.(new MessageEvent('message', { data: 'logged-in' }))
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  vi.unstubAllGlobals()
})

test('a login another tab finished is shown in a tab whose own callback failed, without that callback again', async () => {
  const channels: BroadcastChannel[] = []
  const Real = globalThis.BroadcastChannel
  class Recorded extends Real {
    constructor(name: string) {
      super(name)
      channels.push(this)
    }
  }
  vi.stubGlobal('BroadcastChannel', Recorded)
  window.history.replaceState(null, '', '/auth/callback?code=c&state=s')
  const store = memoryStore()
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/not started from this tab/)).toBeInTheDocument()
  // The callback is used up: a reload opens what the browser holds.
  expect(window.location.pathname + window.location.search).toBe('/')
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.put(NAMES.certificate, certificate)
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  channels[0]!.onmessage?.(new MessageEvent('message', { data: 'logged-in' }))
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  vi.unstubAllGlobals()
})

test('a login another tab finished while this tab finished its own is shown once this one settles', async () => {
  const channels: BroadcastChannel[] = []
  const Real = globalThis.BroadcastChannel
  class Recorded extends Real {
    constructor(name: string) {
      super(name)
      channels.push(this)
    }
  }
  vi.stubGlobal('BroadcastChannel', Recorded)
  const store = memoryStore()
  // This tab started its login at generation 0, and is at its callback.
  keepPending({ verifier: 'v'.repeat(43), state: 's', returnTo: '/', generation: 0 }, window.sessionStorage)
  window.history.replaceState(null, '', '/auth/callback?code=c&state=s')
  let answer!: () => void
  const answered = new Promise<void>((resolve) => {
    answer = resolve
  })
  let asked!: () => void
  const askedFor = new Promise<void>((resolve) => {
    asked = resolve
  })
  vi.stubGlobal('fetch', async () => {
    asked()
    await answered
    return new Response(
      JSON.stringify({ access_token: 'ghu_c', expires_in: 28_800, refresh_token: 'ghr_c', refresh_token_expires_in: 1 }),
      { status: 200, headers: { 'Content-Type': 'application/json' } },
    )
  })
  render(<DirectApp config={CONFIG} store={store} />)
  await askedFor
  // Another tab finishes a login meanwhile: a newer generation, and its certificate.
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.putAll({ [NAMES.generation]: 1, [NAMES.certificate]: certificate })
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  channels[0]!.onmessage?.(new MessageEvent('message', { data: 'logged-in' }))
  // This tab's own login then keeps nothing; the page shows the other tab's.
  answer()
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  expect(window.location.pathname).toBe('/')
  vi.unstubAllGlobals()
})

test('a logout asked for on a page that shows an older login ends nothing, and shows the login there is', async () => {
  const store = memoryStore()
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.put(NAMES.certificate, certificate)
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  render(<DirectApp config={CONFIG} store={store} />)
  const logOutButton = await screen.findByRole('button', { name: 'Log out' })
  // Another tab logs in, unseen by this page yet.
  await store.put(NAMES.generation, 1)
  fireEvent.click(logOutButton)
  await new Promise((resolve) => setTimeout(resolve, 50))
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  expect(await store.get(NAMES.certificate)).toBe(certificate)
  expect(screen.queryByText(/Log in with GitHub to record your judgements/)).not.toBeInTheDocument()
  // Asked again, on the page as it shows the login now, the logout ends it.
  fireEvent.click(await screen.findByRole('button', { name: 'Log out' }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  expect(await store.get(NAMES.certificate)).toBeUndefined()
})

/** Records the channels the page opens, so that a test can tell it what another tab says. */
function recordChannels(): BroadcastChannel[] {
  const channels: BroadcastChannel[] = []
  const Real = globalThis.BroadcastChannel
  class Recorded extends Real {
    constructor(name: string) {
      super(name)
      channels.push(this)
    }
  }
  vi.stubGlobal('BroadcastChannel', Recorded)
  return channels
}

/**
 * A callback of a login this tab started at generation 0, whose exchange the
 * issuer answers once `answer` is called; `askedFor` settles when it is asked.
 */
function heldCallback(): { answer: () => void; askedFor: Promise<void> } {
  keepPending({ verifier: 'v'.repeat(43), state: 's', returnTo: '/', generation: 0 }, window.sessionStorage)
  window.history.replaceState(null, '', '/auth/callback?code=c&state=s')
  let answer!: () => void
  const answered = new Promise<void>((resolve) => {
    answer = resolve
  })
  let asked!: () => void
  const askedFor = new Promise<void>((resolve) => {
    asked = resolve
  })
  vi.stubGlobal('fetch', async () => {
    asked()
    await answered
    return new Response(
      JSON.stringify({ access_token: 'ghu_c', expires_in: 28_800, refresh_token: 'ghr_c', refresh_token_expires_in: 1 }),
      { status: 200, headers: { 'Content-Type': 'application/json' } },
    )
  })
  return { answer, askedFor }
}

/** What another tab's finished login leaves in the browser, at `generation`. */
async function anotherTabsLogin(store: ReturnType<typeof memoryStore>, generation: number): Promise<string> {
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.putAll({ [NAMES.generation]: generation, [NAMES.certificate]: certificate })
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  return certificate
}

test('a login told while the page still loads its core for its own callback waits for that callback', async () => {
  const channels = recordChannels()
  const store = memoryStore()
  const { answer } = heldCallback()
  render(<DirectApp config={CONFIG} store={store} />)
  // Told at once, before the callback has asked anything.
  await anotherTabsLogin(store, 1)
  channels[0]!.onmessage?.(new MessageEvent('message', { data: 'logged-in' }))
  answer()
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  expect(screen.queryByText(/not started from this tab/)).not.toBeInTheDocument()
  vi.unstubAllGlobals()
})

test('a login told after a logout, while the own callback is under way, is shown once the callback settles', async () => {
  const channels = recordChannels()
  const store = memoryStore()
  const { answer, askedFor } = heldCallback()
  render(<DirectApp config={CONFIG} store={store} />)
  await askedFor
  // Another tab logs out, then a newer login finishes.
  await store.put(NAMES.generation, 1)
  channels[0]!.onmessage?.(new MessageEvent('message', { data: 'logged-out' }))
  expect(await screen.findByText(/Log in with GitHub to record your judgements/)).toBeInTheDocument()
  await anotherTabsLogin(store, 2)
  channels[0]!.onmessage?.(new MessageEvent('message', { data: 'logged-in' }))
  // This tab's own login keeps nothing; the page shows the newer one.
  answer()
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  vi.unstubAllGlobals()
})

test("a callback that fails after another tab's login does not offer to clear that login", async () => {
  recordChannels()
  const store = memoryStore()
  const { answer, askedFor } = heldCallback()
  render(<DirectApp config={CONFIG} store={store} />)
  await askedFor
  // Another tab's login is kept; this page has not been told of it yet.
  const certificate = await anotherTabsLogin(store, 1)
  answer()
  // The page shows that login, not this callback's failure with a way to clear it.
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: "Clear this browser's login" })).not.toBeInTheDocument()
  expect(await store.get(NAMES.certificate)).toBe(certificate)
  vi.unstubAllGlobals()
})

test('a logout asked for while the page opens a newer login ends nothing', async () => {
  const channels = recordChannels()
  const store = memoryStore()
  const certificate = await anotherTabsLogin(store, 0)
  render(<DirectApp config={CONFIG} store={store} />)
  const logOutButton = await screen.findByRole('button', { name: 'Log out' })
  // Another tab logs in; this page opens again, and is held after it read the
  // new generation, before it shows that login.
  await store.put(NAMES.generation, 1)
  let release!: () => void
  const blocked = new Promise<void>((resolve) => {
    release = resolve
  })
  const get = store.get.bind(store)
  store.get = (async (name: string) => {
    if (name === NAMES.certificate) await blocked
    return get(name)
  }) as typeof store.get
  channels[0]!.onmessage?.(new MessageEvent('message', { data: 'logged-in' }))
  await new Promise((resolve) => setTimeout(resolve, 20))
  // The button still shown is of the login before: it ends nothing.
  fireEvent.click(logOutButton)
  await new Promise((resolve) => setTimeout(resolve, 20))
  release()
  expect(await screen.findByText(/Recording as ✓ .*<iwata> in the browser/)).toBeInTheDocument()
  expect(await store.get(NAMES.certificate)).toBe(certificate)
  vi.unstubAllGlobals()
})

test('a certificate under an issuer key newer than the page asks for a reload, and keeps it', async () => {
  const store = memoryStore()
  const original = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  const certificate = await reissued(original, new Uint8Array(32), 'github:1001', { signerSeed: 0x17 })
  await store.put(NAMES.certificate, certificate)
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  render(<DirectApp config={CONFIG} store={store} />)
  expect(await screen.findByText(/issuer key newer than this page\. Reload the page/)).toBeInTheDocument()
  expect(await store.get(NAMES.certificate)).toBe(certificate)
})
