// The page of the application opened directly, as a visitor, as a user signed
// in, and where no review app is set up.

import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeAll, expect, test, vi } from 'vitest'

import * as wasm from '../../../crate/inka-core-wasm/pkg-test/inka_core_wasm.js'
import { type Core, provideCore } from '../model/core'
import { DirectApp, HeldPanel, SentNotice, undoFailureShown } from './DirectApp'
import { keepPending } from './pkce'
import type { HeldWork } from './held'
import { memoryStore, NAMES } from './store'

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

test('what is held is listed with a way to undo each, and the ones the branch changed are marked', () => {
  const item = (id: string, target: string) => ({
    id,
    made: '2026-12-15T00:00:00Z',
    what: 'decision' as const,
    target,
    viewHash: 'sha256:x',
    side: null,
    label: 'accept',
    appends: {},
    files: {},
    basis: {},
  })
  const first = item('a', 'fiat:one')
  const second = item('b', 'fiat:two')
  const undone: string[] = []
  render(
    <HeldPanel
      state={{ work: { base: 'tip', items: [first, second] }, affected: [second] }}
      onUndo={(held) => undone.push(held.id)}
    />,
  )
  expect(screen.getByText(/2 judgements are held in this browser/)).toBeInTheDocument()
  expect(screen.getByText(/accept on fiat:two \(changed on the branch\)/)).toBeInTheDocument()
  screen.getAllByRole('button', { name: 'Undo' })[0]?.click()
  expect(undone).toEqual(['a'])
})

test('logging out asks first about work held for another branch, which this page never counted', async () => {
  const store = memoryStore()
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.put(NAMES.certificate, certificate)
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  // Work held on another branch, from another page or tab.
  await store.put('held:github.com/owner/repo/tree/feature:iwata', {
    base: 'tip',
    items: [{ id: 'a', made: '2026-12-16T00:00:00Z', what: 'decision', target: 'fiat:one', viewHash: null, side: null, label: 'accept', appends: {}, files: {}, basis: {} }],
  })
  const asked: string[] = []
  const confirm = window.confirm
  window.confirm = (message?: string) => {
    asked.push(message ?? '')
    return false
  }
  try {
    render(<DirectApp config={CONFIG} store={store} />)
    ;(await screen.findByRole('button', { name: 'Log out' })).click()
    await waitFor(() => expect(asked).toHaveLength(1))
    expect(asked[0]).toMatch(/1 judgement is held in this browser and not sent/)
    expect(await store.get('held:github.com/owner/repo/tree/feature:iwata')).toBeDefined()
  } finally {
    window.confirm = confirm
  }
})

test('logging out with work held asks first, and keeps it when the user says no', async () => {
  const store = memoryStore()
  const certificate = readFileSync(join(repository, 'web/src/test/iwata-test-certificate.txt'), 'utf8').trim()
  await store.put(NAMES.certificate, certificate)
  await store.put(NAMES.key, { privateKey: null, publicKey: new Uint8Array(32) })
  const asked: string[] = []
  const confirm = window.confirm
  window.confirm = (message?: string) => {
    asked.push(message ?? '')
    return false
  }
  try {
    render(<DirectApp config={CONFIG} store={store} heldCount={1} />)
    ;(await screen.findByRole('button', { name: 'Log out' })).click()
    await waitFor(() => expect(asked).toHaveLength(1))
    expect(asked[0]).toMatch(/1 judgement is held in this browser and not sent/)
    expect(await store.get(NAMES.certificate)).toBe(certificate)
  } finally {
    window.confirm = confirm
  }
})

test('a sending that needed no commit does not say one was made', () => {
  render(<SentNotice sent={{ outcome: 'sent', commit: 'c', branch: 'feature', already: true }} />)
  expect(screen.getByRole('status').textContent).toContain('Nothing new to commit')
  expect(screen.getByRole('status').textContent).not.toContain('Sent as one commit')
})

test('a pull request not opened says a later sending skips its branch only while none is open from it', () => {
  render(
    <SentNotice
      sent={{
        outcome: 'unopened',
        commit: 'c',
        branch: 'inka/iwata',
        base: 'main',
        compare: 'https://github.com/o/r/compare/main...inka/iwata?expand=1',
        message: 'refused',
      }}
    />,
  )
  expect(screen.getByRole('alert').textContent).toContain('while no pull request from it into main is open')
})

test('why an undo failed is shown while its item is held, and no longer once the item was sent', () => {
  const failure = { id: 'a', message: 'nothing was undone: it is being sent' }
  const held = { base: 'base', items: [{ id: 'a' }, { id: 'b' }] } as unknown as HeldWork

  expect(undoFailureShown(failure, held)).toBe(failure.message)
  expect(undoFailureShown(failure, { ...held, items: held.items.filter((item) => item.id !== 'a') })).toBeNull()
  expect(undoFailureShown(failure, undefined)).toBeNull()
  expect(undoFailureShown(null, held)).toBeNull()
})
